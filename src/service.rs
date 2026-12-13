//! Install or remove the LaunchAgent that runs `serve` at login and restarts it if it stops.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;

pub const LABEL: &str = "local.squirreel";

fn plist_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(format!("Library/LaunchAgents/{LABEL}.plist"))
}

fn uid() -> String {
    let o = std::process::Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    o.unwrap_or_else(|_| "501".into())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn install(data: Option<&std::path::Path>) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding this program")?;
    let logs = crate::log::dir();
    std::fs::create_dir_all(&logs)?;
    let log = logs.join("serve.log");
    let mut args = format!("<string>{}</string>", esc(&exe.display().to_string()));
    if let Some(d) = data {
        args.push_str(&format!("<string>--data</string><string>{}</string>", esc(&d.display().to_string())));
    }
    args.push_str("<string>serve</string>");
    let plist = format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array>{args}</array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>{l}</string>
  <key>StandardErrorPath</key><string>{l}</string>
</dict></plist>
"#, l = esc(&log.display().to_string()));
    let p = plist_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    let target = format!("gui/{}", uid());
    let _ = std::process::Command::new("launchctl").args(["bootout", &format!("{target}/{LABEL}")]).output();
    // the agent from before the rename, if any
    for old_label in ["local.apple-tv-downloader", "local.reelsquirrel"] {
        let old = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(format!("Library/LaunchAgents/{old_label}.plist"));
        if old.exists() {
            let _ = std::process::Command::new("launchctl").args(["bootout", &format!("{target}/{old_label}")]).output();
            let _ = std::fs::remove_file(old);
        }
    }
    std::fs::write(&p, plist)?;
    let o = std::process::Command::new("launchctl").args(["bootstrap", &target]).arg(&p).output()?;
    if !o.status.success() {
        bail!("launchctl bootstrap failed: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(p)
}

pub fn uninstall() -> Result<()> {
    let _ = std::process::Command::new("launchctl").args(["bootout", &format!("gui/{}/{LABEL}", uid())]).output();
    let p = plist_path();
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}
