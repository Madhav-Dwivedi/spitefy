# spite-fy

A fast, lightweight, native Rust desktop Spotify client for **Windows 11** built with `egui`/`eframe` and `wgpu` — zero Electron, zero Chromium, zero WebView2.

> **Disclaimer:** `spite-fy` is an independent open-source project and is not affiliated with or endorsed by Spotify AB. Streaming requires a **Spotify Premium** account and a **Spotify Soloist API key**.

## Features

- **Native Graphics & Themes:** Hardware-accelerated DirectX 12 / Vulkan rendering (`wgpu`) with an animated Kawarp album-art backdrop shader, optional OpenGL + Windows 11 Mica/Acrylic window translucency mode, dynamic album-art accent extraction, and 5 JSON themes (`Fluent (Mica)`, `Apple Music`, `Spicy`, `Spinning Record`, `reCover`) plus user-creatable JSON themes.
- **Spotify Premium Playback via Soloist:** Supervised local [Spotify Soloist](https://developer.spotify.com/) daemon (auto-downloaded from Spotify's official CDN, managed via Windows Job Objects and OS credential storage) with configurable disk cache, gapless pre-queueing, and Spotify Connect device switching.
- **First-Class Local Files & DSP Suite:**
  - Recursively scans user music folders with live filesystem watching (`notify`) and 3-tier matching (`spotify:local:` URI, artist/title/duration, and manual **Relink local file**).
  - Embedded album art and local `.lrc` / tag lyrics extraction.
  - Shared Windows WASAPI audio output device selector (for both Soloist and Local Files).
  - Local Files DSP pipeline: 10-band ISO peaking EQ (`31 Hz–16 kHz`, `±12 dB`) + Preamp + soft limiter, 7 built-in presets + custom presets, pitch-preserving WSOLA speed control (`0.50x–2.00x`) with optional **Link pitch (Nightcore / Slowed)**, equal-power crossfade (`0–12 s`), and ReplayGain support.
- **Synced Karaoke Lyrics & Visualizer:** Word/syllable-level LRC & TTML karaoke highlighting, 24-band spectrum visualizer (from local PCM or on-demand WASAPI loopback capture for Spotify streams), and per-track lyric timing offset.
- **Windows Desktop Integration:** Windows SMTC media controls, System Tray icon + minimize/close-to-tray, Taskbar thumbnail Prev/Play/Pause/Next buttons, global media hotkeys (`Ctrl+Alt+Space/Left/Right/M`), and an always-on-top Mini Player (`Ctrl+M`).
- **Queue & Integrations:** Track context menus (`Play next`, `Add to queue`, per-playlist skip toggles), persistent resume queues, optional Personal Spotify Developer Web API (`user-library-*`, `user-follow-*`, Connect transfer), Discord Rich Presence, ListenBrainz, and Last.fm scrobbling.

## Prerequisites & Build

- **Windows 10/11 (x64)** with MSVC Build Tools (`Desktop development with C++`) and Windows 10/11 SDK
- **Rust toolchain** (`1.85`+)

```powershell
# Run in debug mode
cargo run -p spite-app

# Build optimized release binary (target\release\spite-fy.exe)
cargo build --release -p spite-app

# Run workspace unit tests (run serially for shared loopback OAuth port tests)
cargo test --workspace -- --test-threads=1
```

## Setup

1. **Sign in to Spotify:** Launch `spite-fy` and click **Sign in with Spotify** to authorize the read-only browse/library session (`http://127.0.0.1:5588/login`).
2. **Spotify Soloist (Audio Streaming):**
   - Create/obtain a Soloist API key in the Spotify Developer Dashboard.
   - Open **Settings → Spotify Soloist**, paste your key, and click **Save key**. `spite-fy` downloads the official `soloist.exe` binary into `%LOCALAPPDATA%\spite-fy\spite-fy\data\soloist\bin\` and pairs it as the `spite-fy` Connect device.
3. **Optional Personal Spotify Developer App (Likes, Follows & Connect Device Picker):**
   - In the Spotify Developer Dashboard, add `http://127.0.0.1:5589/personal-api/callback` as a Redirect URI.
   - Open **Settings → Spotify account & Web API**, enter your 32-character Client ID, click **Save ID**, then click **Connect Developer App**.
4. **Custom Themes:** Drop custom `*.json` theme presets (matching [themes/fluent-mica.json](./themes/fluent-mica.json)) into `%LOCALAPPDATA%\spite-fy\spite-fy\data\themes\`.

## Workspace Layout

```text
crates/
  spite-engine/   # Read-only Spotify browse/history session, Soloist supervisor, Local Files & DSP
  spite-lyrics/   # LRC / enhanced LRC / TTML parsers, LRCLIB & Unison providers, lyric cache
  spite-visuals/  # Theme presets, dynamic album-art accents, wgpu/glow Kawarp backdrop shader, DWM/Mica
  spite-app/      # egui/eframe UI, playback bridge, Windows desktop/SMTC/tray, Discord & scrobbling
themes/           # Built-in JSON theme presets bundled at compile time
```

## License

Licensed under the [MIT License](./LICENSE). See [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) for third-party attributions and runtime binary notices.
