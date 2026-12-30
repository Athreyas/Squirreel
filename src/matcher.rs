//! Find movies already on the NAS (read-only) so they are never downloaded again.

use crate::catalog::Item;
use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NasFile {
    pub rel: String,
    pub size: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct MatchReport {
    /// Same title and a size within 3 percent: treated as already downloaded.
    pub matched: Vec<Match>,
    /// Same title but a different size: needs a human look.
    pub review: Vec<Match>,
    /// Video files in Movies that match no purchase (rips and so on).
    pub unmatched: Vec<NasFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub id: String,
    pub name: String,
    pub year: i64,
    pub catalog_bytes: u64,
    pub file: NasFile,
}

const VIDEO: &[&str] = &["m4v", "mp4", "mkv", "mov"];

/// Lowercase letters and digits only, after dropping quality tags like "(1080p HD)" and "04 " track numbers.
pub fn norm(stem: &str) -> String {
    let s = stem.to_lowercase();
    let s = s.split(" (1080p").next().unwrap_or(&s).to_string();
    let s = s.split(" (720p").next().unwrap_or(&s).to_string();
    let s = s.split(" (4k").next().unwrap_or(&s).to_string();
    let mut s = s.trim().to_string();
    // leading track number such as "04 Befikre"
    if let Some((a, b)) = s.split_once(' ') {
        if a.len() <= 2 && a.chars().all(|c| c.is_ascii_digit()) {
            s = b.to_string();
        }
    }
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn is_video(rel: &str) -> bool {
    Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
        && !rel.contains("@eaDir")
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<NasFile>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if e.file_name() == "@eaDir" {
            continue;
        }
        if p.is_dir() {
            walk(&p, base, out)?;
        } else if let Ok(md) = e.metadata() {
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().to_string();
            if is_video(&rel) {
                out.push(NasFile { rel, size: md.len() });
            }
        }
    }
    Ok(())
}

/// List video files under <share>/<library_folder>: through the mounted share if present, else read-only over ssh.
pub fn list_movies(cfg: &Config) -> Result<Vec<NasFile>> {
    let mut out = Vec::new();
    if cfg.library_folder.trim().is_empty() {
        return Ok(out);
    }
    let mount = Path::new(&cfg.mount_root).join(&cfg.library_folder);
    if mount.is_dir() {
        walk(&mount, &mount, &mut out).context("walking the mounted Movies folder")?;
    } else if cfg.nas_host.is_empty() || cfg.nas_root.is_empty() {
        bail!("{} is not reachable (mount the share, or set the NAS ssh host in Settings)", mount.display());
    } else {
        let cmd = format!("find '{}/{}' -type f -not -path '*/@eaDir/*' -printf '%s\\t%P\\n'", cfg.nas_root, cfg.library_folder.replace('\'', ""));
        let o = Command::new("ssh").args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", &cfg.nas_host, &cmd]).output()?;
        if !o.status.success() {
            bail!("ssh {} failed: {}", cfg.nas_host, String::from_utf8_lossy(&o.stderr).trim());
        }
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some((sz, rel)) = l.split_once('\t') {
                if is_video(rel) {
                    out.push(NasFile { rel: rel.to_string(), size: sz.parse().unwrap_or(0) });
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

pub fn run_match(movies: &[Item], files: &[NasFile]) -> MatchReport {
    let mut rep = MatchReport::default();
    let mut used = vec![false; files.len()];
    for m in movies.iter().filter(|m| m.kind_class == "movie") {
        let key = norm(&m.name);
        for (i, f) in files.iter().enumerate() {
            let stem = Path::new(&f.rel).file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if used[i] || norm(stem) != key {
                continue;
            }
            used[i] = true;
            let hit = Match { id: m.persistent_id.clone(), name: m.name.clone(), year: m.year, catalog_bytes: m.size as u64, file: f.clone() };
            let ratio = f.size as f64 / m.size.max(1.0);
            if (0.97..=1.03).contains(&ratio) {
                rep.matched.push(hit);
            } else {
                rep.review.push(hit);
            }
        }
    }
    rep.unmatched = files.iter().zip(&used).filter(|(_, u)| !**u).map(|(f, _)| f.clone()).collect();
    rep
}

/// Scan the library folder and mark matching movies as already owned. Returns the report.
pub fn apply(cfg: &Config, rows: &[Item], st: &mut crate::state::State) -> Result<MatchReport> {
    use crate::state::Status;
    let files = list_movies(cfg)?;
    let rep = run_match(rows, &files);
    std::fs::write(cfg.data.join("match.json"), serde_json::to_vec_pretty(&rep)?)?;
    st.sync_catalog(rows);
    for m in &rep.matched {
        if st.entries.get(&m.id).map(|e| matches!(e.status, Status::Pending | Status::Failed) && e.note != crate::serve::DOWNLOAD_ANYWAY && e.note != crate::serve::DOWNLOAD_AGAIN).unwrap_or(false) {
            st.mark(&m.id, Status::AlreadyHave, &format!("in your library: {}/{}", cfg.library_folder, m.file.rel));
        }
    }
    for m in &rep.review {
        if st.entries.get(&m.id).map(|e| e.status == Status::Pending).unwrap_or(false) {
            st.mark(&m.id, Status::Pending, &format!("REVIEW: same title in your library ({:.2} GB vs {:.2} GB): {}/{}", m.file.size as f64 / 1e9, m.catalog_bytes as f64 / 1e9, cfg.library_folder, m.file.rel));
        }
    }
    Ok(rep)
}
