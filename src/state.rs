//! Persistent queue state, the download order and the daily ledger.

use crate::catalog::Item;
use crate::config::Config;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    AlreadyHave,
    Queued,
    Downloading,
    Done,
    Failed,
    /// Removed from the queue by hand; never downloaded until restored.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Nothing new starts; in-flight downloads finish (the TV app cannot cancel).
    Stopped,
    /// In-flight downloads finish; nothing new is queued.
    Paused,
    Running,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub status: Status,
    pub bytes_done: u64,
    pub attempts: u32,
    pub note: String,
    pub updated: String,
    /// Retried by hand: starts before the normal queue order.
    #[serde(default)]
    pub prio: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct State {
    pub control: Control,
    /// When true the daily cap is ignored (set from the site).
    #[serde(default)]
    pub override_cap: bool,
    pub entries: BTreeMap<String, Entry>,
    /// bytes actually downloaded per local day (YYYY-MM-DD)
    pub ledger: BTreeMap<String, u64>,
    pub rev: u64,
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl State {
    pub fn path(cfg: &Config) -> PathBuf {
        cfg.data.join("state.json")
    }

    pub fn load(cfg: &Config) -> Result<State> {
        let p = Self::path(cfg);
        if p.exists() {
            Ok(serde_json::from_slice(&std::fs::read(p)?)?)
        } else {
            Ok(State { control: Control::Stopped, override_cap: false, entries: BTreeMap::new(), ledger: BTreeMap::new(), rev: 0 })
        }
    }

    pub fn save(&self, cfg: &Config) -> Result<()> {
        std::fs::create_dir_all(&cfg.data)?;
        let tmp = cfg.data.join("state.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, Self::path(cfg))?; // atomic
        Ok(())
    }

    /// Make sure every catalog item has an entry; never downgrade an existing one.
    pub fn sync_catalog(&mut self, rows: &[Item]) {
        for r in rows {
            self.entries.entry(r.persistent_id.clone()).or_insert(Entry {
                status: Status::Pending,
                bytes_done: 0,
                attempts: 0,
                note: String::new(),
                updated: now(),
                prio: false,
            });
        }
    }

    pub fn mark(&mut self, id: &str, status: Status, note: &str) {
        if let Some(e) = self.entries.get_mut(id) {
            e.status = status;
            if status != Status::Pending {
                e.prio = false;
            }
            e.note = note.to_string();
            e.updated = now();
        }
        self.rev += 1;
    }
}

/// Download order: movies newest to oldest, then shows (newest show first, seasons and episodes
/// ascending), then all extras (same show order).
pub fn queue_order(rows: &[Item]) -> Vec<&Item> {
    let key = |r: &Item| if r.release_date.is_empty() { format!("{:04}", r.year) } else { r.release_date.clone() };
    let mut movies: Vec<&Item> = rows.iter().filter(|r| r.kind_class == "movie").collect();
    movies.sort_by(|a, b| key(b).cmp(&key(a)).then(a.name.cmp(&b.name)));

    let mut newest: BTreeMap<&str, String> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.kind_class != "movie") {
        let e = newest.entry(r.show.as_str()).or_default();
        *e = (*e).clone().max(key(r));
    }
    let show_rank = |s: &str| newest.get(s).cloned().unwrap_or_default();
    let mut eps: Vec<&Item> = rows.iter().filter(|r| r.kind_class == "episode").collect();
    eps.sort_by(|a, b| {
        show_rank(&b.show).cmp(&show_rank(&a.show)).then(a.show.cmp(&b.show))
            .then(a.season.cmp(&b.season)).then(a.episode.cmp(&b.episode))
    });
    let mut extras: Vec<&Item> = rows.iter().filter(|r| r.kind_class == "extra").collect();
    extras.sort_by(|a, b| show_rank(&b.show).cmp(&show_rank(&a.show)).then(a.show.cmp(&b.show)).then(a.name.cmp(&b.name)));

    movies.into_iter().chain(eps).chain(extras).collect()
}
