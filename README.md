# spite-fy (v2)

A native Rust desktop Spotify client for **Windows 11**, architected from the ground up around **official Spotify APIs only** (**Spotify Soloist** + **Official Spotify Web API**) and open **ListenBrainz** discovery — zero `librespot`, zero Electron, zero Chromium, zero WebView2.

> **Archive:** The earlier `v1` implementation is preserved on tag [`v1-archive`](../../tree/v1-archive).
>
> **Disclaimer:** `spite-fy` is an independent open-source project and is not affiliated with or endorsed by Spotify AB. Audio streaming requires a **Spotify Premium** account and a **Spotify Soloist API key**.

## Workspace Architecture (Phase 1 Core)

```text
crates/
  spite-soloist/   # Official Soloist CDN downloader/updater, Job Object & PID lock safety, WS client
  spite-api/       # Official Spotify Web API PKCE OAuth (127.0.0.1:5589) & post-Feb 2026 REST client
  spite-store/     # Bundled SQLite cache/history/snapshots/discovery URI map + atomic JSON settings
  spite-discovery/ # Followed-Artist Release Radar + ListenBrainz open discovery resolved to Spotify URIs
  spite-core/      # UI-agnostic domain models, unified PlaybackController, AppEngine
  spite-cli/       # Phase 1 interactive CLI & smoke-test harness
```

## Prerequisites & Build

- **Windows 10/11 (x64)** with MSVC Build Tools (`Desktop development with C++`) and Windows 10/11 SDK
- **Rust toolchain** (`1.85`+)

```powershell
# Type-check & lint
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings

# Run workspace unit tests (serially for shared loopback OAuth port tests)
cargo test --workspace -- --test-threads=1
```

## Setup & CLI Smoke Commands (Phase 1)

1. **Spotify Developer App (Official Web API):**
   - In the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard), create an app and add `http://127.0.0.1:5589/callback` as a Redirect URI.
   - Sign in via PKCE (pass the Client ID on the command line or set `SPOTIFY_CLIENT_ID="..."` in `.env`):
     ```powershell
     cargo run -p spite-cli -- auth
     ```
2. **Spotify Soloist (Local Audio Streaming):**
   - Save your Soloist API key into the OS credential vault:
     ```powershell
     cargo run -p spite-cli -- soloist save-key <YOUR_SOLOIST_API_KEY>
     ```
   - Inspect status or trace live WebSocket events (downloads `soloist.exe` automatically if missing):
     ```powershell
     cargo run -p spite-cli -- status
     cargo run -p spite-cli -- soloist trace
     ```
3. **Search, Library, Connect & Discovery:**
   ```powershell
   cargo run -p spite-cli -- search "daft punk"
   cargo run -p spite-cli -- library
   cargo run -p spite-cli -- devices
   cargo run -p spite-cli -- discover fresh
   cargo run -p spite-cli -- discover radar
   cargo run -p spite-cli -- discover radio "Radiohead"
   ```

## License

Licensed under the [MIT License](./LICENSE).
