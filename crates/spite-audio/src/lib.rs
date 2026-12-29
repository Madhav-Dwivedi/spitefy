//! Local audio file scanner, tag extractor, real-time DSP, and `rodio`-backed playback engine.

pub mod dsp;
pub mod metadata;
pub mod player;
pub mod scanner;
pub mod watcher;

pub use dsp::{EQ_BAND_FREQS_HZ, EqConfig, NormalizationLevel, SharedDspParams};
pub use metadata::{
    LocalTrackMeta, SUPPORTED_EXTENSIONS, local_uri_from_path, path_from_local_uri, read_metadata,
    read_replaygain_db,
};
pub use player::{
    LocalAudioEngine, LocalAudioError, LocalAudioState, LocalPlaybackStatus, list_output_devices,
};
pub use scanner::scan_directories;
pub use watcher::LocalFolderWatcher;
