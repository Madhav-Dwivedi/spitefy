//! Hybrid standalone music discovery for `spite-fy`:
//! Followed-Artist Release Radar (Spotify Web API + SQLite) combined with
//! public ListenBrainz Fresh Releases, Artist Top Recordings, Artist Radio,
//! and Similar Artists resolved to playable Spotify URIs.

pub mod engine;
pub mod listenbrainz;

pub use engine::{
    ArtistRadioResult, DiscoveryEngine, DiscoveryError, GenreShelf, ResolvedAlbum,
    merge_and_sort_releases,
};
pub use listenbrainz::{
    CreatedForPlaylist, FreshRelease, LbRadioTrack, ListenBrainzClient, SimilarArtist,
    TopRecording, parse_fresh_releases_json, parse_lb_radio_json, parse_top_recordings_json,
};
