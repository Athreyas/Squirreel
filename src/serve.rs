//! The web app (dashboard, queue, settings) and its JSON API.
//!
//! Every POST needs the header `X-Requested-With: squirreel`. Browsers cannot add it to a
//! cross-site request without a preflight, so other sites cannot press the buttons for you.

use crate::catalog::Item;
use crate::config::Config;
use crate::notify;
use crate::state::{self, Control, State, Status};
use anyhow::Result;
use axum::{
    extract::{Path, Query, State as AxState},
    http::{header, HeaderMap, StatusCode},
    response::{sse::{Event, KeepAlive, Sse}, Html, IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use serde_json::{json, Value};
use std::{convert::Infallible, sync::{Arc, Mutex, RwLock}};
use tokio::sync::broadcast;

pub struct App {
    cfg: RwLock<Config>,
    pub rows: Vec<Item>, // in download order; a library refresh restarts the service
    pub state: Mutex<State>,
    pub tx: broadcast::Sender<u64>,
    /// A background job (library refresh or rescan) and its last message.
    job: Mutex<Option<String>>,
}

pub type Shared = Arc<App>;

/// Note on a title the user wants downloaded even though the library folder has it.
pub const DOWNLOAD_ANYWAY: &str = "download anyway";
/// Note on a downloaded title queued again by hand.
pub const DOWNLOAD_AGAIN: &str = "download again";

const INDEX: &str = include_str!("web/index.html");
const CSS: &str = include_str!("web/app.css");
const JS: &str = include_str!("web/app.js");

pub fn build(cfg: Config, rows: Vec<Item>, st: State) -> Shared {
    let (tx, _) = broadcast::channel(64);
    Arc::new(App { cfg: RwLock::new(cfg), rows, state: Mutex::new(st), tx, job: Mutex::new(None) })
}

impl App {
    /// A snapshot of the current settings.
    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    /// Persist and tell connected browsers something changed.
    pub fn commit(&self, st: &mut State) {
        st.rev += 1;
        if let Err(e) = st.save(&self.cfg()) {
            eprintln!("state save failed: {e}");
        }
        let _ = self.tx.send(st.rev);
    }

    fn ping(&self) {
        let mut st = self.state.lock().unwrap();
        st.rev += 1;
        let _ = self.tx.send(st.rev);
    }

    fn set_job(&self, msg: Option<String>) {
        *self.job.lock().unwrap() = msg;
        self.ping();
    }
}

pub async fn run(app: Shared) -> Result<()> {
    let cfg = app.cfg();
    let addr = format!("{}:{}", cfg.bind, cfg.port);
    if cfg.keep_awake {
        // keeps the Mac from sleeping while this process lives (stops with it)
        let _ = std::process::Command::new("caffeinate").args(["-s", "-w", &std::process::id().to_string()]).spawn();
    }
    let router = Router::new()
        .route("/", get(|| async { Html(INDEX) }))
        .route("/app.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], CSS) }))
        .route("/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], JS) }))
        .route("/api/state", get(api_state))
        .route("/api/events", get(events))
        .route("/api/stats", get(api_stats))
        .route("/api/settings", get(get_settings).post(set_settings))
        .route("/api/doctor", get(doctor))
        .route("/api/log", get(log_tail))
        .route("/api/control/{action}", post(control))
        .route("/api/override/{mode}", post(override_cap))
        .route("/api/title/{action}/{id}", post(title_action))
        .route("/api/notify-test", post(notify_test))
        .route("/api/library/{action}", post(library))
        .route("/api/budget/reset", post(budget_reset))
        .route("/api/restart", post(restart))
        .with_state(app.clone());
    if !app.rows.is_empty() {
        tokio::spawn(crate::runner::run(app.clone()));
    }
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    eprintln!("open http://{addr}");
    axum::serve(listener, router).await?;
    Ok(())
}

fn gb(b: u64) -> f64 {
    (b as f64 / 1e9 * 100.0).round() / 100.0
}

fn guard(h: &HeaderMap) -> Option<Response> {
    (h.get("x-requested-with").and_then(|v| v.to_str().ok()) != Some("squirreel"))
        .then(|| (StatusCode::FORBIDDEN, "missing X-Requested-With").into_response())
}

fn bad(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": msg.into()}))).into_response()
}

/// Exit so launchd starts a fresh process. Only when launchd is watching.
fn restart_soon() -> bool {
    if !crate::doctor::supervised() {
        return false;
    }
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        crate::log::event("restart", json!({}));
        std::process::exit(0);
    });
    true
}

async fn api_state(AxState(app): AxState<Shared>) -> Json<Value> {
    let cfg = app.cfg();
    let st = app.state.lock().unwrap();
    let mut counts = std::collections::BTreeMap::<String, (u64, f64)>::new();
    let items: Vec<_> = app
        .rows
        .iter()
        .map(|r| {
            let e = st.entries.get(&r.persistent_id);
            let status = e.map(|e| e.status).unwrap_or(Status::Pending);
            let key = serde_json::to_value(status).unwrap().as_str().unwrap().to_string();
            let c = counts.entry(key.clone()).or_default();
            c.0 += 1;
            c.1 += r.gb;
            json!({
                "id": r.persistent_id, "name": r.name, "type": r.kind_class, "show": r.show,
                "season": r.season, "episode": r.episode, "year": r.year, "gb": r.gb,
                "status": key, "done_gb": gb(e.map(|e| e.bytes_done).unwrap_or(0)),
                "note": e.map(|e| e.note.clone()).unwrap_or_default(),
                "attempts": e.map(|e| e.attempts).unwrap_or(0),
            })
        })
        .collect();
    let today = gb(*st.ledger.get(&state::today()).unwrap_or(&0));
    let left: f64 = ["pending", "queued", "downloading"].iter().map(|k| counts.get(*k).map(|c| c.1).unwrap_or(0.0)).sum();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "control": st.control, "override": st.override_cap, "rev": st.rev, "counts": counts,
        "today_gb": today, "daily_gb": cfg.daily_gb, "parallel": cfg.parallel, "max_attempts": cfg.max_attempts,
        "remaining_gb": (left * 100.0).round() / 100.0,
        "media": cfg.tv_dir().display().to_string(),
        "free_gb": crate::doctor::free_bytes(&cfg.tv_dir()).map(|b| gb(b)),
        "job": *app.job.lock().unwrap(),
        "items": items,
    }))
}

async fn events(AxState(app): AxState<Shared>) -> impl IntoResponse {
    let mut rx = app.tx.subscribe();
    let first = app.state.lock().unwrap().rev;
    let s = async_stream::stream! {
        yield Ok::<Event, Infallible>(Event::default().data(first.to_string()));
        loop {
            match rx.recv().await {
                Ok(rev) => yield Ok(Event::default().data(rev.to_string())),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    };
    // X-Accel-Buffering stops nginx-style proxies from holding events back
    ([("x-accel-buffering", "no")], Sse::new(s).keep_alive(KeepAlive::default()))
}

async fn control(AxState(app): AxState<Shared>, Path(action): Path<String>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    let (ctl, title, msg) = match action.as_str() {
        "start" | "resume" => (Control::Running, "Downloads started", "Queue is running."),
        "pause" => (Control::Paused, "Downloads paused", "In-flight titles finish; nothing new starts."),
        "stop" => (Control::Stopped, "Downloads stopped", "In-flight downloads finish; nothing new starts until Start."),
        _ => return (StatusCode::NOT_FOUND, "unknown action").into_response(),
    };
    {
        let mut st = app.state.lock().unwrap();
        st.control = ctl;
        app.commit(&mut st);
        crate::log::event("control", json!({"action": action, "now": ctl}));
    }
    let _ = notify::send(&app.cfg(), title, msg, "default", "video_camera").await;
    Json(json!({ "control": ctl })).into_response()
}

/// Ignore the daily limit ("on") or apply it again ("off").
async fn override_cap(AxState(app): AxState<Shared>, Path(mode): Path<String>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    let on = match mode.as_str() {
        "on" => true,
        "off" => false,
        _ => return (StatusCode::NOT_FOUND, "unknown mode").into_response(),
    };
    {
        let mut st = app.state.lock().unwrap();
        st.override_cap = on;
        app.commit(&mut st);
    }
    crate::log::event("override", json!({"cap_ignored": on}));
    let cfg = app.cfg();
    let (title, msg) = if on {
        ("Daily limit off", "Downloads ignore the daily limit until you turn it back on.".to_string())
    } else {
        ("Daily limit on", format!("The {} GB daily limit applies again.", cfg.daily_gb))
    };
    let _ = notify::send(&cfg, title, &msg, "default", "unlock").await;
    Json(json!({ "override": on })).into_response()
}

/// Per-title actions. `id` is a persistentID, or "failed" for every failed title.
/// retry: back in the queue, ahead of the normal order. skip: out of the queue (files are
/// never touched). restore: a skipped title goes back to pending. again: a downloaded title goes
/// back in the queue (the user removes the old download in the TV app first).
async fn title_action(AxState(app): AxState<Shared>, Path((action, id)): Path<(String, String)>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    let from: &[Status] = match action.as_str() {
        "retry" => &[Status::Failed],
        "skip" => &[Status::Failed, Status::Pending],
        "restore" => &[Status::Skipped, Status::AlreadyHave],
        "again" => &[Status::Done],
        _ => return (StatusCode::NOT_FOUND, "unknown action").into_response(),
    };
    let n = {
        let mut st = app.state.lock().unwrap();
        let mut n = 0;
        let pick = |k: &String, s: Status| from.contains(&s) && (k == &id || (id == "failed" && s == Status::Failed));
        for (_, e) in st.entries.iter_mut().filter(|(k, e)| pick(k, e.status)) {
            match action.as_str() {
                "retry" => { e.status = Status::Pending; e.attempts = 0; e.note = "retry requested".into(); e.prio = true; }
                "skip" => { e.status = Status::Skipped; e.note = "skipped by you".into(); e.prio = false; }
                "again" => { e.status = Status::Pending; e.attempts = 0; e.bytes_done = 0; e.note = DOWNLOAD_AGAIN.into(); e.prio = true; }
                _ => {
                    // "download anyway" for titles you already had elsewhere; a rescan leaves them alone
                    e.note = if e.status == Status::AlreadyHave { DOWNLOAD_ANYWAY.into() } else { String::new() };
                    e.status = Status::Pending;
                    e.attempts = 0;
                }
            }
            e.updated = state::now();
            n += 1;
        }
        if n > 0 {
            app.commit(&mut st);
        }
        n
    };
    crate::log::event(&action, json!({"id": id, "count": n}));
    Json(json!({ "changed": n })).into_response()
}

async fn get_settings(AxState(app): AxState<Shared>) -> Json<Value> {
    let cfg = app.cfg();
    let mut v = serde_json::to_value(&cfg).unwrap();
    v["ntfy_topic_set"] = json!(!cfg.ntfy_topic.is_empty());
    v["ntfy_topic"] = json!(""); // never sent back to the browser
    let overrides: Vec<String> = std::env::vars().map(|(k, _)| k).filter(|k| k.starts_with("SQUIRREEL_")).collect();
    Json(json!({
        "settings": v,
        "defaults": Config::default(),
        "file": Config::path(&cfg.data).display().to_string(),
        "data_dir": cfg.data.display().to_string(),
        "logs_dir": crate::log::dir().display().to_string(),
        "supervised": crate::doctor::supervised(),
        "env_overrides": overrides,
    }))
}

/// Save settings. The body holds only the fields to change; `ntfy_topic` is kept unless sent.
async fn set_settings(AxState(app): AxState<Shared>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Some(r) = guard(&h) { return r; }
    let Some(patch) = body.as_object() else { return bad("expected a JSON object") };
    let old = app.cfg();
    let mut v = serde_json::to_value(&old).unwrap();
    for (k, val) in patch {
        if v.get(k).is_some() {
            v[k] = val.clone();
        }
    }
    let mut new: Config = match serde_json::from_value(v) {
        Ok(c) => c,
        Err(e) => return bad(format!("invalid value: {e}")),
    };
    new.data = old.data.clone();
    if let Err(msg) = new.validate() {
        return bad(msg);
    }
    if let Err(e) = new.save() {
        return bad(format!("could not save: {e}"));
    }
    let restart_needed = new.bind != old.bind || new.port != old.port;
    *app.cfg.write().unwrap() = new;
    crate::log::event("settings", json!({"changed": patch.keys().filter(|k| *k != "ntfy_topic").collect::<Vec<_>>(), "topic_changed": patch.contains_key("ntfy_topic")}));
    app.ping();
    Json(json!({"saved": true, "restart_needed": restart_needed, "supervised": crate::doctor::supervised()})).into_response()
}

async fn doctor(AxState(app): AxState<Shared>) -> Json<Value> {
    Json(json!(crate::doctor::run(&app.cfg(), app.rows.len()).await))
}

#[derive(serde::Deserialize)]
struct LogQ {
    n: Option<usize>,
}

async fn log_tail(Query(q): Query<LogQ>) -> Json<Value> {
    let n = q.n.unwrap_or(200).min(2000);
    let txt = std::fs::read_to_string(crate::log::dir().join("events.log")).unwrap_or_default();
    let lines: Vec<Value> = txt.lines().rev().take(n).filter_map(|l| serde_json::from_str(l).ok()).collect();
    Json(json!(lines))
}

async fn notify_test(AxState(app): AxState<Shared>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    match notify::send(&app.cfg(), "Test from Squirreel", "Notifications work.", "default", "bell").await {
        Ok(code) => Json(json!({"ok": true, "status": code})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": e})).into_response(),
    }
}

/// refresh: read the purchases from the TV app again, then rescan and restart.
/// rescan: compare the library folder with the purchases again.
async fn library(AxState(app): AxState<Shared>, Path(action): Path<String>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    if !matches!(action.as_str(), "refresh" | "rescan") {
        return (StatusCode::NOT_FOUND, "unknown action").into_response();
    }
    if app.job.lock().unwrap().as_deref().is_some_and(|j| j.ends_with('…')) {
        return bad("another library job is running");
    }
    app.set_job(Some(if action == "refresh" { "Reading purchases from the TV app…" } else { "Scanning your library folder…" }.into()));
    let a = app.clone();
    tokio::spawn(async move {
        let cfg = a.cfg();
        let refresh = action == "refresh";
        let res = tokio::task::spawn_blocking({
            let a = a.clone();
            move || -> Result<String> {
                let rows = if refresh {
                    let all = crate::catalog::refresh(&cfg.data)?;
                    state::queue_order(&all).into_iter().cloned().collect()
                } else {
                    a.rows.clone()
                };
                let mut st = a.state.lock().unwrap();
                st.sync_catalog(&rows);
                let lib = crate::matcher::apply(&cfg, &rows, &mut st);
                a.commit(&mut st);
                let lib_msg = match lib {
                    Ok(rep) => format!("{} already in your library, {} to review", rep.matched.len(), rep.review.len()),
                    Err(e) => format!("library folder skipped: {e}"),
                };
                Ok(if refresh { format!("{} purchases read; {lib_msg}.", rows.len()) } else { format!("Done: {lib_msg}.") })
            }
        })
        .await;
        let msg = match res {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => format!("Failed: {e}"),
            Err(e) => format!("Failed: {e}"),
        };
        crate::log::event("library", json!({"action": action, "result": msg}));
        let restarting = refresh && !msg.starts_with("Failed") && restart_soon();
        a.set_job(Some(if refresh && !msg.starts_with("Failed") && !restarting { format!("{msg} Restart the service to load them.") } else { msg }));
    });
    (StatusCode::ACCEPTED, Json(json!({"started": true}))).into_response()
}

async fn budget_reset(AxState(app): AxState<Shared>, h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    let mut st = app.state.lock().unwrap();
    st.ledger.remove(&state::today());
    app.commit(&mut st);
    crate::log::event("budget_reset", json!({}));
    Json(json!({"ok": true})).into_response()
}

async fn restart(h: HeaderMap) -> Response {
    if let Some(r) = guard(&h) { return r; }
    if restart_soon() {
        Json(json!({"restarting": true})).into_response()
    } else {
        bad("Not running as a background service, so it cannot restart itself. Stop it and start it again in the terminal.")
    }
}

/// History for the dashboard, rebuilt from the event log (current and rotated file).
async fn api_stats() -> Json<Value> {
    use chrono::{Local, NaiveDateTime, TimeZone};
    let dir = crate::log::dir();
    let mut txt = std::fs::read_to_string(dir.join("events.log.1")).unwrap_or_default();
    txt.push_str(&std::fs::read_to_string(dir.join("events.log")).unwrap_or_default());
    let epoch = |ts: &str| {
        NaiveDateTime::parse_from_str(ts, "%Y-%m-%dT%H:%M:%S")
            .ok()
            .and_then(|n| Local.from_local_datetime(&n).earliest())
            .map(|d| d.timestamp())
    };
    let (mut downloads, mut failed, mut ctl) = (vec![], vec![], vec![]);
    for l in txt.lines() {
        let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
        let Some(t) = v["ts"].as_str().and_then(epoch) else { continue };
        let d = &v["data"];
        match v["event"].as_str().unwrap_or("") {
            "finished" => {
                let secs = d["secs"].as_i64().unwrap_or(1).max(1);
                downloads.push(json!([t - secs, t, d["bytes"].as_u64().unwrap_or(0), d["name"]]));
            }
            "failed" => failed.push(json!([t, d["name"]])),
            "control" => ctl.push(json!([t, d["now"]])),
            _ => {}
        }
    }
    Json(json!({"downloads": downloads, "failed": failed, "ctl": ctl, "now": Local::now().timestamp()}))
}
