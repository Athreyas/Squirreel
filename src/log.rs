//! Structured event log for debugging: one JSON object per line in
//! ~/Library/Logs/squirreel/events.log (rotated at 5 MB, one old file kept).
//! Read it with `squirreel log`.

use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Logs/squirreel")
}

pub fn event(kind: &str, data: Value) {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let p = d.join("events.log");
    if std::fs::metadata(&p).map(|m| m.len() > 5_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&p, d.join("events.log.1"));
    }
    let line = json!({"ts": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(), "event": kind, "data": data});
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{line}");
    }
}

/// Print the last `n` events, one readable line each (optionally only those containing `grep`).
pub fn tail(n: usize, grep: Option<&str>) {
    let p = dir().join("events.log");
    let Ok(txt) = std::fs::read_to_string(&p) else {
        println!("no events yet ({})", p.display());
        return;
    };
    let lines: Vec<&str> = txt.lines().filter(|l| grep.map(|g| l.contains(g)).unwrap_or(true)).collect();
    for l in lines.iter().skip(lines.len().saturating_sub(n)) {
        match serde_json::from_str::<Value>(l) {
            Ok(v) => println!("{}  {:<14} {}", v["ts"].as_str().unwrap_or(""), v["event"].as_str().unwrap_or(""), v["data"]),
            Err(_) => println!("{l}"),
        }
    }
}
