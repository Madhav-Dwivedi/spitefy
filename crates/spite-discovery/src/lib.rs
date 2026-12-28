//! Hybrid standalone music discovery for `spitefy`:
//! Followed-Artist Release Radar (Spotify Web API + SQLite) combined with
//! public ListenBrainz Fresh Releases, Artist Top Recordings, Artist/Song Radio,
//! optional Last.fm similarity, and cached Spotify URI resolution.

pub mod engine;
pub mod genres;
pub mod lastfm;
pub mod listenbrainz;

pub use genres::{GENRE_BROWSE_CARDS, GenreCardDef, find_genre_card};

pub use engine::{
    ArtistRadioResult, DiscoveryEngine, DiscoveryError, DiscoveryPopularity, GenreShelf,
    MadeForYouKind, MadeForYouMix, RadioMixResult, RadioOptions, RadioSeed, RadioSource,
    ResolvedAlbum, ResolvedLbPlaylist, TasteProfile, merge_and_sort_releases,
};
pub use lastfm::{
    LastFmClient, LastFmError, LastFmTopTrack, SimilarArtistHit, SimilarTrackHit,
    parse_artist_top_tracks_json, parse_similar_artists_json, parse_similar_tracks_json,
    parse_tag_top_tracks_json,
};
pub use listenbrainz::{
    CreatedForPlaylist, CreatedForTrack, FreshRelease, LbRadioTrack, ListenBrainzClient,
    SimilarArtist, TopRecording, extract_playlist_mbid, parse_fresh_releases_json,
    parse_jspf_playlist_tracks, parse_lb_radio_json, parse_top_recordings_json,
};
