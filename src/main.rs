mod catalog;
mod config;
mod doctor;
mod log;
mod matcher;
mod notify;
mod runner;
mod serve;
mod service;
mod state;
mod tvapp;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use config::Config;
use state::{State, Status};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Download your Apple TV purchases into a folder or NAS, with a web dashboard")]
struct Cli {
    /// Data directory (default ~/.local/state/squirreel)
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// First-time setup: save settings, read the library, install the background service
    Setup {
        /// Folder that holds the TV app's media folder, e.g. /Volumes/video
        #[arg(long)]
        media: Option<String>,
        /// The TV app's media folder name inside --media (default AppleTV)
        #[arg(long)]
        tv_folder: Option<String>,
        /// Folder inside --media with movies you already have ("" to turn off)
        #[arg(long)]
        library: Option<String>,
        /// Address for the web page (127.0.0.1 = this Mac only)
        #[arg(long)]
        bind: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        /// Do not install the LaunchAgent
        #[arg(long)]
        no_service: bool,
    },
    /// Check the setup and print what to fix
    Doctor,
    /// Run `serve` at login and keep it running (LaunchAgent)
    InstallService,
    /// Remove the LaunchAgent
    UninstallService,
    /// Print the settings file location and its values
    Settings,
    /// Read the TV app library and write catalog.json/csv
    Catalog {
        /// Use a saved raw export instead of the live TV app
        #[arg(long)]
        from: Option<PathBuf>,
        /// Also save the raw export as raw.json
        #[arg(long)]
        save_raw: bool,
    },
    /// Read-only scan of the library folder; mark titles you already have
    Match,
    /// Run the web app and the download loop
    Serve,
    /// Print the queue summary from the saved state
    Status,
    /// Start or continue the queue (talks to a running `serve`)
    Start,
    /// Finish in-flight titles, queue nothing new
    Pause,
    /// Finish in-flight titles and queue nothing new, until Start
    Stop,
    /// Show the last events from the debug log
    Log {
        #[arg(short, default_value_t = 40)]
        n: usize,
        /// Only lines containing this text
        #[arg(short, long)]
        grep: Option<String>,
    },
    /// List titles that are downloading or failed, with progress and notes
    Items,
    /// Send an ntfy message
    Notify { title: String, message: String },
}

fn load_rows(cfg: &Config) -> Result<Vec<catalog::Item>> {
    let p = cfg.data.join("catalog.json");
    let bytes = std::fs::read(&p).with_context(|| format!("{} not found: run `catalog` first", p.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    migrate_old_dirs();
    let data = cli.data.clone().unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/squirreel"));
    let cfg = Config::load(data);
    if matches!(cli.cmd, Cmd::Serve) {
        log::event("service_start", serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "pid": std::process::id()}));
    }
    match cli.cmd {
        Cmd::Catalog { from, save_raw } => {
            let items = match from {
                Some(p) => catalog::parse_raw(&std::fs::read(p)?)?,
                None => catalog::export_live()?,
            };
            if save_raw {
                std::fs::create_dir_all(&cfg.data)?;
                std::fs::write(cfg.data.join("raw.json"), serde_json::to_vec(&items)?)?;
            }
            let (m, e) = catalog::classify(items);
            let rows = catalog::rows(m, e);
            catalog::write(&cfg.data, &rows)?;
            let (nm, ne, nx, gb) = catalog::totals(&rows);
            println!("{nm} movies, {ne} episodes, {nx} extras, {:.2} TB -> {}", gb / 1000.0, cfg.data.display());
        }
        Cmd::Match => {
            let rows = load_rows(&cfg)?;
            let mut st = State::load(&cfg)?;
            let rep = matcher::apply(&cfg, &rows, &mut st)?;
            st.save(&cfg)?;
            println!("already have: {}", rep.matched.len());
            for m in &rep.matched {
                println!("  = {} ({}) <- {}", m.name, m.year, m.file.rel);
            }
            println!("review (same title, different size): {}", rep.review.len());
            for m in &rep.review {
                println!("  ? {} ({}) <- {}", m.name, m.year, m.file.rel);
            }
            println!("in the library folder but not a purchase: {}", rep.unmatched.len());
        }
        Cmd::Serve => {
            let all = load_rows(&cfg).unwrap_or_default(); // first run: the page offers "Read library"
            let ordered: Vec<catalog::Item> = state::queue_order(&all).into_iter().cloned().collect();
            let mut st = State::load(&cfg)?;
            st.sync_catalog(&ordered);
            let app = serve::build(cfg, ordered, st);
            serve::run(app).await?;
        }
        Cmd::Status => {
            let rows = load_rows(&cfg)?;
            let st = State::load(&cfg)?;
            let mut n = std::collections::BTreeMap::<String, (u32, f64)>::new();
            for r in &rows {
                let s = st.entries.get(&r.persistent_id).map(|e| e.status).unwrap_or(Status::Pending);
                let c = n.entry(format!("{s:?}")).or_default();
                c.0 += 1;
                c.1 += r.gb;
            }
            println!("control: {:?}", st.control);
            for (k, (c, g)) in n {
                println!("{k:<12} {c:>5}  {g:>8.1} GB");
            }
            println!("today: {:.2} GB (daily limit {} GB, 0 = none)", *st.ledger.get(&state::today()).unwrap_or(&0) as f64 / 1e9, cfg.daily_gb);
        }
        Cmd::Log { n, grep } => log::tail(n, grep.as_deref()),
        Cmd::Items => {
            let rows = load_rows(&cfg)?;
            let st = State::load(&cfg)?;
            for r in &rows {
                let Some(e) = st.entries.get(&r.persistent_id) else { continue };
                if matches!(e.status, Status::Downloading | Status::Failed) {
                    println!("{:?}\t{}\t{:.2} GB\t{:.2} GB done\tattempts {}\t{}", e.status, r.name, r.gb, e.bytes_done as f64 / 1e9, e.attempts, e.note);
                }
            }
        }
        Cmd::Start => control(&cfg, "start").await?,
        Cmd::Pause => control(&cfg, "pause").await?,
        Cmd::Stop => control(&cfg, "stop").await?,
        Cmd::Notify { title, message } => match notify::send(&cfg, &title, &message, "default", "robot").await {
            Ok(code) => println!("sent (HTTP {code})"),
            Err(e) => bail!("not sent: {e}"),
        },
        Cmd::Doctor => print_doctor(&cfg).await,
        Cmd::InstallService => {
            let p = service::install(cli.data.as_deref())?;
            println!("installed {} ; open {}", p.display(), url(&cfg));
        }
        Cmd::UninstallService => {
            service::uninstall()?;
            println!("removed the LaunchAgent");
        }
        Cmd::Settings => {
            let mut c = cfg.clone();
            if !c.ntfy_topic.is_empty() {
                c.ntfy_topic = "(set)".into();
            }
            println!("{}\n{}", Config::path(&cfg.data).display(), serde_json::to_string_pretty(&c)?);
        }
        Cmd::Setup { media, tv_folder, library, bind, port, no_service } => {
            let mut c = cfg.clone();
            if let Some(v) = media { c.mount_root = v; }
            if let Some(v) = tv_folder { c.tv_folder = v; }
            if let Some(v) = library { c.library_folder = v; }
            if let Some(v) = bind { c.bind = v; }
            if let Some(v) = port { c.port = v; }
            c.validate().map_err(anyhow::Error::msg)?;
            c.save()?;
            println!("settings saved to {}", Config::path(&c.data).display());
            print_doctor(&c).await;
            println!("\nreading purchases from the TV app (this can take a minute)...");
            match catalog::refresh(&c.data) {
                Ok(rows) => {
                    let (nm, ne, nx, gb) = catalog::totals(&rows);
                    println!("{nm} movies, {ne} episodes, {nx} extras, {:.2} TB", gb / 1000.0);
                    let mut st = State::load(&c)?;
                    match matcher::apply(&c, &rows, &mut st) {
                        Ok(rep) => println!("{} already in your library", rep.matched.len()),
                        Err(e) => println!("library folder skipped: {e}"),
                    }
                    st.save(&c)?;
                }
                Err(e) => println!("could not read the library yet: {e}\nyou can retry from the web page (Settings > Read library)."),
            }
            if !no_service {
                let p = service::install(cli.data.as_deref())?;
                println!("background service installed ({})", p.display());
            }
            println!("\nopen {} and press Start.", url(&c));
        }
    }
    Ok(())
}

fn url(cfg: &Config) -> String {
    let host = if cfg.bind == "0.0.0.0" || cfg.bind == "::" { "127.0.0.1" } else { cfg.bind.as_str() };
    format!("http://{host}:{}/", cfg.port)
}

async fn print_doctor(cfg: &Config) {
    let titles = load_rows(cfg).map(|r| r.len()).unwrap_or(0);
    for c in doctor::run(cfg, titles).await {
        let mark = match c["state"].as_str() { Some("ok") => "ok  ", Some("warn") => "warn", _ => "FAIL" };
        println!("[{mark}] {}: {}", c["label"].as_str().unwrap_or(""), c["detail"].as_str().unwrap_or(""));
        if mark != "ok  " && !c["fix"].as_str().unwrap_or("").is_empty() {
            println!("       fix: {}", c["fix"].as_str().unwrap_or(""));
        }
    }
}

async fn control(cfg: &Config, action: &str) -> Result<()> {
    let url = format!("{}api/control/{action}", url(cfg));
    let r = reqwest::Client::new().post(&url).header("X-Requested-With", "squirreel").send().await
        .with_context(|| format!("is `serve` running? {url}"))?;
    if !r.status().is_success() {
        bail!("{url}: {}", r.status());
    }
    println!("{action}: ok");
    Ok(())
}

/// Earlier names (apple-tv-downloader, reelsquirrel): move their state and logs over once.
fn migrate_old_dirs() {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    for old_name in ["reelsquirrel", "apple-tv-downloader"] {
    for (old, new) in [(format!(".local/state/{old_name}"), ".local/state/squirreel"), (format!("Library/Logs/{old_name}"), "Library/Logs/squirreel")] {
        let (o, n) = (home.join(old), home.join(new));
        if o.is_dir() && !n.exists() {
            let _ = std::fs::rename(&o, &n);
        }
    }
    }
}
