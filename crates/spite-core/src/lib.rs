//! UI-agnostic application core for `spitefy`: domain models, unified
//! playback coordination (Soloist WS + Spotify Connect + Local Files seam),
//! and reactive `AppEngine`.

pub mod autoplay;
pub mod discord;
pub mod engine;
pub mod history_import;
pub mod jam;
pub mod model;
pub mod playback;
pub mod scrobble;
pub mod smart_playlist;
pub mod stats;
pub mod updater;

pub use autoplay::{
    AutoplayCoordinator, AutoplayDecision, AutoplayTriggerContext, should_trigger_autoplay,
};
pub use discord::DiscordRpcStatus;
pub use engine::{
    AppCommand, AppEngine, AppError, AppEvent, LibraryOverview, PagedList, StorageUsageSummary,
};
pub use history_import::{HistoryImportSummary, import_spotify_history};
pub use jam::{ConnectSessionMeta, JamCoordinator, validate_jam_invite_url};
pub use model::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, AutoplayState, AutoplayStatus,
    DiscoverFeed, HistoryEntry, HomeDashboard, HomeDiscoveryMix, JamRole, JamSessionState,
    PersonalMix, PlaybackSnapshot, PlaybackStatus, PlaybackTarget, PlaylistSummary, QueueSnapshot,
    SearchBundle, TrackRef, TrackSource,
};
pub use playback::{
    CoreLocalAudioBackend, LocalPlaybackBackend, PlaybackController, RouteTarget, choose_route,
    is_local_uri,
};
pub use scrobble::ScrobbleStatus;
pub use smart_playlist::{
    DuplicateHit, MatchMode, SmartPlaylistSpec, SmartRule, evaluate_smart_playlist,
    export_playlist_csv, export_playlist_m3u8, export_playlist_xspf, find_playlist_duplicates,
};
pub use spite_discovery::MadeForYouKind;
pub use spite_lyrics::providers::TrackQuery;
pub use spite_lyrics::{LyricLine, LyricWord, Lyrics, LyricsProvider, SyncKind};
pub use stats::{ListeningStats, StatsRange, compute_listening_stats};
pub use updater::{ReleaseInfo, UpdateCheckOutcome, UpdateState};
