//! Settings: defaults, then `<data>/settings.json` (edited from the site's Settings page or by
//! hand), then SQUIRREEL_* environment overrides. The file is written with mode 600 because it can
//! hold the ntfy topic.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(skip)]
    pub data: PathBuf,
    /// Folder that holds the TV app's media folder (a mounted share or a local disk).
    pub mount_root: String,
    /// The TV app's media folder inside `mount_root` (TV > Settings > Files).
    pub tv_folder: String,
    /// Optional folder inside `mount_root` with movies you already own; matching titles are skipped.
    pub library_folder: String,
    /// Optional ssh alias and path, used to scan `library_folder` when the share is not mounted.
    pub nas_host: String,
    pub nas_root: String,
    /// Address and port for the site. 127.0.0.1 keeps it on this Mac only.
    pub bind: String,
    pub port: u16,
    /// Daily download budget in GB; 0 means no limit.
    pub daily_gb: f64,
    /// Titles requested from the TV app at once (it downloads about one at a time anyway).
    pub parallel: usize,
    pub max_attempts: u32,
    pub retry_after_min: i64,
    /// Seconds the TV app gets to begin a download before it counts as failed.
    pub start_grace_s: u64,
    /// Minutes without progress before a download counts as stalled.
    pub stall_min: u64,
    /// Keep the Mac awake while the service runs.
    pub keep_awake: bool,
    /// ntfy server and topic; an empty topic turns notifications off.
    pub ntfy_url: String,
    pub ntfy_topic: String,
    /// Also notify for every title started and finished (not only failures and controls).
    pub notify_each: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            data: PathBuf::new(),
            mount_root: "/Volumes/video".into(),
            tv_folder: "AppleTV".into(),
            library_folder: "Movies".into(),
            nas_host: String::new(),
            nas_root: String::new(),
            bind: "127.0.0.1".into(),
            port: 8787,
            daily_gb: 100.0,
            parallel: 2,
            max_attempts: 3,
            retry_after_min: 30,
            start_grace_s: 180,
            stall_min: 15,
            keep_awake: true,
            ntfy_url: "https://ntfy.sh".into(),
            ntfy_topic: String::new(),
            notify_each: true,
        }
    }
}

fn env(k: &str) -> Option<String> {
    std::env::var(format!("SQUIRREEL_{k}")).ok().filter(|v| !v.is_empty())
}

impl Config {
    pub fn path(data: &std::path::Path) -> PathBuf {
        data.join("settings.json")
    }

    pub fn load(data: PathBuf) -> Self {
        let mut c: Config = std::fs::read(Self::path(&data))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        c.data = data;
        if let Some(v) = env("MOUNT_ROOT") { c.mount_root = v; }
        if let Some(v) = env("BIND") { c.bind = v; }
        if let Some(v) = env("PORT").and_then(|v| v.parse().ok()) { c.port = v; }
        if let Some(v) = env("DAILY_GB").and_then(|v| v.parse().ok()) { c.daily_gb = v; }
        if let Some(v) = env("PARALLEL").and_then(|v| v.parse().ok()) { c.parallel = v; }
        if let Some(v) = env("NTFY_URL") { c.ntfy_url = v; }
        if let Some(v) = env("NTFY_TOPIC") { c.ntfy_topic = v; }
        c
    }

    pub fn save(&self) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&self.data)?;
        let p = Self::path(&self.data);
        let tmp = self.data.join("settings.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    /// The TV app's media folder.
    pub fn tv_dir(&self) -> PathBuf {
        PathBuf::from(&self.mount_root).join(&self.tv_folder)
    }

    pub fn cap_bytes(&self) -> Option<u64> {
        (self.daily_gb > 0.0).then(|| (self.daily_gb * 1e9) as u64)
    }

    /// Check values from the Settings page; returns a message for the first bad one.
    pub fn validate(&self) -> Result<(), String> {
        if self.mount_root.trim().is_empty() || !self.mount_root.starts_with('/') {
            return Err("Media location must be an absolute path, like /Volumes/video.".into());
        }
        if self.tv_folder.trim().is_empty() || self.tv_folder.contains('/') {
            return Err("TV app folder must be a single folder name, like AppleTV.".into());
        }
        if self.library_folder.contains("..") {
            return Err("Library folder cannot contain '..'.".into());
        }
        if !(1..=3).contains(&self.parallel) {
            return Err("Downloads at once must be 1, 2 or 3.".into());
        }
        if self.daily_gb < 0.0 {
            return Err("Daily limit cannot be negative (0 means no limit).".into());
        }
        if self.max_attempts == 0 || self.max_attempts > 20 {
            return Err("Attempts must be between 1 and 20.".into());
        }
        if self.port == 0 {
            return Err("Port must be between 1 and 65535.".into());
        }
        if self.bind.parse::<std::net::IpAddr>().is_err() {
            return Err("Listen address must be an IP address, like 127.0.0.1 or 0.0.0.0.".into());
        }
        if !self.ntfy_url.is_empty() && !self.ntfy_url.starts_with("http") {
            return Err("ntfy server must start with http:// or https://.".into());
        }
        Ok(())
    }
}
