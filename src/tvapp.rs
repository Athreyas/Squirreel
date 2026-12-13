//! Thin wrapper over the macOS TV app's scripting interface (JXA via osascript).
//! Learned from the test downloads: `download` returns at once and the app downloads in the
//! background (up to 3 at a time); there is no cancel command.

use anyhow::{bail, Result};
use std::collections::HashMap;
use std::time::Duration;
use tokio::process::Command;

async fn jxa(script: &str) -> Result<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(120),
        Command::new("osascript").args(["-l", "JavaScript", "-e", script]).output(),
    )
    .await??;
    if !out.status.success() {
        bail!("osascript: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Ask the TV app to download one purchase. Returns as soon as the app has accepted the request.
pub async fn download(id: &str) -> Result<()> {
    let id = serde_json::to_string(id)?;
    jxa(&format!(
        r#"const app = Application("TV");
           const x = app.libraryPlaylists[0].tracks.whose({{persistentID: {id}}})[0];
           app.download(x); "ok""#
    ))
    .await?;
    Ok(())
}

/// For the given ids: Some(path) once the TV app holds a downloaded file, Some("") if it claims a
/// file but has none (a broken download), None while it is still a cloud item.
pub async fn probe(ids: &[String]) -> Result<HashMap<String, Option<String>>> {
    let ids_json = serde_json::to_string(ids)?;
    let raw = jxa(&format!(
        r#"const app = Application("TV"); const out = {{}};
           for (const id of {ids_json}) {{
             const x = app.libraryPlaylists[0].tracks.whose({{persistentID: id}})[0];
             let c = ""; try {{ c = String(x.class()); }} catch (e) {{}}
             let l = null;
             if (c === "fileTrack") {{
               l = "";
               try {{ const v = x.location(); if (v) l = String(v); }} catch (e) {{}}
             }}
             out[id] = l;
           }}
           JSON.stringify(out)"#
    ))
    .await?;
    Ok(serde_json::from_str(&raw)?)
}
