# AGENTS.md — `spitefy` v2 Development Guidelines

## Confirmed Spotify Web API Tier & Source of Truth
- **App Tier:** **Personal** (confirmed in the Spotify Developer Dashboard).
- **OpenAPI 3.0 Spec (single source of truth for paths, parameters, scopes, and schemas):**
  `https://developer.spotify.com/reference/web-api/open-api-schema-personal.yaml`
- **Build with Agents Reference:**
  `https://developer.spotify.com/personal/documentation/web-api/tutorials/building-with-ai`
- **Strictly use only endpoints documented in the Personal OpenAPI spec.** Do not guess deprecated or Business-tier endpoints. (For example: playlist contents live at `items` / `item` rather than deprecated `tracks` / `track`; library/follow/playlist-follow mutations use `/me/library` and `/me/library/contains`; playlist creation uses `POST /me/playlists`; `GET /artists/{id}/albums` `limit` max is `10`; `GET /search` `limit` max is `10`.)

## Mandatory Spotify Personal-Tier Guidelines
When building or modifying Spotify Web API integration in `spitefy`:
- **Tier & Allowlist:** Personal apps are for personal, non-commercial use. Only the app owner and up to 5 users added on the app's Dashboard User Management page can use the app; anyone else receives `403`, even after signing in successfully.
- **Premium Requirements:** The app owner must have Spotify Premium or every API request returns `403`. Users who sign in do not need Premium, except to control playback (`/me/player/*` and Spotify Soloist).
- **Authorization Flow:** Always use **Authorization Code with PKCE** for desktop/client apps. Never embed or expose a Client Secret in client-side code. Use Client Credentials only if unauthenticated public-only data is ever needed.
- **Redirect URIs:** Must use HTTPS or an explicit loopback IP URI (`http://127.0.0.1:5589/callback` in `spite-api`). Never use `localhost` or wildcards. Users register `http://127.0.0.1:5589/callback` under **Redirect URIs** in https://developer.spotify.com/dashboard.
- **Least-Privilege Scopes:** Request only the scopes documented in the Personal OpenAPI spec that `spitefy` actually calls.
- **Secrets & `.env`:** `.env` (for `SPOTIFY_CLIENT_ID`) is gitignored and local-only. Never commit `.env` or echo secrets/tokens into logs, tests, or source files.
- **Token Management:** Persist grants securely in the OS credential store (Windows Credential Manager / macOS Keychain), refresh transparently before expiry and on `401`, and clear/prompt re-authorization when refresh fails (`invalid_grant`).
- **429 Quotas & Rate Limits:** Inspect `error.reason` in the response JSON:
  - If `reason == "QUOTA_EXCEEDED"`, **stop calling affected endpoints and do not retry automatically**.
  - If `reason` is absent (transient rate limit), respect `Retry-After` and retry only a small bounded number of times.
  - Cache responses in `spite-store` (`spite_v2.db`) to minimize quota usage, and remember batch endpoints (`/tracks`, `/albums`, `/artists`) count **1 quota unit per requested item**.
- **403 Diagnostics:** Surface actionable reasons to the user (user not on Dashboard User Management allowlist, app owner lacks Spotify Premium, missing OAuth scope, or Spotify Premium required for playback control).
- **Developer Terms & Attribution:**
  - Cache Spotify content in `spite-store` only as strictly necessary for local responsiveness/offline resilience, and **never** use Spotify data or metadata to train or feed any ML or AI model (`https://developer.spotify.com/terms`).
  - Attribute Spotify content with the official Spotify logo per the Design Guidelines (`https://developer.spotify.com/documentation/design`) across UI surfaces.

## Workspace Notes
- **Shell:** Windows PowerShell 5.1 (`;` command separator + `$LASTEXITCODE` checks; avoid `&&`/`||`).
- **Workspace Crates:**
  - `crates/spite-soloist` — Spotify Soloist companion download, keyring key, Windows Job Object supervisor, typed WS client.
  - `crates/spite-api` — PKCE OAuth + Personal-tier OpenAPI REST client + models.
  - `crates/spite-store` — WAL SQLite (`spite_v2.db`, playlist folders, cache/history) + atomic JSON settings (`settings_v2.json`) + `logs_dir`.
  - `crates/spite-discovery` — Release Radar, Fresh Releases, Song/Artist Radio Studio, Made For You mixes, and cached URI resolution.
  - `crates/spite-lyrics` — LRC/enhanced-LRC/TTML parsers, LRCLib + NetEase fetchers, and cached per-track timing offsets.
  - `crates/spite-audio` — Recursive local audio scanner (`lofty`) and playback sink (`rodio`/`symphonia`) for local files.
  - `crates/spite-core` — UI-agnostic `AppEngine`, `PlaybackController`, `JamCoordinator`, Autoplay, ListenBrainz/Last.fm scrobbler, and Discord IPC.
  - `crates/spite-cli` — Headless verification and smoke-test CLI.
  - `crates/spite-app` — Native `egui`/`eframe` desktop GUI (OpenGL + `wgpu` Kawarp shaders, 31 presets, Windows SMTC, system tray, single-instance IPC, crash logger).
- **Architecture Guide:** See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for crate boundaries, SQLite schema, and QA harness details.
