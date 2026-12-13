# CLAUDE.md: squirreel

Rust, one binary, web UI embedded from `src/web/`. Read `README.md` first. Maintainer-only
notes (deployment, lab details, the old Python catalog) live in `local/`, which is gitignored
and never published. If `AGENT.md` exists (gitignored), read it first: it holds the
maintainer's private project memory (history, deployment, open items).

## Hard rules (do not reopen)

- **Never remove, bypass or work around FairPlay/DRM**, or use tools that do. Files play only
  in Apple's TV app.
- **Never rename, move or reorganise files** in the TV app's media folder; the TV app owns that
  layout. Never write to the library folder (`library_folder`); `match` only reads it.
- **Never let a download land on the internal disk** by accident: if the media folder is not
  reachable, do nothing.
- Never handle Apple ID credentials.
- Secrets (the ntfy topic) live only in `settings.json` (mode 600) or env vars: never in the
  repo, logs, API responses (`/api/settings` masks it) or output.
- Logs go in `~/Library/Logs/squirreel/`, state and settings in
  `~/.local/state/squirreel/`.
- Every POST endpoint must call `guard()` (X-Requested-With header).
- Keep personal data (purchase lists, IPs, hostnames) out of tracked files.

## Layout

- `config.rs`: settings (defaults < `settings.json` < `SQUIRREEL_*` env), validation.
- `serve.rs`: axum app and JSON API; `App::cfg()` returns a live snapshot (settings change at
  runtime). A purchase-list refresh restarts the process when launchd supervises it.
- `runner.rs`: the download loop. `tvapp.rs`: JXA calls. `catalog.rs`, `matcher.rs`: purchases
  and the already-owned scan. `doctor.rs`: setup checks. `service.rs`: LaunchAgent.
- `src/web/`: `index.html`, `app.css` (design tokens at the top, the only place colours live),
  `app.js` (Overview, Queue, Settings; hash routing).

## Facts (settled by testing)

- `Application('TV').libraryPlaylists[0].tracks` has the purchases; query by persistentID
  (bulk per-track reads take minutes). `download` returns at once; the app downloads in the
  background, in practice one at a time; there is **no cancel**, so Stop = finish current.
- Progress: `<tv_folder>/Downloads-TV/*.tmp/Info.plist` (`size`, `bytes-read`). Done = a file
  in the media folder whose size equals the catalog size exactly.
- Error 3048 = Mac not authorized for the Apple ID. Bundles bought in another country's store
  never start ("never started"); retrying does not help.
- A `fileTrack` with no location = the TV app thinks it downloaded but has no file; the user
  must remove the download in the TV app.
- SMB listings can show stale entries and Unicode-normalization quirks.

## Debugging

- `squirreel log [-n 40] [-g text]` or Settings > Activity log (`events.log`, JSON
  lines: service_start, reconcile, start, progress, finished, failed, broken_track, notice,
  ntfy, control, settings, library, heartbeat every 5 minutes).
- `squirreel doctor`, `status`, `items` work without the service.
- Rebuild and restart with `scripts/install.sh` (set `CODESIGN_ID` so macOS privacy grants
  survive rebuilds).
- Screenshot the UI with headless Chrome over CDP after a 5 s wait; `--screenshot` fires before
  the data loads because the page keeps an SSE connection open.
