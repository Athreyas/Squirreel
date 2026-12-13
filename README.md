# Squirreel 🐿️

**squir·REEL**: a squirrel for your reels.

*Nuts about your movies. Stash every film and show you bought on Apple TV onto your own storage, before winter comes.*

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platform: macOS](https://img.shields.io/badge/platform-macOS-lightgrey.svg)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)
[![crates.io](https://img.shields.io/crates/v/squirreel.svg)](https://crates.io/crates/squirreel)

> **The story behind it:** [1,500 Apple TV purchases, stashed on a NAS](https://monk97.me/writing/squirreel):
> how it started, how it was planned and built, what broke, and how it grew into this app.

Squirreel downloads every movie and TV show you bought in Apple's TV app into a folder or a
NAS, once, unattended, with a web dashboard to watch and control it.

It runs on a Mac and drives Apple's own TV app, so files arrive exactly as the TV app saves
them: in Apple's best HD quality, with Apple's copy protection intact. They play in the TV app
on any Mac that uses the same media folder. The tool **never** touches or removes the copy
protection.

![Squirreel's Overview: library progress, today's usage, free space and charts of the run](docs/squirreel-overview.jpg)

## What it does

- Reads your purchases from the TV app and queues them: newest movies first, then TV shows,
  then extras.
- Asks the TV app to download them one or a few at a time, watches each file arrive, retries
  failures and flags stuck downloads.
- Skips movies you already have in another folder, if you point it at one.
- Honors a daily download limit, with a switch to ignore it.
- Shows everything on one page: progress, speed charts, the queue, and a Settings screen
  for every option. Start, Pause and Stop work from the page.
- Sends phone notifications through [ntfy](https://ntfy.sh), if you want them.
- Keeps running after a crash or reboot, as a macOS LaunchAgent.

## What you need

**A Mac that stays on.** Squirreel runs on a Mac and works through the TV app, which only
exists on macOS. That Mac has to stay on, awake and logged in for as long as the downloads take
(a big library takes days), and ideally all the time so new purchases are picked up.

- **Best:** a Mac mini (or any desktop Mac) that is always on. Any Apple silicon or Intel Mac
  that runs a current macOS and the TV app works.
- **Also fine:** a MacBook, if it stays plugged in and awake. Closing the lid sleeps it unless
  an external display is attached.
- Set it up to stay on (Settings > Setup checks tells you what is missing):
  - System Settings > Energy (or Battery > Options on a laptop): turn on **Prevent automatic
    sleeping when the display is off** and **Start up automatically after a power failure**.
    Squirreel also keeps the Mac awake while it runs.
  - A user must be **logged in**: the TV app does not run at the login screen. After a restart,
    log in again (Screen Sharing works for a Mac with no screen), or turn on automatic login
    if FileVault is off.

**Somewhere to put the files**, about 1 GB per hour of HD video. A library of 1,500 titles
needed about 2.2 TB. Any of these works, as long as the Mac sees it as a folder:

| Storage | How |
|---|---|
| NAS on your network (Synology, QNAP, TrueNAS, Unraid, a Linux or Windows share) | Mount the share over SMB in Finder (Go > Connect to Server, `smb://nas-address/share`), and add it to Login Items so it mounts again after a restart. |
| External drive (USB or Thunderbolt) | Plug it in; it appears under `/Volumes/`. |
| The Mac's own disk | Use a folder such as `/Users/you/Movies`. |

You choose the location in the TV app (Settings > Files) and in Squirreel's Settings >
Storage; both must point to the same folder.

**Your Apple ID** signed in to the TV app, with this Mac **authorized** (TV app > Account >
Authorizations > Authorize This Computer). Without it every download fails with error 3048.

**A good internet connection.** Downloads run at whatever Apple and your line allow (about
20 MB/s here). If your provider has a data cap, set a daily limit in Settings > Downloads.

**Rust**, to install it: <https://rustup.rs>.

## Install

```sh
cargo install squirreel
```

That builds one binary, `squirreel`, into `~/.cargo/bin`. The web page is built in;
there is nothing else to install. Run the same command again to update to a newer version.

To build the latest unreleased code instead: `cargo install --git https://github.com/Athreyas/Squirreel`.

## Set up (5 minutes)

1. **Choose where downloads go** (see the storage table above). In the TV app open **Settings > Files**, press **Change**, and pick a folder there,
   for example `/Volumes/video/AppleTV`. Turn off automatic downloads in the TV app.
2. **Run setup** with the folder that *contains* the TV app's folder:

   ```sh
   squirreel setup --media /Volumes/video --tv-folder AppleTV
   ```

   Add `--library Movies` if `/Volumes/video/Movies` holds movies you already own (they are
   skipped), or `--library ""` to download everything. Setup checks the Mac, reads your
   purchases (macOS asks once to let it control the TV app), and installs the background
   service.
3. **Open the page**: <http://127.0.0.1:8787>. Check **Settings > Setup checks**, then press
   **Start**.

If macOS blocks access to the share, give `squirreel` **Full Disk Access** in System
Settings > Privacy & Security, then restart the service from Settings > Web access.

## Screenshots

| Queue: retry or skip what failed | Settings: every option on one page |
|---|---|
| ![Queue filtered to failed titles](docs/squirreel-queue.jpg) | ![Settings, Downloads section](docs/squirreel-settings.jpg) |

## Using the page

- **Overview:** progress, today's usage, time left, free space, what is downloading now, and
  charts of the whole run (speed, total, per day, busiest hours, biggest and fastest titles).
  The charts refresh every 5 minutes.
- **Queue:** every title, filterable and searchable. Failed titles can be **retried** or
  **skipped**. Skipping only takes a title out of the queue; no file is deleted. Skipped titles
  can be restored.
- **Settings:** storage folders, daily limit, retries and timeouts, notifications (with a test
  button), reading the purchase list again after you buy something, the web address and port,
  and the activity log.

**Pause** and **Stop** both let current downloads finish and start nothing new; the TV app has no
way to cancel a download in progress. Pause is for "the network is busy"; Stop means "stay
stopped until I press Start", even after a restart.

## Settings file

Everything on the Settings page is saved to `~/.local/state/squirreel/settings.json`
(mode 600, because it can hold your ntfy topic). You can edit it by hand while the service is
stopped. Environment variables override it: `SQUIRREEL_MOUNT_ROOT`, `SQUIRREEL_BIND`,
`SQUIRREEL_PORT`, `SQUIRREEL_DAILY_GB`, `SQUIRREEL_PARALLEL`, `SQUIRREEL_NTFY_URL`,
`SQUIRREEL_NTFY_TOPIC`.

| Setting | Default | Meaning |
|---|---|---|
| `mount_root` | `/Volumes/video` | Folder that holds the TV app's media folder |
| `tv_folder` | `AppleTV` | The TV app's media folder inside `mount_root` |
| `library_folder` | `Movies` | Movies you already have, inside `mount_root`; empty = none |
| `daily_gb` | `100` | Daily download limit in GB; `0` = no limit |
| `parallel` | `2` | Titles handed to the TV app at once (1 to 3) |
| `max_attempts` / `retry_after_min` | `3` / `30` | Automatic retries of a failed title |
| `start_grace_s` / `stall_min` | `180` / `15` | When a download counts as never started or stuck |
| `bind` / `port` | `127.0.0.1` / `8787` | Where the page is served |
| `ntfy_url` / `ntfy_topic` | `https://ntfy.sh` / empty | Phone notifications; empty topic = off |

## Command line

```text
squirreel setup              first-time setup (settings, library, service)
squirreel doctor             check the setup and print fixes
squirreel serve              run the page and the downloader in this terminal
squirreel install-service    run at login and restart on failure (LaunchAgent)
squirreel uninstall-service
squirreel start|pause|stop   control a running service
squirreel status|items       queue summary / downloading and failed titles
squirreel catalog|match      re-read purchases / rescan the library folder
squirreel log [-n 40] [-g failed]
squirreel settings           print the settings file
```

## Using it from other devices

The page has **no login**. By default it listens on `127.0.0.1` (this Mac only). To reach it
from a phone or another computer, either use Tailscale or put it behind a reverse proxy that
asks for a login, then set the listen address in Settings > Web access. Buttons on the page
only work with a header that browsers do not send cross-site, so other websites cannot press
them for you.

## Good to know

- **Some titles cannot be downloaded.** Bundles bought in another country's store (they show
  with foreign collection names) can fail with "the TV app never started it". The TV app
  refuses them under your current store; retrying does not help. Changing the Apple ID's
  country to that store usually does. Otherwise skip them.
- "Lists it as downloaded but has no file": remove the download in the TV app (right-click >
  Remove Download), then press Retry.
- The TV app names and arranges the files itself. Do not rename or move them, or the TV app
  loses track of them.
- Logs: `~/Library/Logs/squirreel/` (`events.log` is structured, one JSON object per
  line). State: `~/.local/state/squirreel/`.

## How it works

One Rust binary. It reads the TV app library through JavaScript for Automation
(`osascript -l JavaScript`), asks the app to download a title by its persistent ID, and watches
the TV app's temporary download folder for progress. A title counts as done when a file of
exactly the catalog size appears in the media folder. Downloads are logged as events; the
charts are drawn from that log. The page is plain HTML, CSS and JavaScript embedded in the
binary (`src/web/`).

## Read more

- The full story, from the first script to this app: <https://monk97.me/writing/squirreel>
- Changes and issues: <https://github.com/Athreyas/Squirreel/issues>

## License

MIT. Squirreel is not affiliated with or endorsed by Apple. Apple TV is a trademark of Apple Inc.
