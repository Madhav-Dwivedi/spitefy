# spitefy Architecture and Maintainer Guide

This document captures the codebase boundaries, runtime model, storage schema, Windows integrations, and visual QA workflow for ongoing development.

## 1. Crate Boundaries and Dependency Flow

```text
spite-app (egui/eframe UI, cached/virtualized TrackTable, OpenGL + wgpu shaders, Win32 Tray/SMTC/Taskbar/Hotkeys/Startup/IPC, crash logger)
  |
  v  UiRequest / UiResponse channel (bridge/ -> Tokio runtime, FIFO setup, library_read, save, playlist & playback lanes)
spite-core (AppEngine engine/, PlaybackController + VirtualQueue + advance.rs + listening.rs, JamCoordinator, Multi-Seed Autoplay, HistoryImport, Stats, SmartPlaylists, Updater, Scrobbler, DiscordRpc)
  |
  +--> spite-api        Personal-tier Spotify OpenAPI client + PKCE OAuth (127.0.0.1:5589) + GET coalescing
  +--> spite-soloist    Spotify Soloist downloader/updater, KeyVault, Job Object supervisor, WS client
  +--> spite-store      WAL SQLite (spite_v2.db, v10) + atomic settings (settings_v2.json)
  +--> spite-discovery  ReccoBeats client, Recency/Dormancy Taste Engine, Camelot/DJ Flow Sequencer, Radio Studio, Genre cards, Fans Also Like, Fresh Releases, Release Radar, Made For You mixes (engine/)
  +--> spite-lyrics     LRC/TTML + local sidecar .lrc, offline transliteration, LRCLib + NetEase fetchers, offsets (data_dir/lyrics_offsets.json)
  +--> spite-audio      Local scanner + notify watcher (lofty) + rodio/symphonia sink + true gapless/0-12s crossfade + backward seek + mono/normalization/10-band EQ DSP
```

Architectural rules:

- `spite-app` must not depend directly on `spite-audio` or `spite-lyrics`; all local scanning, audio playback, lyrics fetching/offsets, Soloist lifecycle, and API I/O are routed through `spite-core` (`AppEngine`). `spite-app` may import pure DTOs/enums from lower crates (`spite-api`, `spite-discovery`, `spite-soloist`, `spite-store`).
- `spite-cli` exercises `spite-core` without UI dependencies so backend changes can be verified headlessly.
- Spotify endpoints, parameters, scopes, and payload limits must match the Personal-tier OpenAPI specification (`https://developer.spotify.com/reference/web-api/open-api-schema-personal.yaml`).

## 2. Async Bridge and Playback Routing

- **UI <-> Engine separation (`crates/spite-app/src/bridge/`):** The `eframe` render thread never blocks on network I/O or mutexes held across awaits. All actions are dispatched via an `mpsc` `UiRequest` channel (`protocol.rs`) into domain handlers (`settings.rs`, `playback.rs`, `library.rs`, `discovery.rs`) on a background multi-threaded Tokio worker and returned via `UiResponse` events that trigger `ctx.request_repaint()`. Dependent operations are serialized onto dedicated FIFO lanes (`setup_tx` for auth/onboarding/Soloist lifecycle, `library_read_tx` for library and saved-tracks paging, `save_tx` for save/follow mutations, `playlist_tx` for playlist loads and snapshot-checked mutations, and `playback_tx` for playback commands). First-run onboarding uses a standalone 3-step wizard (`views/setup.rs`, documented in `docs/SETUP.md`).
- **Playback serialization & Virtual Queue (`crates/spite-core/src/playback/`):** Split into `mod.rs`, `routing.rs`, `local.rs`, `queue.rs`, `advance.rs`, `listening.rs`, `state.rs`, and `commands.rs`. `listening.rs` accumulates wall-clock audible `listened_ms` independently of seek positions and checkpoints it into `play_history`. Mutating playback commands acquire `cmd_lock` in order and select one active backend:
  - **Virtual Queue (`queue.rs`, `advance.rs`):** Maintains `user_up_next` and `context_upcoming` across Soloist and Local sessions, supporting Play Next, reorder, remove, clear, save-as-playlist, and seamless mixed Local <-> Spotify handoff while yielding cleanly to remote Connect/Jam devices.
  - **Local Audio (`spite-audio`):** Activated for `spite:local:` URIs and local play queues (`LocalPlaybackBackend`), with true gapless pre-queueing (pre-buffered onto the active `rodio::Sink` and promoted before command handling), `0–12s` dual-sink crossfade blending, backward seeking, Mono Audio downmix, per-track ReplayGain with `Quiet`/`Normal`/`Loud` normalization levels + 10-band biquad EQ (`DspSource`), live audio output device hot-switching via `rodio::cpal`, and incremental `notify` folder watching.
  - **Spotify Soloist (`spite-soloist`):** Managed child process attached to a Windows `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` handle so Soloist terminates automatically if `spitefy` exits or crashes. Uses a `KeyVault` trait (`KeyringVault` in production, `MemoryKeyVault` in tests) for credential isolation.
  - **Spotify Connect (`spite-api`):** Used when another Connect device is active or explicitly targeted, avoiding Soloist hijacking during passive Connect / Jam observation.
- **In-album playback:** `play_context_with_fallback_uris` sends `PUT /me/player/play` with `context_uri` + `offset.uri`, retries without `device_id` on transient `404` responses, and falls back to the remaining album track URI list rather than a single track so album order and in-album shuffle remain intact.
- **Jam Companion (`crates/spite-core/src/jam.rs`):** Infers `JamRole` (`None`, `HostOutput`, `Participant`) from Connect state, suppresses Autoplay cleanly (`AutoplayStatus::JamPaused`) without clobbering Sleep Timer suppression, enforces Connect `disallows` only for participants, and validates Jam invite URLs (`https://spotify.link`, `open.spotify.com`, `play.spotify.com`).

## 3. Storage, SQLite Schema, and Migration

- **Directory discovery (`crates/spite-store/src/paths.rs`):** Resolves OS locations under `spitefy` and performs a one-time, non-destructive migration from legacy `spite-fy` folders without overwriting existing files.
- **Settings (`settings_v2.json`):** Serialized atomically via unique temporary files, `sync_all()`, and bounded rename retries so interrupted writes cannot corrupt settings. All fields use `#[serde(default)]` for forward compatibility, covering playback DSP (gapless, crossfade, mono, normalization level), explicit-content filtering, live UI zoom (`0.85`–`1.25`), compact track rows, track-change notifications, Windows startup mode, and HTTP/HTTPS/SOCKS5 proxy configuration (validated via `validate_proxy_config` using `url::Url::parse` and applied directly to `reqwest::ClientBuilder`s via `spite_api::apply_proxy` with loopback `NoProxy`, without mutating process env vars). `AppEngine::storage_usage()` reports SQLite DB (`-wal`/`-shm` included), `cache_dir/{local_covers,covers,lyrics}`, Soloist cache, and log sizes with symlink-safe selective cache clearers (stopping/restarting Soloist when clearing Soloist cache).
- **SQLite (`spite_v2.db`, schema `v10`):** Configured with `WAL` mode, a dedicated read-only reader connection alongside the writer, and `PRAGMA busy_timeout = 5000`. Tables:
  - `api_cache` (TTL-backed Web API response cache + ETag support)
  - `playlist_snapshots` and `playlist_tracks` (offline library snapshots + unshuffled context queue lookahead)
  - `imported_skips` records each imported skip by URI and event timestamp. Import commits history, skips and feedback in the same transaction.
  - `play_history` retains events across restarts. Live playback records elapsed playing time in `listened_ms`. Rows without measured time use the stored duration for statistics. This table drives `Daylist` time-of-day buckets, Recently Played Playlists, Listening Stats / Local Wrapped, and deduped Spotify Extended Streaming History imports via `history_import.rs`.
  - `artist_releases` (Release Radar cache)
  - `discovery_uri_map` (positive and negative ListenBrainz/Last.fm -> Spotify URI cache)
  - `discovery_blocklist` (`"Don't Recommend"` tracks and artists)
  - `playlist_folders` and `playlist_folder_items` (local sidebar folders + Spotify desktop folder JSON import)
  - `similar_artists_cache` and `genre_mix_cache` (cached Artist "Fans Also Like" shelves and Genre/Mood browse mixes)
  - `smart_playlists` (rule-based smart playlist definitions)
  - `local_tracks` (persistent local audio metadata index keyed by path/mtime/size for instant startup)
  - `audio_features_cache` (cached ReccoBeats BPM, energy, valence, danceability, acousticness, Camelot key/mode with 14-day `not_found` TTL)
  - `track_feedback` (implicit completion `>= 50%` and early skip `< 30s` counters + timestamps powering the dormancy gate, skip-ratio penalty, and Autoplay `negativeSeeds`)
- **OS Credential Store (`keyring`):** Stores Spotify OAuth refresh token bundle, Soloist API key, ListenBrainz user token, Last.fm shared secret, and Last.fm session key. Never duplicate secrets into `settings_v2.json` or logs.

## 4. Renderer, Shaders, and Windows Integrations

- **Dual Renderer (`crates/spite-app/src/renderer.rs`, `shader.rs`):** Defaults to `OpenGL` (`glow`) for Windows 11 DWM Mica / Mica Alt / Acrylic window backdrop compatibility (`win_backdrop.rs`). Supports opt-in `wgpu` (used automatically in headless/RDP verification via `SPITE_RENDERER=wgpu`), and automatically retries once with `--renderer-retry` on the alternate backend if startup fails.
- **Single-Instance & Deep Links (`crates/spite-app/src/single_instance.rs`):** Acquires a session- and user-scoped mutex (`Local\spitefy_v2_single_instance_<hash>`) and listens on a matching overlapped named pipe (`\\.\pipe\spitefy_v2_ipc_<hash>`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`) for `"SHOW"` and strictly validated `"URI:spotify:..."` messages. Any `--renderer-retry` handoff explicitly drops the mutex guard before spawning the fallback process.
- **SMTC, App Identity, System Tray, Taskbar, Startup & Global Hotkeys (`win_identity.rs`, `win_smtc.rs`, `win_tray.rs`, `win_taskbar.rs`, `win_startup.rs`, `win_hotkeys.rs`):** Sets the stable `Spitefy.Desktop` AppUserModelID (`SetCurrentProcessExplicitAppUserModelID`) before window creation—matching both Inno Setup shortcuts in `packaging/windows/spitefy.iss` and optional portable Start menu registration (`--register-media-shortcut` or Settings)—so Windows SMTC resolves the app name; syncs WinRT `SystemMediaTransportControls` metadata, album art thumbnails, status, and hardware media keys; registers a notification area icon supporting close-to-tray hide/restore while keeping tray, media keys, hotkeys, and sleep timer active; shows tray balloon notifications (`NIF_INFO`) for Release Radar drops and optional track-change alerts; manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`"spitefy"`) with optional `--minimized` launch; attaches a dedicated `SetWindowSubclass` hook in `win_taskbar.rs` (compatible with both native and custom title bars) that signals `TaskbarButtonCreated`, theme/DPI changes, and `THBN_CLICKED` while running `ITaskbarList3` thumbnail button and progress COM updates in `eframe`'s logic pass (including while minimized); and hooks the main HWND WndProc subclass (`views/titlebar.rs`) on the UI thread for Win32 `RegisterHotKey` global shortcuts and `WM_APPCOMMAND`.
- **In-App Updater & Windows Installer (`crates/spite-core/src/updater.rs`, `packaging/windows/spitefy.iss`):** Checks GitHub Releases (`ETag`-aware, 24h throttled), validates release tag/asset names and trusted GitHub HTTPS URLs, requires and verifies `SHA256SUMS.txt` before extracting, syncs staged binaries (`spitefy.exe` and optional `spite-cli.exe`), and performs a staged `.exe` -> `.old` swap with rollback if swapping or relaunch fails on Windows. Releases ship both a portable `.zip` and a per-user Inno Setup installer (`%LOCALAPPDATA%\Programs\spitefy`, `PrivilegesRequired=lowest`) verified via `packaging/windows/test-installer.ps1`, `test-release.ps1`, and `docs/RELEASE_CHECKS.md` so the in-app updater works without UAC.
- **Crash Hook (`crates/spite-app/src/crash.rs`):** Installs a panic hook and fatal startup logger targeting `<data_dir>/logs/last-crash.log` (scrubbing bearer tokens, query secrets, and proxy credentials) with rotation up to 10 `crash-*.log` files.

## 5. Spotify Personal-Tier Constraints & Quotas

- Use `https://developer.spotify.com/reference/web-api/open-api-schema-personal.yaml` as the endpoint schema reference (`items`/`item` on playlists, `/me/library` and `/me/library/contains` for library/follow mutations, `POST /me/playlists` for playlist creation, `limit <= 10` on `/search` and `/artists/{id}/albums`, `<= 50` on `/tracks`).
- On `429`: if `error.reason == "QUOTA_EXCEEDED"`, trip `quota_blocked_until` and halt retries immediately; otherwise honor `Retry-After` up to a small bounded attempt count.
- Never embed Client Secrets or log access/refresh tokens.

## 6. Visual QA Harness (`SPITE_QA_CMD_FILE`)

`spite-app` includes an offline UI QA mode used on Windows for screenshot verification without live user interaction:

- Set `SPITE_RENDERER=wgpu` (and send the `seed_demo` token to populate deterministic mock playlists, folders, mixes, local files, lyrics, and queue state).
- Point `SPITE_QA_CMD_FILE` at a file holding `<seq>|<token>;<token>;…`. Increase `<seq>` to run the next batch. Tokens include `seed_demo`, `route:home|discover|library|search|settings|stats|theme_studio|shortcuts`, `library_tab:local`, `settings_tab:integrations`, `drawer:queue|devices|history`, `scroll:<px>`, `theme:<id>`, `appearance:dark|light` and `close` (see `views/qa.rs`).
- `single_instance` and `win_tray` automatically bypass global mutexes and tray icon registration whenever `SPITE_QA_CMD_FILE` or `SPITE_QA_CMDS` is set.
- **Headless UI alignment tests (`crates/spite-app/src/views/alignment_tests.rs`):** Exercises actual `egui::Context` layout output (text/icon ink bounds, clip rects, and row centering across fractional DPI scales) without opening a native window or requiring a Spotify account.

## 7. Code Knowledge Graph Community Map

The workspace graph (`.code-review-graph/graph.db`, **2,654 nodes, 43,023 edges across 148 files**) partitions into 10 directory-aligned communities (9 workspace crates + `.github/workflows`) with **5 aggregated cross-community edge pairs and 0 coupling warnings**:

| Community | Path | Nodes | Cohesion |
| :--- | :--- | ---: | ---: |
| `src-draw` | `crates/spite-app` | 911 | 0.160 |
| `engine-local` | `crates/spite-core` | 613 | 0.088 |
| `src-artist` | `crates/spite-discovery` | 230 | 0.094 |
| `src-playlist` | `crates/spite-api` | 209 | 0.162 |
| `src-soloist` | `crates/spite-soloist` | 144 | 0.161 |
| `db-playlist` | `crates/spite-store` | 130 | 0.049 |
| `src-local` | `crates/spite-audio` | 100 | 0.128 |
| `src-parse` | `crates/spite-lyrics` | 69 | 0.137 |
| `workflows` | `.github/workflows` | 66 | 0.970 |
| `commands-cmd` | `crates/spite-cli` | 33 | 0.047 |

Top execution flows (out of 383): `click` (0.731, 60 nodes), `render` (0.721, 59 nodes), `main` (0.698, 106 nodes), `ui` (0.697, 67 nodes), and `fetch_lyrics` (0.681, 37 nodes).

```mermaid
flowchart TD
    App["src-draw (crates/spite-app, 911)"]
    Cli["commands-cmd (crates/spite-cli, 33)"]
    Engine["engine-local (crates/spite-core, 613)"]
    Api["src-playlist (crates/spite-api, 209)"]
    Soloist["src-soloist (crates/spite-soloist, 144)"]
    Store["db-playlist (crates/spite-store, 130)"]
    Discovery["src-artist (crates/spite-discovery, 230)"]
    Audio["src-local (crates/spite-audio, 100)"]
    Lyrics["src-parse (crates/spite-lyrics, 69)"]
    Workflows["workflows (.github/workflows, 66)"]

    App -->|"bridge / render / click (2)"| Engine
    App -.->|"DTOs / auth state (1)"| Api
    Cli -.->|"headless commands"| Engine
    Engine -->|"REST / playback / quota (2)"| Api
    Engine -.->|"process & WS"| Soloist
    Engine -.->|"SQLite & settings"| Store
    Engine -.->|"mixes / radio / radar"| Discovery
    Engine -.->|"gapless / DSP / local"| Audio
    Discovery -->|"Spotify resolution (3)"| Api
    Lyrics -->|"fetch_lyrics (5)"| Engine
```
