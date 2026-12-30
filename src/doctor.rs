//! Setup checks shown on the Settings page and by `squirreel doctor`.

use crate::config::Config;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

fn check(id: &str, label: &str, state: &str, detail: String, fix: &str) -> Value {
    json!({"id": id, "label": label, "state": state, "detail": detail, "fix": fix})
}

/// Free space in bytes on the volume holding `p`.
pub fn free_bytes(p: &Path) -> Option<u64> {
    let o = std::process::Command::new("df").arg("-k").arg(p).output().ok()?;
    let txt = String::from_utf8_lossy(&o.stdout);
    let cols: Vec<&str> = txt.lines().nth(1)?.split_whitespace().collect();
    cols.get(3)?.parse::<u64>().ok().map(|k| k * 1024)
}

/// True when launchd runs this process (LaunchAgent), so exiting means "restart".
pub fn supervised() -> bool {
    std::env::var("XPC_SERVICE_NAME").map(|v| !v.is_empty() && v != "0").unwrap_or(false)
}

/// The TV app's media folder from its preferences, as a path.
pub fn tv_media_folder() -> Option<String> {
    // Read the file itself: `defaults read` goes through cfprefsd, which can hang for minutes.
    let plist = Path::new(&std::env::var("HOME").ok()?).join("Library/Preferences/com.apple.TV.plist");
    let mut child = std::process::Command::new("plutil")
        .args(["-extract", "media-folder-url", "raw", "-o", "-"])
        .arg(&plist)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let t0 = std::time::Instant::now();
    while child.try_wait().ok()?.is_none() {
        if t0.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let o = child.wait_with_output().ok()?;
    if !o.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&o.stdout).trim().to_string();
    let path = url.strip_prefix("file://")?;
    // percent-decode (spaces and non-ASCII letters arrive as %XX)
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&path[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

pub async fn run(cfg: &Config, titles: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let tv = Path::new("/System/Applications/TV.app").exists();
    out.push(check("tv_app", "Apple TV app", if tv { "ok" } else { "fail" },
        if tv { "Installed.".into() } else { "Not found in /System/Applications.".into() },
        "This tool needs macOS with the TV app, signed in to the Apple ID that owns the purchases."));

    let script = tokio::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", "Application('TV').libraryPlaylists[0].tracks.length"])
        .kill_on_drop(true)
        .output();
    let (st, detail) = match tokio::time::timeout(Duration::from_secs(20), script).await {
        Ok(Ok(o)) if o.status.success() => ("ok", format!("Can read the library ({} items).", String::from_utf8_lossy(&o.stdout).trim())),
        Ok(Ok(o)) => ("fail", String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Ok(Err(e)) => ("fail", e.to_string()),
        Err(_) => ("warn", "The TV app did not answer within 20 seconds (it may be busy).".into()),
    };
    out.push(check("tv_script", "Permission to control the TV app", st, detail,
        "Allow it in System Settings > Privacy & Security > Automation (TV). The first run shows a prompt."));

    let dir = cfg.tv_dir();
    let ok = dir.is_dir();
    let free = free_bytes(&dir).map(|b| format!(" {:.0} GB free.", b as f64 / 1e9)).unwrap_or_default();
    out.push(check("media", "Download folder", if ok { "ok" } else { "fail" },
        if ok { format!("{} is reachable.{free}", dir.display()) } else { format!("{} is not reachable.", dir.display()) },
        "Mount the share (Finder > Go > Connect to Server), then in the TV app choose Settings > Files > Change and pick this folder. If macOS blocks access, give this program Full Disk Access."));

    // The TV app's own setting decides where files go; it must be the folder Squirreel watches.
    if let Some(tv) = tv_media_folder() {
        let same = Path::new(tv.trim_end_matches('/')) == dir.as_path();
        out.push(check("tv_folder", "TV app saves to this folder", if same { "ok" } else { "fail" },
            if same { format!("The TV app saves to {}.", dir.display()) } else { format!("The TV app saves to {tv}, but Squirreel watches {}.", dir.display()) },
            "In the TV app choose Settings > Files > Change, pick the download folder, and press OK (the change is only saved after OK)."));
    }

    if cfg.library_folder.trim().is_empty() {
        out.push(check("library", "Existing movie library", "ok", "Off: every purchase is downloaded.".into(), ""));
    } else {
        let lib = Path::new(&cfg.mount_root).join(&cfg.library_folder);
        let ok = lib.is_dir() || !cfg.nas_host.is_empty();
        out.push(check("library", "Existing movie library", if ok { "ok" } else { "warn" },
            format!("{} {}", lib.display(), if lib.is_dir() { "is reachable; matching titles are skipped." } else { "is not reachable." }),
            "Optional. Point it at a folder of movies you already have, or clear it to download everything."));
    }

    out.push(check("catalog", "Purchases list", if titles > 0 { "ok" } else { "fail" },
        if titles > 0 { format!("{titles} titles loaded.") } else { "Not read yet.".into() },
        "Press \"Read library\" below (the TV app must be signed in and its library loaded)."));

    let n = !cfg.ntfy_topic.is_empty();
    out.push(check("notify", "Phone notifications", if n { "ok" } else { "warn" },
        if n { format!("Sending to {}.", cfg.ntfy_url) } else { "Off.".into() },
        "Optional. Install the ntfy app, subscribe to a hard-to-guess topic, and enter it below."));

    let sup = supervised();
    out.push(check("service", "Runs in the background", if sup { "ok" } else { "warn" },
        if sup { "Started by launchd; it restarts after a crash or reboot.".into() } else { "Running from a terminal; it stops when you close it.".into() },
        "Run `squirreel install-service` once."));

    // An always-on Mac: no system sleep (or keep_awake), and back on by itself after a power cut.
    let pm = std::process::Command::new("pmset").arg("-g").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let val = |k: &str| pm.lines().find_map(|l| { let mut w = l.split_whitespace(); (w.next() == Some(k)).then(|| w.next().map(str::to_string)).flatten() });
    let sleeps = val("sleep").map(|v| v != "0").unwrap_or(true);
    let restarts = val("autorestart").map(|v| v == "1").unwrap_or(false);
    let awake_ok = !sleeps || cfg.keep_awake;
    out.push(check("power", "Always on", if awake_ok && restarts { "ok" } else { "warn" },
        format!("{} {}",
            if !sleeps { "The Mac never sleeps." } else if cfg.keep_awake { "Kept awake while the service runs." } else { "The Mac may go to sleep and pause downloads." },
            if restarts { "Starts again after a power cut." } else { "Does not start again by itself after a power cut." }),
        "System Settings > Energy: turn on \"Prevent automatic sleeping when the display is off\" and \"Start up automatically after a power failure\". After a restart someone must log in (or turn on automatic login) because the TV app needs a logged-in user."));

    let local = cfg.bind == "127.0.0.1" || cfg.bind == "::1";
    out.push(check("exposure", "Who can open this page", if local { "ok" } else { "warn" },
        if local { "Only this Mac.".into() } else { format!("Anyone who can reach {}:{}. The page has no login.", cfg.bind, cfg.port) },
        "To use it from other devices, keep it behind a proxy that asks for a login, or use Tailscale."));
    out
}
