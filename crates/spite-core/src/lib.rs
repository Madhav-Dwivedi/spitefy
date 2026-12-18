//! UI-agnostic application core for `spitefy`: domain models, unified
//! playback coordination (Soloist WS + Spotify Connect + Local Files seam),
//! and reactive `AppEngine`.

pub mod autoplay;
pub mod engine;
pub mod jam;
pub mod model;
pub mod playback;

pub use autoplay::{AutoplayCoordinator, AutoplayDecision, AutoplayTriggerContext, should_trigger_autoplay};
pub use engine::{AppCommand, AppEngine, AppError, AppEvent, LibraryOverview, PagedList};
pub use jam::{ConnectSessionMeta, JamCoordinator, validate_jam_invite_url};
pub use model::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, AutoplayState, AutoplayStatus,
    DiscoverFeed, HistoryEntry, HomeDashboard, HomeDiscoveryMix, JamRole, JamSessionState,
    PersonalMix, PlaybackSnapshot, PlaybackStatus, PlaybackTarget, PlaylistSummary, QueueSnapshot,
    SearchBundle, TrackRef, TrackSource,
};
pub use playback::{LocalPlaybackBackend, PlaybackController, RouteTarget, choose_route};
pub use spite_discovery::MadeForYouKind;
