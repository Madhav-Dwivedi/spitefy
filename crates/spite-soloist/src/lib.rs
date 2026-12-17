//! Managed Spotify Soloist daemon lifecycle, OS keyring API key storage,
//! Windows Job Object supervision, and local WebSocket JSON protocol client.
//!
//! `spite-fy` never bundles or redistributes Spotify Soloist binaries. When
//! enabled, Soloist is downloaded directly from Spotify's official CDN into
//! the app's data directory and configured via `setup-api-key` over stdin.

pub mod install;
pub mod process;
pub mod protocol;
pub mod supervisor;

pub use install::{PlatformBuild, extract_binary_from_archive, platform_build, probe_version_sync};
pub use protocol::{
    DEFAULT_DEVICE_NAME, RepeatMode, SoloistCommand, SoloistEntity, SoloistEvent, SoloistPosition,
    SoloistSnapshot, encode_commands, parse_event, spotify_uri_id,
};
pub use supervisor::{
    EXPIRED_EXIT_CODE, SessionEvent, SoloistConfig, SoloistError,
    SoloistManager, SoloistPaths, SoloistState, SoloistStatus, SoloistUpdateOutcome,
    clamp_cache_size_mb, validate_api_key,
};
