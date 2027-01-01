# spitefy Product Roadmap & Technical Plan (`v0.3.0` – `v0.5.0`)

This document captures the phased design and engineering plan for **spitefy** following `v0.2.0`.

> **Status:** **Completed (`v0.5.0`)** — All three roadmap phases (PRs `#3`–`#16`) plus the `v0.5.0` follow-up milestones (PRs `#18`–`#31`: TrackTable performance, Discovery v2, Workspace Refactor Pass, and Gapless/Crossfade Local Audio + Spotify Desktop Settings Parity) have been implemented and merged into `main`. A few implementation details were refined for Windows reliability (e.g., `Shell_NotifyIconW` `NIF_INFO` tray balloon notifications for unpackaged `.exe` compatibility, `rodio::cpal` audio endpoint enumeration alongside a Windows Volume Mixer shortcut, and `.conf` theme files in Theme Studio).

---

## Guiding Principles & Guardrails

1. **Windows-Only Native Craft:** `spitefy` targets Windows 10/11 (x64) exclusively. Lean directly into native Win32/WinRT capabilities (DWM Mica/Acrylic, SMTC, `ITaskbarList3`, Jump Lists, WASAPI, `RegisterHotKey`, Windows Toast Notifications, Job Objects) without cross-platform abstraction drag.
2. **Official APIs Only (Personal-Tier OpenAPI):** Strictly use endpoints, scopes, and payload limits documented in `open-api-schema-personal.yaml` (`limit <= 10` on `/search` and `/artists/{id}/albums`, `<= 50` on `/tracks`, `/me/library` mutations, `items`/`item` on playlists) alongside official Spotify Soloist. Never use reverse-engineered Spotify internals or feed Spotify metadata into ML/AI models.
3. **Strict Crate Boundaries:** `spite-app` never depends directly on `spite-audio` or `spite-lyrics`. All I/O, playback, discovery, lyrics, updating, and OS integration logic is routed through `spite-core` (`AppEngine`) over the exhaustive `UiRequest`/`UiResponse` bridge (`crates/spite-app/src/bridge/`), and exercised headlessly via `spite-cli`.
4. **Offline-First & Quota-Conscious:** Every discovery, search, stats, and updater flow caches aggressively in `spite_v2.db`, coalesces duplicate in-flight requests, respects `429 QUOTA_EXCEEDED` immediately, and degrades gracefully when offline or when optional integrations (Last.fm / ListenBrainz) are unconfigured.

---

## Milestone Dependency Overview

```mermaid
flowchart LR
    V3["v0.3.0: Discovery + Virtual Queue + Updater/Perf"] --> V4["v0.4.0: Power-User UI + Lyrics Stage + Win11 Ergonomics"]
    V4 --> V5["v0.5.0: Local Audio Pro + Stats/Smart Playlists + Theme Studio"]
```

---

## Phase 1: `v0.3.0` — Seamless Discovery, Virtual Queue & Reliability Foundation ✅ (PRs `#3`–`#6`)

**Goal:** Make finding and queueing new music feel as effortless as native Spotify/Spotifast (strictly on official APIs), unlock editable and mixed Local+Spotify queues, and establish self-updating + runtime performance foundations.

### 1.1 Seamless Spotify-Like Discovery & Unified Search
- **Debounced Live Unified Search (`spite-core`, `spite-app`, `spite-store`):**
  - Upgrade `views/search.rs` to fire instant local matches (cached `playlist_snapshots`, `playlist_tracks`, Liked Songs, and `spite-audio` local tracks) on every keystroke while debouncing Spotify `GET /search` calls (`~250ms`) with monotonic request-ID / cancellation tokens so stale responses are dropped and quota isn't wasted.
  - Add inline query scope chips / prefixes (`all`, `local:`, `liked:`, `artist:`, `album:`, `playlist:`).
- **Empty-Search Genre & Mood Browse Cards (`spite-discovery`, `spite-app`):**
  - When the search bar is empty, render a curated grid of colorful Genre & Mood tiles (e.g., *Lo-Fi*, *Indie Rock*, *Synthwave*, *Hip-Hop*, *Electronic*, *Focus*, *Late Night*, *Workout*).
  - Clicking a tile generates a playable mix via Last.fm `tag.getTopTracks` / ListenBrainz radio + Spotify search fallback, resolving and caching URIs in `discovery_uri_map` (SQLite TTL cache so revisiting a genre costs 0 quota).
- **"Fans Also Like" on Artist Pages (`spite-discovery`, `spite-core`, `spite-app`):**
  - Since `GET /artists/{id}/related-artists` is unavailable on Personal tier, power a **"Fans Also Like"** shelf inside `views/detail/artist.rs` using Last.fm `artist.getSimilar` + ListenBrainz similar artists, resolved to Spotify artist IDs and cached in `spite_v2.db`.
  - Gracefully omit or fall back when offline or unresolvable.
- **Zero-Friction Search-to-Autoplay & 1-Click Radio (`spite-core`, `spite-app`):**
  - Playing a single track from Search automatically arms `AutoplayCoordinator` with that track as the seed (when Autoplay is enabled), replicating Spotify's "pick a song from search and keep vibing" flow without opening Radio Studio.
  - Add 1-click **"Start Song Radio"** / **"Start Artist Radio"** actions directly on search result rows, track context menus, and artist headers.
- **Release Radar Alerts (`spite-discovery`, `spite-core`, `spite-app`):**
  - Optional background Release Radar check (throttled, e.g. once per 12h) that diffs newly discovered releases against `artist_releases` in SQLite and fires a native Windows toast notification (clickable to open Discover -> Release Radar).

### 1.2 Spitefy Virtual Queue & Mixed Local + Spotify Playback
- **Virtual Queue Engine (`crates/spite-core/src/playback/queue.rs`):**
  - Introduce a `VirtualQueue` managed by `PlaybackController` for **Soloist** and **Local** sessions:
    - Separates `user_up_next: VecDeque<TrackRef>` (explicitly queued / Play Next items) from `context_upcoming: VecDeque<TrackRef>` (remaining playlist/album/mix tracks).
    - Supports `play_next(TrackRef)`, `append_to_queue(TrackRef)`, `reorder(from, to)`, `remove(index)`, `clear_up_next()`, and `save_as_playlist(name)` (creates a Spotify playlist via `POST /me/playlists` for Spotify tracks, or a local playlist for mixed/local tracks).
    - **Mixed Local + Spotify playback:** When the current track nears/reaches completion, `PlaybackController` inspects the head of `VirtualQueue`: if `spite:local:*`, it transitions cleanly to `LocalPlaybackBackend` (and pauses Soloist); if `spotify:track:*`, it stops local audio and plays on Soloist.
    - **Clean Connect/Jam Yield:** Whenever `choose_route` detects a remote Connect device or active Jam session, `VirtualQueue` pauses its auto-advance ownership and falls back to Connect's native queue state so `spitefy` never fights remote devices.
- **Queue Drawer UI (`crates/spite-app/src/views/drawer.rs`):**
  - Add drag-to-reorder handles, per-row remove (`×`), **"Clear Up Next"**, **"Save as Playlist"**, and subtle source badges (`Local` vs `Spotify`) in the Queue drawer.

### 1.3 In-App GitHub Releases Updater
- **Update Service (`crates/spite-core/src/updater.rs`):**
  - Queries `https://api.github.com/repos/Madhav-Dwivedi/spitefy/releases/latest` (respecting `ETag` and 24h throttle stored in `AppSettings::last_update_check_epoch`).
  - Compares semver tag (`vX.Y.Z`) against `env!("CARGO_PKG_VERSION")`.
  - Downloads `spitefy-<tag>-windows-x64.zip` and `SHA256SUMS.txt` into `%LOCALAPPDATA%\spitefy\data\updates\`.
  - Verifies SHA-256 digest before extracting; refuses to apply on mismatch.
  - **Safe Windows Self-Replace & Relaunch:** Extracts new `spitefy.exe` (and `spite-cli.exe` if co-located), renames the running `spitefy.exe` to `spitefy.exe.old` (Windows allows renaming a running executable), moves the new binary into place, releases the single-instance mutex, spawns the new process, and exits cleanly. Deletes any leftover `*.old` on next startup.
- **Update UI (`crates/spite-app/src/views/chrome.rs`, `settings.rs`):**
  - Non-intrusive top/footer update banner when a newer release is found, with expandable Markdown release notes, **"Dismiss for this version"**, and **"Update & Restart"** button with download progress bar.
  - Manual **"Check for Updates"** button + current version + channel info in **Settings -> About / Updates**.

### 1.4 Performance, Quota & Test Isolation Polish
- **Idle & Startup Profiling (`crates/spite-app/`):**
  - Lazy/viewport-culled album art decoding and LRU texture eviction (`art.rs`) to keep VRAM/RAM flat on large libraries.
  - Suspend continuous shader repainting when the window is minimized, occluded, or hidden in the system tray (near-0% idle GPU/CPU).
- **API Request Coalescing & Offline Visibility (`spite-api`, `spite-core`, `spite-app`):**
  - Deduplicate concurrent identical `GET` requests in `SpotifyApiClient` (single-flight map) to eliminate redundant quota burn during rapid navigation.
  - Surface an explicit **Offline / Quota-Paused** status pill in chrome and a **Cache Health & Size** section in Settings (with selective cache clear).
- **Dev-Machine Test Isolation (`spite-soloist`):**
  - Inject a testable secret-store trait (or temp-scoped mock) into `SoloistManager` tests so `set_enabled_retries_when_enabled_in_error_or_setup_required` never reads the developer's live Windows Credential Manager.

### Phase 1 Storage & Settings Additions
- `AppSettings`: `auto_check_updates: bool` (default `true`), `last_update_check_epoch: u64`, `dismissed_update_tag: String`, `release_radar_notifications: bool` (default `true`).
- `spite_v2.db`: `similar_artists_cache (artist_id, similar_json, updated_at)`, `genre_mix_cache (slug, tracks_json, updated_at)`.

### Phase 1 Verification & PR Slices
- **PR 1.1:** `spite-soloist` keyring test isolation + `spite-api` single-flight coalescing + idle tray/minimized repaint throttling.
- **PR 1.2:** In-app GitHub Releases updater (`spite-core/updater.rs` + SHA256 verification tests + Settings/banner UI + `spite-cli update check`).
- **PR 1.3:** `VirtualQueue` + mixed Local/Spotify handoff + editable Queue drawer UI + unit tests.
- **PR 1.4:** Debounced unified Search + empty-search Genre/Mood cards + Artist "Fans Also Like" + Search-to-Autoplay + Release Radar toasts.

---

## Phase 2: `v0.4.0` — Power-User UI, Lyrics Stage & Windows 11 Native Ergonomics ✅ (PRs `#7`–`#9`, `#14`–`#15`)

**Goal:** Elevate daily desktop ergonomics to best-in-class Windows 11 native quality — fast keyboard/mouse workflows, richer Now Playing & Lyrics experience, and deep Windows shell integration.

### 2.1 Power-User Track & Library Workflows
- **Multi-Select Track Operations (`crates/spite-app/src/state.rs`, `views/widgets.rs`, `views/detail/`):**
  - Add `selected_track_indices: BTreeSet<usize>` + `selection_anchor: Option<usize>` per active track table (`Ctrl+Click` toggle, `Shift+Click` range select, `Ctrl+A` select all, `Esc` clear).
  - Context menu and floating selection action bar: **Play Next (N)**, **Add to Queue (N)**, **Add to Playlist (N)**, **Save/Unsave Liked (N)**, **Remove from Playlist (N)**.
- **Universal Drag-and-Drop (`crates/spite-app/src/views/`):**
  - Extend existing sidebar/playlist drag payload to support dragging single or multi-selected tracks onto:
    - Any owned playlist in the sidebar (adds tracks via serialized mutation lock)
    - The Queue drawer (inserts at drop index in `VirtualQueue`)
    - Playlist detail view (reorder owned playlist tracks)
- **Customizable Keyboard Shortcuts & Global Windows Hotkeys (`spite-store`, `spite-app`):**
  - Add `keybindings: HashMap<String, String>` and `global_hotkeys: HashMap<String, String>` to `AppSettings` with conflict detection and "Reset to Defaults" in **Settings -> Shortcuts**.
  - Register optional system-wide Windows hotkeys via Win32 `RegisterHotKey` on a dedicated message-loop helper (e.g., Global Like Current Track, Global Show/Hide Window, Global Toggle Lyrics, Global Play/Pause/Next/Prev).
- **Expanded Command Palette (`Ctrl+K`):**
  - Add commands for switching output devices, toggling Always-on-Top / Mini Player / Lyrics / Sleep Timer presets, jumping to Genres, checking for updates, and queueing tracks directly from the palette.

### 2.2 Now Playing & Lyrics Stage Upgrades
- **Click-to-Seek Lyrics (`crates/spite-app/src/views/now_playing.rs`, `karaoke.rs`):**
  - Clicking any synced lyric line (or word timestamp) seeks playback directly to that line's `start_ms` (adjusted by per-track `offset_ms`).
- **Offline Local Romanization & Provider Translations (`crates/spite-lyrics/src/transliterate.rs`):**
  - Pure-Rust offline transliteration for non-Latin scripts:
    - Japanese (Kanji/Kana -> Romaji)
    - Korean (Hangul -> Revised Romanization, algorithmic decomposition — zero external data needed)
    - Chinese (Hanzi -> Pinyin)
    - Cyrillic (Russian/Ukrainian -> Latin)
  - Parse and preserve secondary translation tracks when NetEase returns bilingual LRC/TTML.
  - Add a 3-way toggle in the Lyrics stage header: **Original** / **+ Romanized** / **+ Translated** (persisted in `AppSettings`).
- **Side-by-Side Split Layout & Ambient Visuals (`views/now_playing.rs`):**
  - Responsive split-pane toggle in Now Playing: **Album Art + Lyrics** (default), **Lyrics + Up Next Queue**, or **Focus Lyrics** (centered stage).
  - Subtle audio-reactive / beat-paced ambient cover glow and smooth lyric scroll spring interpolation.

### 2.3 Mini Player & Windows 11 Native Shell Integration
- **Mini Player Modes (`crates/spite-app/src/views/mini_player.rs`):**
  - **Always-on-Top** pin toggle (`ViewportCommand::WindowLevel`).
  - Switchable Mini Player layouts: **Standard Card**, **Ultra-Compact Micro Bar** (thin horizontal pill with art + title + transport), and **Floating Lyrics Bar** (compact single-line synced lyric strip).
- **Windows Taskbar Thumbnail Toolbar & Jump Lists (`crates/spite-app/src/win_taskbar.rs`):**
  - Implement COM `ITaskbarList3::ThumbBarAddButtons` / `ThumbBarUpdateButtons` on the main HWND to show **Previous**, **Play/Pause**, and **Next** buttons directly in the Windows taskbar hover preview (with state synced alongside SMTC).
  - Populate a Windows **Jump List** (`ICustomDestinationList`) with quick tasks (e.g., *Liked Songs*, *Discover*, *Mini Player*) and pinned playlists.
- **Windows Audio Output Device Switcher (`crates/spite-audio`, `crates/spite-app/src/win_audio.rs`):**
  - Enumerate active Windows render endpoints via WASAPI (`IMMDeviceEnumerator`) and wire up the existing `AppSettings::audio_output_device_id` field.
  - Allow switching output devices directly from the Devices/Audio drawer: applies immediately to `spite-audio` (`LocalAudioEngine`) and exposes a clear indicator/shortcut to Windows per-app audio routing for Soloist.

### Phase 2 Verification & PR Slices
- **PR 2.1:** Multi-select track model + drag-and-drop onto playlists/queue + expanded `Ctrl+K` palette.
- **PR 2.2:** Customizable in-app shortcuts + Win32 global hotkeys (`RegisterHotKey`).
- **PR 2.3:** `spite-lyrics` offline romanization + NetEase bilingual parsing + click-to-seek + split-pane Now Playing UI.
- **PR 2.4:** Mini Player always-on-top & micro/lyrics modes + Win32 Taskbar thumbnail toolbar, Jump Lists, and WASAPI output device picker.

---

## Phase 3: `v0.5.0` — Local Audio Pro, Stats/Wrapped, Smart Playlists & Theme Studio ✅ (PRs `#10`–`#13`, `#16`)

**Goal:** Turn `spitefy` into a complete personal music hub — audiophile-grade local playback, rich local listening analytics, rule-based library automation, and an in-app visual customization studio.

### 3.1 Local Audio Pro (`spite-audio`, `spite-lyrics`, `spite-core`, `spite-app`)
- **Gapless Playback:** Pre-buffer the next local track's decoder source into `rodio::Sink` when the current local track is within the final seconds so album transitions play with zero gap.
- **10-Band Parametric/Graphic EQ & ReplayGain Normalization:**
  - Wrap `rodio::Source` in a custom `DspSource` implementing:
    - ReplayGain (`REPLAYGAIN_TRACK_GAIN` / `REPLAYGAIN_ALBUM_GAIN` read via `lofty`, with pre-amp & clipping limiter).
    - 10-band biquad peaking/shelf equalizer (`32Hz` – `16kHz`) with presets (*Flat*, *Bass Boost*, *Vocal*, *Rock*, *Electronic*, *Custom*) and live slider updates via atomic/lock-free filter coefficients.
  - Clearly label EQ/ReplayGain in UI as **Local Audio DSP** (since Soloist controls Spotify stream output).
- **Local Library Views & Sidecar Lyrics:**
  - Add **Albums**, **Artists**, **Tracks**, and **Folders** sub-tabs inside **Library -> Local Files** (indexed in SQLite for instant startup without re-reading tags).
  - Automatically load sidecar `<track>.lrc` files (and embedded `USLT`/`SYLT` tags via `lofty`) in `spite-lyrics` before querying online providers.
- **Filesystem Watcher:** Use `notify` (Windows `ReadDirectoryChangesW`) to incrementally update the local index when files are added, renamed, or deleted in configured `local_music_dirs`.

### 3.2 Listening Stats & Local "Wrapped" (`spite-store`, `spite-core`, `spite-app`)
- **Expanded Play History Retention (`spite-store`):**
  - Replace the hard 5,000-row prune cap with a lightweight rollup/archival strategy (keep full raw `play_history` up to e.g. 100k rows — ~10MB in SQLite — or configurable retention) so full-year "Wrapped" summaries are accurate locally.
  - Optional one-time import/sync of historical listens from ListenBrainz / Last.fm for users who already scrobble.
- **Stats & Wrapped View (`crates/spite-app/src/views/stats.rs`):**
  - Timeframe selector: **7 Days**, **30 Days**, **This Year**, **All Time**.
  - Top Tracks, Top Artists, Top Albums (with play counts & total minutes listened).
  - **Listening Clock Heatmap** (hour-of-day × day-of-week), listening streaks, discovery ratio (new vs. repeat artists), and Local vs. Spotify listening breakdown.
  - Exportable summary card PNG (rendered cleanly for sharing).

### 3.3 Smart Playlists & Playlist Toolkit (`spite-store`, `spite-core`, `spite-app`, `spite-cli`)
- **Rule-Based Smart Playlists:**
  - SQLite table `smart_playlists (id, name, rules_json, sort_by, limit_count, updated_at)`.
  - Rule predicates over cached library + `play_history` + local tracks: `source` (Spotify/Local/Both), `liked`, `artist`, `album`, `title`, `play_count`, `last_played_days_ago`, `duration_ms`, `added_days_ago`, combined with `ALL` / `ANY` groups.
  - Dynamically evaluated locally in milliseconds; 1-click **"Materialize to Spotify Playlist"** when desired.
- **Playlist Toolkit:**
  - **Duplicate Finder & Cleaner:** Detect exact URI duplicates and fuzzy `(normalized title, primary artist, similar duration)` duplicates in owned playlists with 1-click removal.
  - **Import / Export:** Export any playlist (Spotify, Local, or Smart) to `.csv`, `.m3u8`, or `.xspf`; import `.m3u8` / `.csv` into a local or Spotify playlist (with cached URI resolution).

### 3.4 In-App Theme & Kawarp Shader Studio (`crates/spite-app/src/views/theme_studio.rs`)
- **Live Theme Editor:**
  - Fork any of the 31 built-in presets or start from scratch.
  - Live controls for palette colors (surface, elevated, text, accent, cover-tint blend), typography scale, corner radii, player bar style, Windows backdrop (`None` / `Mica` / `Mica Alt` / `Acrylic`), and Kawarp shader parameters (warp speed, brightness, color stops, noise/swirl weights) with real-time preview.
- **Persistence & Sharing:**
  - Save directly to `%LOCALAPPDATA%\spitefy\data\themes\<slug>.json` (already supported by `theme.rs`).
  - 1-click **Export JSON** / **Import JSON** to share themes cleanly.

### Phase 3 Verification & PR Slices
- **PR 3.1:** `spite-audio` SQLite local index + `notify` folder watcher + Albums/Artists/Folders local views + sidecar `.lrc` / embedded tag lyrics.
- **PR 3.2:** `spite-audio` gapless `rodio` queue + ReplayGain + 10-band biquad EQ DSP + DSP unit tests & UI drawer.
- **PR 3.3:** `spite-store` play history retention + Listening Stats / Local Wrapped view + `spite-cli stats`.
- **PR 3.4:** Smart Playlists rule engine + Duplicate Finder + CSV/M3U8/XSPF import/export.
- **PR 3.5:** In-app Theme & Kawarp Shader Studio with live preview and JSON import/export.

---

## Post-Phase 3 `v0.5.0` Additions ✅ (PRs `#18`–`#31`)

- **Track Table Virtualization & Bugfixes (PR `#18`):** Cached/virtualized `TrackTable` (`29.5ms` → `0.13ms/frame`), UI-thread Win32 hotkey hook fix, mandatory `SHA256SUMS.txt` updater verification, local backward seeking, and single-copy duplicate removal.
- **Discovery v2 — Taste Engine & DJ Sequencing (PRs `#19`–`#22`):** Pure-Rust, official-API-only upgrade introducing SQLite schema `v8` (since upgraded to `v10`; `audio_features_cache`, `track_feedback`), ReccoBeats acoustic features, recency/dormancy/skip-penalty taste scoring, multi-seed + negative-seed Autoplay, Camelot/DJ harmonic flow sequencing, Radio Studio acoustic vibe dials, and Spotify Extended Streaming History JSON import.
- **Workspace Refactor Pass (PRs `#23`–`#27`):** Centralized `spite-store::time`, decomposed `spite-store/src/db/`, `bridge/{library,settings}.rs`, `views/{settings,drawer,widgets}/`, and `spite-cli/src/commands/`.
- **Gapless/Crossfade Local Audio & Spotify Desktop Settings Parity (PRs `#28`–`#31`):** True gapless local playback with `0–12s` dual-sink crossfade, Mono Audio downmix, ReplayGain normalization levels (`Quiet`/`Normal`/`Loud`), explicit-content filter in Autoplay & Radio, Windows Startup `Run` registry key (`--minimized`), live UI Zoom (`85%`–`125%`), Compact Track Rows, track-change tray notifications, Storage Usage breakdown + Cover/Soloist cache clearers, and HTTP/HTTPS/SOCKS5 proxy settings.

---

## Cross-Cutting Quality Bar (Every PR)
- `cargo clippy --workspace --all-targets -- -D warnings` passes cleanly.
- `cargo test --workspace -- --test-threads=1` passes cleanly (including on dev machines with live credentials).
- `cargo build --workspace` succeeds cleanly.
- Every new `UiRequest` variant is exhaustively routed via `classify_request` in `crates/spite-app/src/bridge/mod.rs`.
- Visual changes verified via the offline QA harness (`SPITE_RENDERER=wgpu`, `SPITE_QA_SEED_DEMO=1`, `SPITE_QA_CMD_FILE`).
- No secrets/tokens ever persisted to `settings_v2.json`, SQLite, or logs; all credentials stay in Windows Credential Manager (`keyring`).
