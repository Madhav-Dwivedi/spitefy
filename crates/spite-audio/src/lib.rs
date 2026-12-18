//! Local audio file scanner, tag extractor, and `rodio`-backed playback engine.

pub mod metadata;
pub mod player;
pub mod scanner;

pub use metadata::{
    LocalTrackMeta, SUPPORTED_EXTENSIONS, local_uri_from_path, path_from_local_uri, read_metadata,
};
pub use player::{LocalAudioEngine, LocalAudioError, LocalAudioState, LocalPlaybackStatus};
pub use scanner::scan_directories;
