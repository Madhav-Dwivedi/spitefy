//! UI-agnostic application core for `spite-fy`: domain models, unified
//! playback coordination (Soloist WS + Spotify Connect + Local Files seam),
//! and reactive `AppEngine`.

pub mod engine;
pub mod model;
pub mod playback;

pub use engine::{AppCommand, AppEngine, AppError, AppEvent, LibraryOverview};
pub use model::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, DiscoverFeed, HomeDashboard,
    PlaybackSnapshot, PlaybackStatus, PlaybackTarget, PlaylistSummary, QueueSnapshot,
    SearchBundle, TrackRef, TrackSource,
};
pub use playback::{LocalPlaybackBackend, PlaybackController, RouteTarget, choose_route};
