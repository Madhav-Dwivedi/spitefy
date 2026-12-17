# Third-Party Notices

`spite-fy` is licensed under the MIT License (see [LICENSE](./LICENSE)). It incorporates or interacts with the following third-party components:

## Adapted MIT Source Code

- **[Spotifine](https://github.com/EduardR02/spotifine)** — Copyright (c) 2026 Eduard Rantsevich (MIT License).
  Read-only Spotify browse/collection/follow/history modules, Personal Developer Web API OAuth PKCE client, and Spotify Soloist daemon supervision/control modules in `crates/spite-engine` were adapted from Spotifine.

## Runtime External Binaries (Not Bundled)

- **Spotify Soloist** — Proprietary playback daemon owned by Spotify AB.
  `spite-fy` never bundles or redistributes Spotify Soloist binaries. Users supply their own Soloist API key from Spotify Developer Dashboard, and `spite-fy` downloads the official binary directly from Spotify's CDN into the user's local application data folder on demand.

## Core Rust Dependencies

- **[librespot](https://github.com/librespot-org/librespot)** (`librespot-core`, `librespot-metadata`, `librespot-protocol` `0.8.0`, MIT License) — Read-only Spotify session authentication and metadata/browse transport.
- **[egui / eframe](https://github.com/emilk/egui)** (`0.38.0`, MIT / Apache-2.0) — Immediate-mode native GUI and windowing.
- **[wgpu](https://github.com/gfx-rs/wgpu)** (`30.0`, MIT / Apache-2.0) — DirectX 12 / Vulkan rendering backend and WGSL shader pipeline.
- **[Symphonia](https://github.com/pdeljanov/Symphonia)** (`0.5`, MPL-2.0), **[cpal](https://github.com/RustAudio/cpal)** (`0.15`, Apache-2.0), **[lofty](https://github.com/Serial-ATA/lofty-rs)** (`0.22`, MIT / Apache-2.0) — Local audio decoding, WASAPI audio output/loopback, and metadata/artwork tag parsing.
- **[souvlaki](https://github.com/Sinono3/souvlaki)** (`0.9.3`, MIT) & **[windows-rs](https://github.com/microsoft/windows-rs)** (`0.62`, MIT / Apache-2.0) — Windows SMTC, DWM backdrop effects, Job Objects, System Tray, Taskbar thumbnail controls, and Credential Manager integration.
- **[tokio](https://github.com/tokio-rs/tokio)**, **[reqwest](https://github.com/seanmonstar/reqwest)**, **[keyring](https://github.com/hwchen/keyring-rs)** — Async runtime, HTTP client, and OS credential storage (MIT / Apache-2.0).

## Optional Online Services

- Synced lyrics lookup queries third-party providers ([LRCLIB](https://lrclib.net/) and Unison) only when playing tracks without local `.lrc` sidecars or embedded lyrics tags.
- Optional Discord Rich Presence, ListenBrainz, and Last.fm integrations connect only when explicitly enabled and configured in Settings.
