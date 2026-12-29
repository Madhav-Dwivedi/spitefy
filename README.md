# spitefy

Native Rust desktop Spotify client for Windows built on the Personal-tier Spotify Web API, Spotify Soloist, and local audio playback — without Electron, Chromium, WebView2, or reverse-engineered streaming protocols.

> **Archive:** The earlier `v1` prototype is preserved on tag [`v1-archive`](../../tree/v1-archive).
>
> **Notice:** `spitefy` is an independent open-source project and is not affiliated with or endorsed by Spotify AB. Streaming Spotify audio requires a **Spotify Premium** account, a Personal-tier Spotify Developer app owned by a Premium account, and a **Spotify Soloist** API key.

## Overview

| Home & floating player | Now Playing & synced lyrics |
| --- | --- |
| ![spitefy Home view in dark mode](docs/screenshots/home-dark.png) | ![spitefy Now Playing view with synced lyrics](docs/screenshots/now-playing.png) |

| Discover & Radio Studio | Local Files audio library |
| --- | --- |
| ![spitefy Discover Radio Studio and Made For You mixes](docs/screenshots/discover.png) | ![spitefy Local Files tab in Library](docs/screenshots/local-files.png) |

## Capabilities

- **Playback, Virtual Queue, and Connect:** Streams Spotify audio locally through Spotify Soloist and controls remote Spotify Connect speakers and Jam sessions, with `disallows`-aware transport locking, Safe Queue mode, and a `VirtualQueue` supporting mixed Local + Spotify playback, Play Next, drag-to-reorder, remove, clear, and save-as-playlist.
- **Discovery, Taste Engine, and mixes:** Combines Followed-Artist Release Radar (with Windows tray alerts for new drops), ReccoBeats acoustic-feature analysis, recency/dormancy/skip-penalty taste scoring, Camelot/DJ harmonic flow sequencing, multi-seed + negative-seed Autoplay (with ListenBrainz/Last.fm fallback), Song and Artist Radio Studio with acoustic vibe dials, Artist **Fans Also Like** shelves, 12 empty-search Genre & Mood browse cards, 250ms-debounced unified Search (instant local + Spotify) with Search-to-Autoplay, `"Don't Recommend"` SQLite filtering, Spotify Extended Streaming History import, and local **Made For You** mixes (`Daylist`, `Daily Mix 1–3`, `On Repeat`, `Repeat Rewind`, `Weekly Discovery`).
- **Library, Smart Playlists, and Local Audio Pro:** Manages playlists, collaborative/non-owned follows, local SQLite playlist folders (with drag-and-drop and Spotify folder JSON import), Liked Songs, multi-select track operations (`Ctrl+Click`, `Shift+Click`, `Ctrl+A`) with universal drag-and-drop, rule-based **Smart Playlists**, a **Duplicate Cleaner**, CSV/M3U8/XSPF playlist export, and an indexed `FLAC` / `MP3` / `OGG` / `WAV` / `M4A` / `AAC` local library (`Tracks | Albums | Artists | Folders`, live folder watcher, true gapless playback, `0–12s` crossfade, Mono Audio downmix, ReplayGain normalization levels `Quiet`/`Normal`/`Loud`, and a 10-band biquad EQ popover).
- **Listening Stats & Local Wrapped:** Tracks play history locally in SQLite (with Spotify Extended Streaming History JSON import) with a dedicated **Stats** view featuring `7d` / `30d` / `This Year` / `All Time` timeframes, KPI cards, a 7×24 listening clock heatmap, Top Tracks/Artists/Albums, and 960×540 shareable PNG card export.
- **Lyrics, Mini Player, and Theme Studio:** Fetches syllable-, word-, and line-synced lyrics (local sidecar `.lrc`, LRCLib, and NetEase TTML) with offline pure-Rust transliteration (Japanese Romaji, Korean Hangul, Chinese Pinyin, Cyrillic), click-to-seek, and per-track timing offsets; includes a 3-mode Mini Player (`Standard`, `MicroBar`, `LyricsStrip`), live UI Zoom (`85%`–`125%`), Compact Track Rows, 31 built-in theme presets, an in-app **Theme & Kawarp Shader Studio**, OpenGL or `wgpu` rendering, and Windows 11 Mica / Acrylic backdrops.
- **Windows desktop integration, Settings Parity & updater:** Publishes metadata, artwork, and timeline controls to Windows SMTC, adds a Windows Taskbar thumbnail toolbar (`ITaskbarList3` Prev/Play-Pause/Next + progress), supports customizable in-app shortcuts and Win32 global hotkeys (`RegisterHotKey`), Launch on Windows Startup (`HKCU\...\Run` with optional `--minimized`), track-change tray notifications, explicit-content filtering in Autoplay & Radio, a Storage Usage breakdown with one-click Cover/Soloist cache clearing, HTTP/HTTPS/SOCKS5 proxy configuration, a Local Audio output device picker + Windows Volume Mixer shortcut, zero-CPU close-to-tray hiding, single-instance `spotify:` URI forwarding, Discord Rich Presence, ListenBrainz/Last.fm scrobbling, and an in-app GitHub Releases updater with `SHA256SUMS.txt` verification.

## Setup

### 1. Create a Spotify Developer App (Personal tier)

1. Open the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard) while signed in with your **Spotify Premium** account.
2. Create an app and register this exact Redirect URI under **Redirect URIs**:
   ```text
   http://127.0.0.1:5589/callback
   ```
   Loopback `127.0.0.1` is required (`localhost` and wildcards are rejected by Spotify OAuth).
3. Personal-tier apps allow the app owner plus up to 5 users listed on the app's **User Management** page; other accounts receive `403`.
4. Copy the 32-character Client ID into `.env` (gitignored) or enter it in the **Setup Wizard** / **Settings -> Spotify & Soloist** in the app:
   ```dotenv
   SPOTIFY_CLIENT_ID=0123456789abcdef0123456789abcdef
   ```

### 2. Sign in and configure Spotify Soloist

Launch the GUI (`cargo run -p spite-app`) and complete the Setup Wizard, or configure both from the CLI:

```powershell
cargo run -p spite-cli -- auth
cargo run -p spite-cli -- soloist save-key <YOUR_SOLOIST_API_KEY>
```

Both OAuth refresh tokens and the Soloist API key are stored in the Windows Credential Manager (`keyring`). When enabled, `spite-soloist` downloads and supervises the Soloist companion binary inside a Windows Job Object so no orphan background processes remain on exit.

### 3. Optional integrations

- **Local Files:** Open **Library -> Local Files** to index local music directories (`FLAC`, `MP3`, `OGG`, `WAV`, `M4A`, `AAC`) without requiring an active Spotify sign-in.
- **ListenBrainz / Last.fm / Discord:** Configure ListenBrainz username and user token, Last.fm API credentials and browser authorization, Discord Rich Presence Application ID, and Autoplay in **Settings -> Discovery & Autoplay** and **Settings -> Integrations & Scrobbling**.

## Building and testing

Prerequisites: Windows 10/11 (x64), Rust `1.87` or newer (Edition 2024), and Visual Studio C++ Build Tools with the Windows 10/11 SDK (`rc.exe` is required for embedding the Windows application icon and version metadata).

```powershell
# Run the desktop application
cargo run -p spite-app

# Run lints and tests (tests run serially for shared loopback OAuth port checks)
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -- --test-threads=1

# Build optimized release binaries (spitefy.exe and spite-cli.exe)
cargo build --release -p spite-app -p spite-cli
```

## Workspace layout

| Crate | Responsibility |
| --- | --- |
| `crates/spite-app` | `eframe` / `egui` desktop UI, OpenGL + `wgpu` Kawarp shader, Theme Studio, 3-mode Mini Player, Stats view, live UI zoom & compact rows, tray & notifications, SMTC, Win32 Taskbar toolbar, global hotkeys, Windows Startup `Run` key, single-instance IPC, crash logger |
| `crates/spite-core` | `AppEngine`, `PlaybackController` + `VirtualQueue`, Connect Jam coordinator, Multi-Seed Autoplay, Extended History importer, Listening Stats, Smart Playlists & Duplicate Cleaner, Storage usage & cache clearers, HTTP/SOCKS5 proxy wiring, GitHub Releases updater, Discord IPC, ListenBrainz/Last.fm scrobbler |
| `crates/spite-api` | Authorization Code + PKCE flow (`127.0.0.1:5589`) and Personal-tier OpenAPI REST client with single-flight GET coalescing and quota/403 guards |
| `crates/spite-soloist` | Official Spotify Soloist installer/updater, `KeyVault` abstraction, Windows Job Object supervisor, typed WebSocket client |
| `crates/spite-store` | Bundled WAL SQLite database (`spite_v2.db`, schema v8), playlist folders, smart playlists, local track index, audio features & track feedback cache, atomic `settings_v2.json` |
| `crates/spite-discovery` | ReccoBeats client, Recency/Dormancy Taste Engine, Camelot/DJ Flow Sequencer, personalized mixes, Song/Artist Radio Studio, Genre/Mood browse cards, Fans Also Like, Fresh Releases, Release Radar, cached Spotify URI resolution |
| `crates/spite-lyrics` | LRC, enhanced LRC, TTML, and local sidecar `.lrc` loaders, offline transliteration (Romaji/Hangul/Pinyin/Cyrillic), LRCLib + NetEase fetchers, and per-track offsets |
| `crates/spite-audio` | Recursive filesystem scanner + `notify` folder watcher, `lofty` tag/artwork/ReplayGain reader, and `rodio`/`symphonia` true gapless + `0–12s` crossfade playback, mono downmix, normalization levels & 10-band biquad EQ DSP |
| `crates/spite-cli` | Headless verification and automation CLI covering auth, Soloist, playback, Jam, discovery, stats, updates, scrobbling, and local files |

Additional contributor notes and system boundaries are documented in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Keyboard shortcuts

In-app shortcuts and optional system-wide Windows hotkeys (`RegisterHotKey`) can be customized in **Settings -> Shortcuts & Hotkeys**. Default bindings:

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause (when text inputs and modals are closed) |
| `Ctrl+Left` / `Ctrl+Right` | Previous / Next track |
| `Alt+Left` / `Alt+Right` | Navigation history Back / Forward |
| `Ctrl+K` | Open or close Command Palette |
| `Ctrl+F` | Filter tracks and shelves on the active page |
| `Ctrl+,` | Open or close Settings overlay |
| `Ctrl+M` | Toggle compact Mini Player window |
| `Ctrl+A` | Select all tracks in the active track list |
| `L` | Toggle full-screen Now Playing / Lyrics stage |
| `M` | Mute / unmute volume |
| `Ctrl+Q` | Quit application (bypasses Close to System Tray) |
| `Esc` | Dismiss active menu, modal, selection, filter, Now Playing, or Mini Player |

## Headless CLI reference

```powershell
cargo run -p spite-cli -- status
cargo run -p spite-cli -- auth [client_id]
cargo run -p spite-cli -- soloist save-key <api_key>
cargo run -p spite-cli -- soloist play [uri]
cargo run -p spite-cli -- search "<query>"
cargo run -p spite-cli -- library
cargo run -p spite-cli -- queue
cargo run -p spite-cli -- jam status
cargo run -p spite-cli -- discover mixes
cargo run -p spite-cli -- radio song "<track>" --artist "<artist>" --popularity balanced
cargo run -p spite-cli -- lyrics fetch "<title>" --artist "<artist>"
cargo run -p spite-cli -- lyrics offset <track_key> <offset_ms>
cargo run -p spite-cli -- local scan [dir]
cargo run -p spite-cli -- stats [7d|30d|year|all]
cargo run -p spite-cli -- update check
cargo run -p spite-cli -- scrobble status
cargo run -p spite-cli -- discord status
```

Run `cargo run -p spite-cli -- --help` for the complete list of subcommands.

## Data, storage, and crash logs

- **Settings:** `%APPDATA%\spitefy\config\settings_v2.json`
- **Database and Soloist runtime:** `%LOCALAPPDATA%\spitefy\data\spite_v2.db` and `%LOCALAPPDATA%\spitefy\data\soloist`
- **User themes:** `%LOCALAPPDATA%\spitefy\data\themes`
- **Crash and panic logs:** `%LOCALAPPDATA%\spitefy\data\logs\last-crash.log` (retains the latest 10 `crash-<timestamp>.log` files; tokens and environment variables are never written to crash reports)
- **Credentials:** Windows Credential Manager entries for Spotify OAuth tokens, Soloist API key, ListenBrainz token, Last.fm API secret, and Last.fm session key

## License and third-party notices

`spitefy` is licensed under the **GNU General Public License v3.0 (`GPL-3.0-only`)**. See [LICENSE](LICENSE) for the full license text and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for upstream credits and bundled font/icon licenses.
