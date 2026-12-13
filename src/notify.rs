//! ntfy push notifications. A silent no-op when no topic is set.

use crate::config::Config;

/// Send one message. Returns Ok(HTTP status) or the error text, so the Settings page can test it.
pub async fn send(cfg: &Config, title: &str, msg: &str, priority: &str, tags: &str) -> Result<u16, String> {
    if cfg.ntfy_topic.is_empty() || cfg.ntfy_url.is_empty() {
        return Err("notifications are off (no ntfy topic set)".into());
    }
    let url = format!("{}/{}", cfg.ntfy_url.trim_end_matches('/'), cfg.ntfy_topic);
    let res = reqwest::Client::new()
        .post(url)
        .header("Title", title)
        .header("Priority", priority)
        .header("Tags", tags)
        .body(msg.to_string())
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    match res {
        Ok(r) => {
            let code = r.status().as_u16();
            crate::log::event("ntfy", serde_json::json!({"title": title, "msg": msg, "status": code}));
            if r.status().is_success() { Ok(code) } else { Err(format!("server answered HTTP {code}")) }
        }
        Err(e) => {
            crate::log::event("ntfy_error", serde_json::json!({"title": title, "error": e.to_string()}));
            Err(e.to_string())
        }
    }
}
