//! The download loop. It asks the TV app for one purchase at a time (up to `parallel`), watches
//! the NAS for the finished file, and respects pause/stop and the daily budget.
//!
//! Stop and Pause both mean "finish what is running, start nothing new": the TV app has no
//! cancel command.

use crate::catalog::Item;
use crate::log::event;
use serde_json::json;
use crate::notify;
use crate::serve::Shared;
use crate::state::{self, Control, Status};
use crate::tvapp;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(5);

struct Live {
    started: Instant,
    last_bytes: u64,
    pct_logged: u64,
}

fn label(it: &Item) -> String {
    match it.kind_class.as_str() {
        "movie" => format!("{} ({})", it.name, it.year),
        "episode" => format!("{} S{:02}E{:02} {}", it.show, it.season.unwrap_or(0), it.episode.unwrap_or(0), it.title),
        _ => format!("{} extra: {}", it.show, it.title),
    }
}

fn size_of(it: &Item) -> u64 {
    it.size as u64
}

fn share_dir(app: &Shared) -> PathBuf {
    app.cfg().tv_dir()
}

/// The TV app's in-progress downloads: size -> (bytes read so far, seconds since the file last grew).
fn tmp_progress(app: &Shared) -> HashMap<u64, (u64, u64)> {
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir(share_dir(app).join("Downloads-TV")) else { return out };
    for e in rd.flatten() {
        let plist = e.path().join("Info.plist");
        let Ok(o) = std::process::Command::new("plutil").args(["-convert", "json", "-o", "-"]).arg(&plist).output() else { continue };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else { continue };
        if let (Some(size), Some(read)) = (v["size"].as_u64(), v["bytes-read"].as_u64()) {
            let age = std::fs::metadata(e.path().join("download.m4v"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_secs())
                .unwrap_or(u64::MAX);
            out.insert(size, (read, age));
        }
    }
    out
}

/// Finished video files under AppleTV (not the .tmp area): size -> path, only for unique sizes.
fn finished_files(app: &Shared) -> HashMap<u64, PathBuf> {
    let mut found: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![share_dir(app)];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "Downloads-TV" && !name.starts_with("Automatically Add") {
                    stack.push(p);
                }
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("m4v" | "mp4" | "mov")) {
                if let Ok(m) = e.metadata() {
                    found.entry(m.len()).or_default().push(p);
                }
            }
        }
    }
    found.into_iter().filter(|(_, v)| v.len() == 1).map(|(k, mut v)| (k, v.remove(0))).collect()
}

fn rel(app: &Shared, p: &Path) -> String {
    let root = app.cfg().mount_root;
    p.strip_prefix(&root).map(|r| r.display().to_string()).unwrap_or_else(|_| p.display().to_string())
}

fn mounted(app: &Shared) -> bool {
    share_dir(app).is_dir()
}

fn retry_due(updated: &str, after_min: i64) -> bool {
    chrono::NaiveDateTime::parse_from_str(updated, "%Y-%m-%dT%H:%M:%S")
        .map(|t| (chrono::Local::now().naive_local() - t).num_minutes() >= after_min)
        .unwrap_or(true)
}

async fn note(app: &Shared, title: &str, msg: &str, priority: &str, tags: &str) {
    let cfg = app.cfg();
    // per-title start/finish messages are optional; failures and warnings always go out
    if !cfg.notify_each && matches!(title, "Download started" | "Download finished") {
        return;
    }
    let _ = notify::send(&cfg, title, msg, priority, tags).await;
}

/// On start: adopt files already on the share and downloads already in flight.
async fn reconcile(app: &Shared) {
    let files = finished_files(app);
    let prog = tmp_progress(app);
    let mut by_size: HashMap<u64, usize> = HashMap::new();
    for r in &app.rows {
        *by_size.entry(size_of(r)).or_default() += 1;
    }
    let stall_s = app.cfg().stall_min * 60;
    let mut st = app.state.lock().unwrap();
    let today = state::today();
    let (mut done, mut adopted) = (0, 0);
    for r in &app.rows {
        let sz = size_of(r);
        if by_size[&sz] != 1 {
            continue;
        }
        let cur = st.entries.get(&r.persistent_id).map(|e| e.status);
        if matches!(cur, Some(Status::Done | Status::AlreadyHave)) {
            continue;
        }
        if let Some(p) = files.get(&sz) {
            st.mark(&r.persistent_id, Status::Done, &format!("on NAS: {}", rel(app, p)));
            if let Some(e) = st.entries.get_mut(&r.persistent_id) {
                e.bytes_done = sz;
            }
            let fresh = std::fs::metadata(p).and_then(|m| m.modified()).map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string() == today).unwrap_or(false);
            if fresh {
                *st.ledger.entry(today.clone()).or_default() += sz;
            }
            done += 1;
        } else if let Some((read, age)) = prog.get(&sz).filter(|(_, age)| *age < stall_s) {
            let _ = age;
            st.mark(&r.persistent_id, Status::Downloading, "adopted a running download");
            if let Some(e) = st.entries.get_mut(&r.persistent_id) {
                e.bytes_done = *read;
            }
            adopted += 1;
        }
    }
    app.commit(&mut st);
    eprintln!("[runner] reconcile: {done} already on the share, {adopted} downloads adopted");
    event("reconcile", json!({"already_on_share": done, "adopted": adopted, "files_seen": files.len(), "tmp_seen": prog.len()}));
}

pub async fn run(app: Shared) {
    reconcile(&app).await;
    let mut live: HashMap<String, Live> = HashMap::new();
    let mut warned: HashMap<&'static str, String> = HashMap::new(); // once-per-day notices
    let mut n: u64 = 0;
    loop {
        tick(&app, &mut live, &mut warned).await;
        n += 1;
        if n % 60 == 1 {
            // heartbeat every 5 minutes: proves the loop is alive and what it sees
            let (control, inflight, used) = {
                let st = app.state.lock().unwrap();
                (st.control, st.entries.values().filter(|e| e.status == Status::Downloading).count(), *st.ledger.get(&state::today()).unwrap_or(&0))
            };
            event("heartbeat", json!({"control": control, "downloading": inflight, "used_gb_today": used as f64 / 1e9, "mounted": mounted(&app)}));
        }
        tokio::time::sleep(TICK).await;
    }
}

async fn once_per_day(app: &Shared, warned: &mut HashMap<&'static str, String>, key: &'static str, title: &str, msg: &str, tags: &str) {
    let today = state::today();
    if warned.get(key) != Some(&today) {
        warned.insert(key, today);
        event("notice", json!({"key": key, "title": title, "msg": msg}));
        note(app, title, msg, "high", tags).await;
    }
}

async fn tick(app: &Shared, live: &mut HashMap<String, Live>, warned: &mut HashMap<&'static str, String>) {
    let cfg = app.cfg();
    let (stall_s, grace, max_att) = (cfg.stall_min * 60, Duration::from_secs(cfg.start_grace_s), cfg.max_attempts);
    // 1. Look at what is running.
    let inflight: Vec<(String, u64)> = {
        let st = app.state.lock().unwrap();
        app.rows
            .iter()
            .filter(|r| st.entries.get(&r.persistent_id).map(|e| e.status) == Some(Status::Downloading))
            .map(|r| (r.persistent_id.clone(), size_of(r)))
            .collect()
    };
    if !inflight.is_empty() {
        let ids: Vec<String> = inflight.iter().map(|(i, _)| i.clone()).collect();
        let probed = tvapp::probe(&ids).await;
        if let Err(e) = &probed {
            event("probe_error", json!({"ids": ids, "error": e.to_string()}));
        }
        let prog = tmp_progress(app);
        for (id, sz) in &inflight {
            let it = app.rows.iter().find(|r| &r.persistent_id == id).unwrap();
            let lv = live.entry(id.clone()).or_insert_with(|| Live { started: Instant::now(), last_bytes: 0, pct_logged: 0 });
            let path = probed.as_ref().ok().and_then(|m| m.get(id)).cloned().flatten();
            let file_ok = path.as_ref().map(|p| std::fs::metadata(p).map(|m| m.len() == *sz).unwrap_or(false)).unwrap_or(false);
            if file_ok {
                let p = path.unwrap();
                {
                    let mut st = app.state.lock().unwrap();
                    st.mark(id, Status::Done, &format!("on NAS: {}", rel(app, Path::new(&p))));
                    if let Some(e) = st.entries.get_mut(id) {
                        e.bytes_done = *sz;
                    }
                    app.commit(&mut st);
                }
                event("finished", json!({"id": id, "name": label(it), "bytes": sz, "secs": lv.started.elapsed().as_secs(), "path": p}));
                live.remove(id);
                note(app, "Download finished", &format!("{} ({:.2} GB)", label(it), it.gb), "default", "white_check_mark").await;
                continue;
            }
            let mut fail: Option<String> = None;
            if path.as_deref() == Some("") {
                fail = Some("the TV app lists it as downloaded but has no file; remove the download in the TV app and it will retry".into());
            } else if let Some((read, age)) = prog.get(sz) {
                if *read > lv.last_bytes {
                    lv.last_bytes = *read;
                    let mut st = app.state.lock().unwrap();
                    if let Some(e) = st.entries.get_mut(id) {
                        e.bytes_done = *read;
                        e.note.clear();
                    }
                    app.commit(&mut st);
                }
                let pct = 100 * *read / (*sz).max(1);
                if pct / 10 > lv.pct_logged / 10 {
                    lv.pct_logged = pct;
                    event("progress", json!({"id": id, "name": label(it), "pct": pct, "bytes": read, "file_age_s": age}));
                }
                // The file's own write time survives restarts of this service.
                if *age > stall_s && lv.started.elapsed() > grace {
                    fail = Some(format!("no data written for {} minutes", cfg.stall_min));
                }
            } else if lv.started.elapsed() > grace && path.is_none() {
                fail = Some("the TV app never started it (an error dialog may be showing in the TV app)".into());
            }
            if let Some(why) = fail {
                event("failed", json!({"id": id, "name": label(it), "why": why, "probe_path": path, "tmp": prog.get(sz), "secs": lv.started.elapsed().as_secs()}));
                live.remove(id);
                let attempts;
                {
                    let mut st = app.state.lock().unwrap();
                    attempts = st.entries.get(id).map(|e| e.attempts).unwrap_or(0);
                    st.mark(id, Status::Failed, &format!("{why} (attempt {attempts} of {max_att})"));
                    app.commit(&mut st);
                }
                note(app, "Download failed", &format!("{}: {why}. Attempt {attempts} of {max_att}.", label(it)), "high", "x").await;
            }
        }
    }

    // 2. Start more, when allowed.
    let (control, running) = {
        let st = app.state.lock().unwrap();
        (st.control, st.entries.values().filter(|e| e.status == Status::Downloading).count())
    };
    if control != Control::Running || running >= cfg.parallel {
        return;
    }
    if !mounted(app) {
        once_per_day(app, warned, "mount", "Media folder not found", &format!("Cannot find {}. Mount the share (or fix the path in Settings); downloads wait until then.", cfg.tv_dir().display()), "warning").await;
        return;
    }
    let cap = cfg.cap_bytes();
    let mut running = running;
    while running < cfg.parallel {
        // next candidate in download order
        let next = {
            let st = app.state.lock().unwrap();
            let cand = |r: &&Item| match st.entries.get(&r.persistent_id) {
                Some(e) => match e.status {
                    Status::Pending => !e.note.starts_with("REVIEW"),
                    Status::Failed => e.attempts < max_att && retry_due(&e.updated, cfg.retry_after_min),
                    _ => false,
                },
                None => false,
            };
            // titles retried by hand go first
            app.rows
                .iter()
                .find(|r| cand(r) && st.entries.get(&r.persistent_id).map(|e| e.prio).unwrap_or(false))
                .or_else(|| app.rows.iter().find(|r| cand(r)))
        };
        let Some(it) = next else { return };
        let id = it.persistent_id.clone();
        let sz = size_of(it);
        let (used, ignore_cap) = {
            let st = app.state.lock().unwrap();
            (*st.ledger.get(&state::today()).unwrap_or(&0), st.override_cap)
        };
        if !ignore_cap && cap.is_some_and(|cap| used > 0 && used + sz > cap) {
            once_per_day(app, warned, "budget", "Daily budget reached", &format!("{:.1} of {} GB used today; next: {}. Resumes after midnight.", used as f64 / 1e9, cfg.daily_gb, label(it)), "hourglass").await;
            return;
        }
        // Already downloaded by the TV app somewhere?
        if let Ok(m) = tvapp::probe(&[id.clone()]).await {
            if let Some(Some(p)) = m.get(&id) {
                if p.is_empty() {
                    event("broken_track", json!({"id": id, "name": label(it)}));
                    let mut st = app.state.lock().unwrap();
                    st.mark(&id, Status::Failed, "the TV app lists it as downloaded but has no file; remove the download in the TV app and it will retry");
                    app.commit(&mut st);
                    continue;
                }
                let ok_on_share = p.starts_with(&cfg.mount_root) && std::fs::metadata(p).map(|m| m.len() == sz).unwrap_or(false);
                let mut st = app.state.lock().unwrap();
                if ok_on_share {
                    st.mark(&id, Status::Done, &format!("on NAS: {}", rel(app, Path::new(p))));
                } else {
                    st.mark(&id, Status::Failed, &format!("TV app already holds a file elsewhere: {p}"));
                    if let Some(e) = st.entries.get_mut(&id) {
                        e.attempts = max_att;
                    }
                }
                app.commit(&mut st);
                continue;
            }
        }
        let res = tvapp::download(&id).await;
        let attempts;
        {
            let mut st = app.state.lock().unwrap();
            attempts = st.entries.get(&id).map(|e| e.attempts).unwrap_or(0) + 1;
            match &res {
                Ok(()) => {
                    st.mark(&id, Status::Downloading, "");
                    *st.ledger.entry(state::today()).or_default() += sz;
                }
                Err(e) => st.mark(&id, Status::Failed, &format!("TV app refused: {e}")),
            }
            if let Some(e) = st.entries.get_mut(&id) {
                e.attempts = attempts;
                e.bytes_done = 0;
            }
            app.commit(&mut st);
        }
        event(if res.is_ok() { "start" } else { "start_error" }, json!({"id": id, "name": label(it), "gb": it.gb, "attempt": attempts, "error": res.as_ref().err().map(|e| e.to_string())}));
        match res {
            Ok(()) => {
                live.insert(id, Live { started: Instant::now(), last_bytes: 0, pct_logged: 0 });
                running += 1;
                note(app, "Download started", &format!("{} ({:.2} GB)", label(it), it.gb), "low", "arrow_down").await;
            }
            Err(e) => {
                note(app, "Download error", &format!("{}: {e}. Attempt {attempts} of {max_att}.", label(it)), "high", "x").await;
                return;
            }
        }
    }
}
