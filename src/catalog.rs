//! Read the macOS TV app library (metadata only) and classify it.
//! Port of legacy/catalog.py. It never touches media files or their DRM.

use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

const FIELDS: &[&str] = &[
    "persistentID", "name", "mediaKind", "show", "album", "seasonNumber", "episodeNumber",
    "year", "genre", "director", "size", "duration", "kind", "dateAdded", "releaseDate",
    "playedCount",
];

fn jxa() -> String {
    let fields = serde_json::to_string(FIELDS).unwrap();
    format!(
        r#"
function run() {{
  const t = Application('TV').libraryPlaylists[0].tracks;
  const f = {fields}, cols = {{}};
  f.forEach(k => cols[k] = t[k]());
  const out = [];
  for (let i = 0; i < cols.name.length; i++) {{
    const r = {{}};
    f.forEach(k => {{ let v = cols[k][i]; if (v instanceof Date) v = v.toISOString().slice(0, 10); r[k] = v; }});
    out.push(r);
  }}
  return JSON.stringify(out);
}}
"#
    )
}

/// One library item as the TV app reports it, plus derived fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    #[serde(rename = "persistentID")]
    pub persistent_id: String,
    pub name: String,
    #[serde(rename = "mediaKind")]
    pub media_kind: String,
    pub show: String,
    pub album: String,
    #[serde(rename = "seasonNumber")]
    pub season_number: i64,
    #[serde(rename = "episodeNumber")]
    pub episode_number: i64,
    pub year: i64,
    pub genre: String,
    pub director: String,
    pub size: f64,
    pub duration: f64,
    pub kind: String,
    #[serde(rename = "dateAdded")]
    pub date_added: String,
    #[serde(rename = "releaseDate")]
    pub release_date: String,
    #[serde(rename = "playedCount")]
    pub played_count: i64,
    // derived
    #[serde(rename = "type")]
    pub kind_class: String, // movie | episode | extra
    pub gb: f64,
    pub minutes: i64,
    #[serde(rename = "nasPath")]
    pub nas_path: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub title: String,
}

pub fn export_live() -> Result<Vec<Item>> {
    let out = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", &jxa()])
        .output()
        .context("running osascript")?;
    if !out.status.success() {
        bail!("osascript failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    parse_raw(&out.stdout)
}

pub fn parse_raw(bytes: &[u8]) -> Result<Vec<Item>> {
    Ok(serde_json::from_slice(bytes)?)
}

fn fs(s: &str) -> String {
    let bad = Regex::new(r#"[\\/:*?"<>|]"#).unwrap();
    bad.replace_all(s, "").trim().trim_end_matches('.').to_string()
}

fn round2(x: f64) -> f64 {
    ((x * 100.0).round_ties_even()) / 100.0
}

/// Classify into movies and episodes/extras, recovering season and episode
/// numbers from "Complete Series" bundles (most report seasonNumber = 0).
pub fn classify(items: Vec<Item>) -> (Vec<Item>, Vec<Item>) {
    let ep_re = Regex::new(r"(?i)^(?:Season|Series)\s+(\d+),\s*Episode\s+(\d+)\s*[:,]\s*(.*)$").unwrap();
    let series_re = Regex::new(r"(?i)^Series\s+(\d+),\s*(.*)$").unwrap();
    let album_season_re = Regex::new(r"(?i)Season\s+(\d+)").unwrap();

    let mut movies = Vec::new();
    let mut order: Vec<String> = Vec::new(); // show names, first-seen order
    let mut shows: HashMap<String, Vec<Item>> = HashMap::new();

    for mut it in items {
        it.gb = round2(it.size / 1e9);
        it.minutes = (it.duration / 60.0).round_ties_even() as i64;
        if it.media_kind == "movie" {
            let t = fs(&it.name);
            it.kind_class = "movie".into();
            it.nas_path = format!("Movies/{t} ({y})/{t} ({y})", y = it.year);
            movies.push(it);
        } else {
            let k = it.show.clone();
            if !shows.contains_key(&k) {
                order.push(k.clone());
            }
            shows.entry(k).or_default().push(it);
        }
    }

    let mut episodes: Vec<Item> = Vec::new();
    for show in order {
        let mut eps = shows.remove(&show).unwrap();
        let year = eps.iter().map(|e| e.year).filter(|y| *y != 0).min();
        let year_s = year.map(|y| y.to_string()).unwrap_or_default();
        let mut series_counter: HashMap<i64, i64> = HashMap::new();
        let mut album_counter: HashMap<i64, i64> = HashMap::new();
        eps.sort_by(|a, b| (&a.album, a.episode_number).cmp(&(&b.album, b.episode_number)));
        for mut it in eps {
            let name = it.name.clone();
            let (s, e, title): (i64, Option<i64>, String);
            if let Some(m) = ep_re.captures(&name) {
                s = m[1].parse().unwrap();
                e = Some(m[2].parse().unwrap());
                title = m[3].to_string();
            } else if let Some(m) = series_re.captures(&name) {
                s = m[1].parse().unwrap();
                title = m[2].to_string();
                let c = series_counter.entry(s).or_insert(0);
                *c += 1;
                e = Some(*c);
            } else if let (Some(m), true) = (album_season_re.captures(&it.album), it.episode_number < 100) {
                s = m[1].parse().unwrap();
                title = name.clone();
                let c = album_counter.entry(s).or_insert(0);
                *c += 1;
                e = Some(*c);
            } else {
                s = 0;
                e = None;
                title = name.clone();
            }
            it.kind_class = if s != 0 { "episode" } else { "extra" }.into();
            it.season = Some(s);
            it.episode = e;
            let base = format!("TV/{} ({})", fs(&show), year_s);
            it.nas_path = if s != 0 {
                format!("{base}/Season {s:02}/{} - S{s:02}E{:02} - {}", fs(&show), e.unwrap(), fs(&title))
            } else {
                format!("{base}/Extras/{}", fs(&title))
            };
            it.title = title;
            episodes.push(it);
        }
    }
    // Extras can share a title; suffix repeats so NAS paths stay unique.
    let mut seen: HashMap<String, i64> = HashMap::new();
    for it in &mut episodes {
        let c = seen.entry(it.nas_path.clone()).or_insert(0);
        *c += 1;
        if *c > 1 {
            it.nas_path = format!("{} ({})", it.nas_path, c);
        }
    }
    (movies, episodes)
}

/// All rows in the published order: movies by name, then episodes by show/season/episode.
pub fn rows(mut movies: Vec<Item>, mut episodes: Vec<Item>) -> Vec<Item> {
    movies.sort_by_key(|m| m.name.to_lowercase());
    episodes.sort_by(|a, b| {
        (&a.show, a.season.filter(|s| *s != 0).unwrap_or(999), a.episode.unwrap_or(0), &a.name)
            .cmp(&(&b.show, b.season.filter(|s| *s != 0).unwrap_or(999), b.episode.unwrap_or(0), &b.name))
    });
    for r in movies.iter_mut().chain(episodes.iter_mut()) {
        if r.title.is_empty() {
            r.title = r.name.clone();
        }
    }
    movies.into_iter().chain(episodes).collect()
}

pub fn write(out: &Path, rows: &[Item]) -> Result<()> {
    std::fs::create_dir_all(out)?;
    std::fs::write(out.join("catalog.json"), serde_json::to_vec_pretty(rows)?)?;
    let mut w = csv::Writer::from_path(out.join("catalog.csv"))?;
    w.write_record([
        "type", "show", "season", "episode", "title", "name", "year", "genre", "director",
        "minutes", "gb", "album", "dateAdded", "playedCount", "persistentID", "nasPath",
    ])?;
    for r in rows {
        w.write_record([
            r.kind_class.as_str(), &r.show,
            &r.season.map(|v| v.to_string()).unwrap_or_default(),
            &r.episode.map(|v| v.to_string()).unwrap_or_default(),
            &r.title, &r.name, &r.year.to_string(), &r.genre, &r.director,
            &r.minutes.to_string(), &r.gb.to_string(), &r.album, &r.date_added,
            &r.played_count.to_string(), &r.persistent_id, &r.nas_path,
        ])?;
    }
    w.flush()?;
    Ok(())
}

pub fn totals(rows: &[Item]) -> (usize, usize, usize, f64) {
    let n = |t: &str| rows.iter().filter(|r| r.kind_class == t).count();
    let gb: f64 = rows.iter().map(|r| r.gb).sum();
    (n("movie"), n("episode"), n("extra"), gb)
}

/// Read the live TV app library, classify it and write catalog.json/csv. Returns the rows.
pub fn refresh(data: &Path) -> Result<Vec<Item>> {
    let items = export_live()?;
    if items.is_empty() {
        bail!("the TV app returned no purchases; open the TV app, let the library load, and try again");
    }
    let (m, e) = classify(items);
    let rows = rows(m, e);
    write(data, &rows)?;
    Ok(rows)
}
