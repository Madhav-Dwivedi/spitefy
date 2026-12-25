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

- **Playback and Connect:** Streams Spotify audio locally through Spotify Soloist and controls remote Spotify Connect speakers and Jam sessions, with `disallows`-aware transport locking, Safe Queue mode, and unshuffled playlist/album context lookahead beyond the 20-track API limit.
- **Discovery and mixes:** Combines Followed-Artist Release Radar, personalized ListenBrainz and Last.fm feeds, Song and Artist Radio Studio, Autoplay queue continuation, `"Don't Recommend"` SQLite filtering, and local **Made For You** mixes (`Daylist`, `Daily Mix 1–3`, `On Repeat`, `Repeat Rewind`, `Weekly Discovery`).
- **Library and local files:** Manages playlists, collaborative/non-owned follows, local SQLite playlist folders (with drag-and-drop and Spotify folder JSON import), Liked Songs, dedicated Album views with in-album order and shuffle, and a local `FLAC` / `MP3` / `OGG` / `WAV` / `M4A` / `AAC` scanner and player (`lofty` + `rodio`).
- **Lyrics and visuals:** Fetches syllable-, word-, and line-synced lyrics (LRCLib + NetEase TTML) with per-track timing offsets, alongside 31 data-driven theme presets, cover-reactive accent tinting, OpenGL or `wgpu` rendering, and Windows 11 Mica / Acrylic backdrops.
- **Windows desktop integration:** Publishes metadata, artwork, and timeline controls to Windows System Media Transport Controls (SMTC), provides a system tray icon with close-to-tray behavior, enforces single-instance launches with `spotify:` URI forwarding, updates Discord Rich Presence over local named-pipe IPC, and scrobbles to ListenBrainz and Last.fm.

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
| `crates/spite-app` | `eframe` / `egui` desktop UI, OpenGL + `wgpu` Kawarp shader, themes, lyrics view, tray, SMTC, single-instance IPC, crash logger |
| `crates/spite-core` | `AppEngine`, `PlaybackController`, Connect Jam coordinator, Autoplay scheduler, Discord IPC, ListenBrainz/Last.fm scrobbler |
| `crates/spite-api` | Authorization Code + PKCE flow (`127.0.0.1:5589`) and Personal-tier OpenAPI REST client with quota/403 guards |
| `crates/spite-soloist` | Official Spotify Soloist installer/updater, Windows Job Object supervisor, typed WebSocket client |
| `crates/spite-store` | Bundled WAL SQLite database (`spite_v2.db`), playlist folders, cache/history pruning, atomic `settings_v2.json` |
| `crates/spite-discovery` | Personalized mixes, Song/Artist Radio Studio, Fresh Releases, Release Radar, cached Spotify URI resolution |
| `crates/spite-lyrics` | LRC, enhanced LRC, and TTML parsers alongside LRCLib + NetEase fetchers and per-track offset storage |
| `crates/spite-audio` | Local filesystem scanner, `lofty` tag/artwork reader, and `rodio`/`symphonia` audio playback backend |
| `crates/spite-cli` | Headless verification and automation CLI covering auth, Soloist, playback, Jam, discovery, scrobbling, and local files |

Additional contributor notes and system boundaries are documented in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause (when text inputs and modals are closed) |
| `Ctrl+Left` / `Ctrl+Right` | Previous / Next track |
| `Alt+Left` / `Alt+Right` | Navigation history Back / Forward |
| `Ctrl+K` | Open or close Command Palette |
| `Ctrl+F` | Filter tracks and shelves on the active page |
| `Ctrl+,` | Open or close Settings overlay |
| `Ctrl+M` | Toggle compact Mini Player window |
| `L` | Toggle full-screen Now Playing / Lyrics stage |
| `M` | Mute / unmute volume |
| `Ctrl+Q` | Quit application (bypasses Close to System Tray) |
| `Esc` | Dismiss active menu, modal, filter, Now Playing, or Mini Player |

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
