//! Persistent local storage for `spitefy`: bundled WAL SQLite cache,
//! playlist snapshots, play history, discovery URI resolution cache, and
//! atomic JSON settings.

pub mod db;
pub mod paths;
pub mod settings;
pub mod time;

pub use db::{
    ArtistReleaseRow, AudioFeaturesRow, BlocklistEntry, CachedEntry, DiscoveryMapping,
    HistoryRecord, LocalTrackRow, PlaylistFolder, PlaylistSnapshotRow, SmartPlaylistRow, Store,
    StoreError, StoreStats, TrackFeedbackRow,
};
pub use paths::AppPaths;
pub use settings::{AppSettings, LocalEqSettings, validate_proxy_config};
pub use time::{days_from_civil, now_epoch_secs, now_epoch_secs_u64};
