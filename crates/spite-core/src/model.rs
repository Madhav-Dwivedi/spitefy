use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use spite_api::{
    Album as ApiAlbum, AuthStatus, ConnectDevice, SimpleAlbum, SimplePlaylist,
    SimpleTrack as ApiSimpleTrack, Track as ApiTrack,
};
use spite_audio::LocalTrackMeta;
use spite_discovery::{
    CreatedForPlaylist, GenreShelf, MadeForYouKind, MadeForYouMix, RadioSource, ResolvedAlbum,
};
use spite_soloist::{RepeatMode, SoloistEntity, SoloistPosition, SoloistStatus, spotify_uri_id};
use spite_store::{AppSettings, StoreStats};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackSource {
    #[default]
    Spotify,
    Local(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRef {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub artist_ids: Vec<String>,
    pub album_id: String,
    pub album_name: String,
    pub cover_url: String,
    pub duration_ms: u32,
    pub explicit: bool,
    #[serde(default)]
    pub is_unavailable: bool,
    pub source: TrackSource,
}

impl TrackRef {
    pub fn artist_line(&self) -> String {
        if self.artists.is_empty() {
            "Unknown Artist".to_owned()
        } else {
            self.artists.join(", ")
        }
    }

    pub fn from_soloist_entity(entity: &SoloistEntity) -> Option<Self> {
        if entity.uri.is_empty() {
            return None;
        }
        Some(Self {
            id: spotify_uri_id(&entity.uri).unwrap_or_default().to_owned(),
            uri: entity.uri.clone(),
            name: entity.name.clone(),
            artists: entity.creator_names.clone(),
            artist_ids: entity.creator_ids.clone(),
            album_id: spotify_uri_id(&entity.parent_uri)
                .unwrap_or_default()
                .to_owned(),
            album_name: entity.parent_name.clone(),
            cover_url: entity.cover_url.clone(),
            duration_ms: entity.duration_ms,
            explicit: entity.explicit,
            is_unavailable: false,
            source: TrackSource::Spotify,
        })
    }

    pub fn from_api_track(track: &ApiTrack) -> Self {
        let cover_url = track
            .album
            .images
            .first()
            .map(|img| img.url.clone())
            .unwrap_or_default();
        Self {
            id: track.id.clone(),
            uri: track.uri.clone(),
            name: track.name.clone(),
            artists: track.artists.iter().map(|a| a.name.clone()).collect(),
            artist_ids: track.artists.iter().map(|a| a.id.clone()).collect(),
            album_id: track.album.id.clone(),
            album_name: track.album.name.clone(),
            cover_url,
            duration_ms: track.duration_ms,
            explicit: track.explicit,
            is_unavailable: track.is_playable == Some(false),
            source: if track.is_local {
                TrackSource::Local(PathBuf::new())
            } else {
                TrackSource::Spotify
            },
        }
    }

    pub fn from_simple_track(track: &ApiSimpleTrack, album: &ApiAlbum) -> Self {
        let cover_url = album
            .images
            .first()
            .map(|img| img.url.clone())
            .unwrap_or_default();
        Self {
            id: track.id.clone(),
            uri: track.uri.clone(),
            name: track.name.clone(),
            artists: track.artists.iter().map(|a| a.name.clone()).collect(),
            artist_ids: track.artists.iter().map(|a| a.id.clone()).collect(),
            album_id: album.id.clone(),
            album_name: album.name.clone(),
            cover_url,
            duration_ms: track.duration_ms,
            explicit: track.explicit,
            is_unavailable: track.is_playable == Some(false),
            source: if track.is_local {
                TrackSource::Local(PathBuf::new())
            } else {
                TrackSource::Spotify
            },
        }
    }

    pub fn from_local_meta(meta: &LocalTrackMeta) -> Self {
        Self {
            id: meta.uri.clone(),
            uri: meta.uri.clone(),
            name: meta.title.clone(),
            artists: vec![meta.artist.clone()],
            artist_ids: Vec::new(),
            album_id: String::new(),
            album_name: meta.album.clone(),
            cover_url: meta
                .cover_path
                .as_ref()
                .map(|p| format!("local_art:{}", p.to_string_lossy()))
                .unwrap_or_default(),
            duration_ms: meta.duration_ms,
            explicit: false,
            is_unavailable: false,
            source: TrackSource::Local(meta.path.clone()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumSummary {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub release_date: String,
    pub cover_url: String,
    pub total_tracks: u32,
}

impl From<&SimpleAlbum> for AlbumSummary {
    fn from(album: &SimpleAlbum) -> Self {
        Self {
            id: album.id.clone(),
            uri: album.uri.clone(),
            name: album.name.clone(),
            artists: album.artists.iter().map(|a| a.name.clone()).collect(),
            release_date: album.release_date.clone(),
            cover_url: album
                .images
                .first()
                .map(|i| i.url.clone())
                .unwrap_or_default(),
            total_tracks: album.total_tracks,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistSummary {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub image_url: String,
    pub genres: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistDetail {
    pub artist: ArtistSummary,
    pub following: bool,
    pub top_tracks: Vec<TrackRef>,
    pub albums: Vec<AlbumSummary>,
    #[serde(default)]
    pub similar_artists: Vec<ArtistSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub description: String,
    pub owner_name: String,
    pub snapshot_id: String,
    pub track_count: u32,
    pub cover_url: String,
    pub public: bool,
}

impl From<&SimplePlaylist> for PlaylistSummary {
    fn from(p: &SimplePlaylist) -> Self {
        Self {
            id: p.id.clone(),
            uri: p.uri.clone(),
            name: p.name.clone(),
            description: p.description.clone().unwrap_or_default(),
            owner_name: p
                .owner
                .display_name
                .clone()
                .unwrap_or_else(|| p.owner.id.clone()),
            snapshot_id: p.snapshot_id.clone(),
            track_count: p.items.total,
            cover_url: p
                .images
                .as_ref()
                .and_then(|imgs| imgs.first())
                .map(|i| i.url.clone())
                .unwrap_or_default(),
            public: p.public.unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackTarget {
    #[default]
    None,
    Soloist,
    RemoteConnect {
        device_id: String,
        device_name: String,
    },
    Local,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

impl PlaybackStatus {
    pub fn from_soloist(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "playing" => Self::Playing,
            "paused" => Self::Paused,
            "buffering" | "loading" => Self::Buffering,
            _ => Self::Idle,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSnapshot {
    /// Increments across starts, including two consecutive copies of one track.
    #[serde(default)]
    pub generation: u64,
    pub target: PlaybackTarget,
    pub status: PlaybackStatus,
    pub current_track: Option<TrackRef>,
    pub context_uri: Option<String>,
    pub context_name: Option<String>,
    pub position: SoloistPosition,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub upcoming: Vec<TrackRef>,
    #[serde(default)]
    pub autoplay_uris: Vec<String>,
    #[serde(default)]
    pub local_queued_uris: Vec<String>,
    #[serde(default)]
    pub context_lookahead_count: usize,
    #[serde(default)]
    pub virtual_up_next_count: usize,
    #[serde(default)]
    pub virtual_queue_active: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoplayStatus {
    #[default]
    Disabled,
    Idle,
    Buffering,
    Suppressed,
    JamPaused,
    QuotaLimited,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JamRole {
    #[default]
    Inactive,
    HostOutput,
    Participant,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamSessionState {
    pub companion_enabled: bool,
    pub safe_queue_mode: bool,
    pub role: JamRole,
    pub output_device_name: String,
    pub output_device_kind: String,
    pub output_is_soloist: bool,
    pub is_private_session: bool,
    pub is_restricted_device: bool,
    pub smart_shuffle: bool,
    pub disallows: spite_api::ConnectDisallows,
    #[serde(default)]
    pub external_queued_uris: Vec<String>,
    pub local_queued_count: u32,
    pub status_note: Option<String>,
}

impl JamSessionState {
    pub fn is_active(&self) -> bool {
        self.companion_enabled || self.role != JamRole::Inactive
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoplayState {
    pub enabled: bool,
    pub status: AutoplayStatus,
    pub queued_count: usize,
    pub last_seed: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeDiscoveryMix {
    pub seed_artist: String,
    pub source: RadioSource,
    pub tracks: Vec<TrackRef>,
    pub cached_only: bool,
    pub quota_limited: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalMix {
    pub id: String,
    pub kind: MadeForYouKind,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub accent_hint: String,
    #[serde(default)]
    pub cover_urls: Vec<String>,
    #[serde(default)]
    pub tracks: Vec<TrackRef>,
    pub updated_at: i64,
}

impl From<&MadeForYouMix> for PersonalMix {
    fn from(mix: &MadeForYouMix) -> Self {
        Self {
            id: mix.id.clone(),
            kind: mix.kind,
            title: mix.title.clone(),
            subtitle: mix.subtitle.clone(),
            description: mix.description.clone(),
            accent_hint: mix.accent_hint.clone(),
            cover_urls: mix.cover_urls.clone(),
            tracks: mix.tracks.iter().map(TrackRef::from_api_track).collect(),
            updated_at: mix.updated_at,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBundle {
    pub query: String,
    pub tracks: Vec<TrackRef>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<PlaylistSummary>,
    #[serde(default)]
    pub tracks_total: u32,
    #[serde(default)]
    pub albums_total: u32,
    #[serde(default)]
    pub artists_total: u32,
    #[serde(default)]
    pub playlists_total: u32,
    #[serde(default)]
    pub tracks_next_offset: Option<u32>,
    #[serde(default)]
    pub albums_next_offset: Option<u32>,
    #[serde(default)]
    pub artists_next_offset: Option<u32>,
    #[serde(default)]
    pub playlists_next_offset: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub track: TrackRef,
    pub context_uri: Option<String>,
    pub played_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeDashboard {
    pub recently_played: Vec<TrackRef>,
    pub top_tracks: Vec<TrackRef>,
    pub top_artists: Vec<ArtistSummary>,
    pub quick_playlists: Vec<PlaylistSummary>,
    pub saved_albums: Vec<AlbumSummary>,
    #[serde(default)]
    pub home_mix: Option<HomeDiscoveryMix>,
    #[serde(default)]
    pub made_for_you: Vec<PersonalMix>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverFeed {
    pub release_radar: Vec<AlbumSummary>,
    pub fresh_releases: Vec<ResolvedAlbum>,
    pub genre_shelves: Vec<GenreShelf>,
    #[serde(default)]
    pub created_for_playlists: Vec<CreatedForPlaylist>,
    #[serde(default)]
    pub made_for_you: Vec<PersonalMix>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscordRpcStatus {
    #[default]
    Disabled,
    Connecting,
    Connected,
    NotRunning,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrobbleStatus {
    pub listenbrainz_enabled: bool,
    pub listenbrainz_configured: bool,
    pub lastfm_enabled: bool,
    pub lastfm_connected: bool,
    #[serde(default)]
    pub lastfm_username: Option<String>,
    #[serde(default)]
    pub lastfm_has_api_secret: bool,
    #[serde(default)]
    pub lastfm_auth_pending: bool,
    #[serde(default)]
    pub lastfm_auth_url: Option<String>,
    #[serde(default)]
    pub pending_retries: usize,
    #[serde(default)]
    pub total_scrobbled: u64,
    #[serde(default)]
    pub last_scrobbled_track: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppState {
    pub auth: AuthStatus,
    pub soloist: SoloistStatus,
    pub playback: PlaybackSnapshot,
    pub queue: QueueSnapshot,
    pub devices: Vec<ConnectDevice>,
    pub settings: AppSettings,
    pub store_stats: StoreStats,
    #[serde(default)]
    pub autoplay: AutoplayState,
    #[serde(default)]
    pub jam: JamSessionState,
    #[serde(default)]
    pub scrobble: ScrobbleStatus,
    #[serde(default)]
    pub discord: DiscordRpcStatus,
}
