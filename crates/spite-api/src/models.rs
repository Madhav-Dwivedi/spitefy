use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub url: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplicitContent {
    #[serde(default)]
    pub filter_enabled: bool,
    #[serde(default)]
    pub filter_locked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub product: Option<String>,
    #[serde(default)]
    pub images: Vec<Image>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paging<T> {
    #[serde(default)]
    pub items: Vec<T>,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub previous: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursors {
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub before: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorPaging<T> {
    #[serde(default)]
    pub items: Vec<T>,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub cursors: Option<Cursors>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleArtist {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Followers {
    #[serde(default)]
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub images: Vec<Image>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub followers: Option<Followers>,
    #[serde(default)]
    pub popularity: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleAlbum {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub album_type: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub release_date: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub release_date_precision: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub total_tracks: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub images: Vec<Image>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub artists: Vec<SimpleArtist>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub album_type: String,
    #[serde(default)]
    pub release_date: String,
    #[serde(default)]
    pub total_tracks: u32,
    #[serde(default)]
    pub images: Vec<Image>,
    #[serde(default)]
    pub artists: Vec<SimpleArtist>,
    #[serde(default)]
    pub tracks: Option<Paging<SimpleTrack>>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleTrack {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub duration_ms: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub track_number: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub disc_number: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub explicit: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub is_local: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub artists: Vec<SimpleArtist>,
    #[serde(default)]
    pub is_playable: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub item_type: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub duration_ms: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub track_number: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub disc_number: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub explicit: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub is_local: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub artists: Vec<SimpleArtist>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub album: SimpleAlbum,
    #[serde(default)]
    pub popularity: Option<u32>,
    #[serde(default)]
    pub is_playable: Option<bool>,
}

impl Track {
    pub fn is_track(&self) -> bool {
        self.item_type.is_empty() || self.item_type == "track"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistOwner {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistItemsRef {
    #[serde(default)]
    pub href: String,
    #[serde(default)]
    pub total: u32,
}

pub type PlaylistTracksRef = PlaylistItemsRef;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SimplePlaylistWire")]
pub struct SimplePlaylist {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub collaborative: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub snapshot_id: String,
    #[serde(default)]
    pub images: Option<Vec<Image>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub owner: PlaylistOwner,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub items: PlaylistItemsRef,
}

/// Spotify documents `items` and the deprecated `tracks`; a response may contain both.
#[derive(Deserialize)]
struct SimplePlaylistWire {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    public: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    collaborative: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    snapshot_id: String,
    #[serde(default)]
    images: Option<Vec<Image>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    owner: PlaylistOwner,
    #[serde(default)]
    items: Option<PlaylistItemsRef>,
    #[serde(default)]
    tracks: Option<PlaylistItemsRef>,
}

impl From<SimplePlaylistWire> for SimplePlaylist {
    fn from(wire: SimplePlaylistWire) -> Self {
        Self {
            id: wire.id,
            uri: wire.uri,
            name: wire.name,
            description: wire.description,
            public: wire.public,
            collaborative: wire.collaborative,
            snapshot_id: wire.snapshot_id,
            images: wire.images,
            owner: wire.owner,
            items: wire.items.or(wire.tracks).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PlaylistWire")]
pub struct Playlist {
    pub id: String,
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default)]
    pub collaborative: bool,
    #[serde(default)]
    pub snapshot_id: String,
    #[serde(default)]
    pub images: Option<Vec<Image>>,
    #[serde(default)]
    pub owner: PlaylistOwner,
    #[serde(default)]
    pub items: Option<Paging<PlaylistTrackItem>>,
}

/// Spotify documents `items` and the deprecated `tracks`; a response may contain both.
#[derive(Deserialize)]
struct PlaylistWire {
    id: String,
    uri: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    public: Option<bool>,
    #[serde(default)]
    collaborative: bool,
    #[serde(default)]
    snapshot_id: String,
    #[serde(default)]
    images: Option<Vec<Image>>,
    #[serde(default)]
    owner: PlaylistOwner,
    #[serde(default)]
    items: Option<Paging<PlaylistTrackItem>>,
    #[serde(default)]
    tracks: Option<Paging<PlaylistTrackItem>>,
}

impl From<PlaylistWire> for Playlist {
    fn from(wire: PlaylistWire) -> Self {
        Self {
            id: wire.id,
            uri: wire.uri,
            name: wire.name,
            description: wire.description,
            public: wire.public,
            collaborative: wire.collaborative,
            snapshot_id: wire.snapshot_id,
            images: wire.images,
            owner: wire.owner,
            items: wire.items.or(wire.tracks),
        }
    }
}

impl Playlist {
    pub fn item_list(&self) -> &[PlaylistTrackItem] {
        self.items
            .as_ref()
            .map(|p| p.items.as_slice())
            .unwrap_or(&[])
    }

    pub fn total_items(&self) -> u32 {
        self.items.as_ref().map(|p| p.total).unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PlaylistTrackItemWire")]
pub struct PlaylistTrackItem {
    #[serde(default)]
    pub added_at: Option<String>,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub item: Option<Track>,
}

/// Spotify documents `item` and the deprecated `track`; a response may contain both.
#[derive(Deserialize)]
struct PlaylistTrackItemWire {
    #[serde(default)]
    added_at: Option<String>,
    #[serde(default)]
    is_local: bool,
    #[serde(default)]
    item: Option<Track>,
    #[serde(default)]
    track: Option<Track>,
}

impl From<PlaylistTrackItemWire> for PlaylistTrackItem {
    fn from(wire: PlaylistTrackItemWire) -> Self {
        Self {
            added_at: wire.added_at,
            is_local: wire.is_local,
            item: wire.item.or(wire.track),
        }
    }
}

impl PlaylistTrackItem {
    pub fn track(&self) -> Option<&Track> {
        self.item.as_ref().filter(|t| t.is_track())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTrack {
    #[serde(default)]
    pub added_at: String,
    pub track: Track,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAlbum {
    #[serde(default)]
    pub added_at: String,
    pub album: Album,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayHistoryContext {
    #[serde(default)]
    pub uri: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayHistoryItem {
    pub track: Track,
    #[serde(default)]
    pub played_at: String,
    #[serde(default)]
    pub context: Option<PlayHistoryContext>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    #[serde(default)]
    pub tracks: Option<Paging<Track>>,
    #[serde(default)]
    pub albums: Option<Paging<SimpleAlbum>>,
    #[serde(default)]
    pub artists: Option<Paging<Artist>>,
    #[serde(default)]
    pub playlists: Option<Paging<Option<SimplePlaylist>>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDevice {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub is_private_session: bool,
    #[serde(default)]
    pub is_restricted: bool,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub volume_percent: Option<u8>,
    #[serde(default)]
    pub supports_volume: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectContext {
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub kind: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub uri: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub href: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDisallows {
    #[serde(default)]
    pub interrupting_playback: bool,
    #[serde(default)]
    pub pausing: bool,
    #[serde(default)]
    pub resuming: bool,
    #[serde(default)]
    pub seeking: bool,
    #[serde(default)]
    pub skipping_next: bool,
    #[serde(default)]
    pub skipping_prev: bool,
    #[serde(default)]
    pub toggling_repeat_context: bool,
    #[serde(default)]
    pub toggling_repeat_track: bool,
    #[serde(default)]
    pub toggling_shuffle: bool,
    #[serde(default)]
    pub transferring_playback: bool,
}

impl ConnectDisallows {
    pub fn is_restricted_participant(&self) -> bool {
        self.interrupting_playback || self.transferring_playback || (self.pausing && self.resuming)
    }

    pub fn any_disallowed(&self) -> bool {
        self.interrupting_playback
            || self.pausing
            || self.resuming
            || self.seeking
            || self.skipping_next
            || self.skipping_prev
            || self.toggling_repeat_context
            || self.toggling_repeat_track
            || self.toggling_shuffle
            || self.transferring_playback
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectActions {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub disallows: ConnectDisallows,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectPlayerState {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub device: ConnectDevice,
    #[serde(default)]
    pub context: Option<ConnectContext>,
    #[serde(default)]
    pub timestamp: Option<u64>,
    #[serde(default)]
    pub is_playing: bool,
    #[serde(default)]
    pub progress_ms: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub currently_playing_type: String,
    #[serde(default)]
    pub item: Option<Track>,
    #[serde(default)]
    pub shuffle_state: bool,
    #[serde(default)]
    pub smart_shuffle: bool,
    #[serde(default)]
    pub repeat_state: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub actions: ConnectActions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayOffset {
    Position(u32),
    Uri(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectQueue {
    #[serde(default)]
    pub currently_playing: Option<Track>,
    #[serde(default)]
    pub queue: Vec<Track>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotResponse {
    pub snapshot_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DevicesResponse {
    #[serde(default)]
    pub(crate) devices: Vec<ConnectDevice>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FollowedArtistsResponse {
    pub(crate) artists: CursorPaging<Artist>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TracksResponse {
    #[serde(default)]
    pub(crate) tracks: Vec<Option<Track>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AlbumsResponse {
    #[serde(default)]
    pub(crate) albums: Vec<Option<Album>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ArtistsResponse {
    #[serde(default)]
    pub(crate) artists: Vec<Option<Artist>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_connect_player_state_with_disallows_and_nullable_context() {
        let with_ctx = r#"{
            "device": {
                "id": "dev-1",
                "is_active": true,
                "is_private_session": true,
                "is_restricted": true,
                "name": "Living Room Speaker",
                "type": "Speaker",
                "volume_percent": 55,
                "supports_volume": true
            },
            "context": {
                "type": "playlist",
                "uri": "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
                "href": "https://api.spotify.com/v1/playlists/37i9dQZF1DXcBWIGoYBM5M"
            },
            "timestamp": 1734500000000,
            "is_playing": true,
            "progress_ms": 12345,
            "currently_playing_type": "track",
            "shuffle_state": false,
            "smart_shuffle": true,
            "repeat_state": "context",
            "actions": {
                "disallows": {
                    "seeking": true,
                    "skipping_prev": true,
                    "toggling_shuffle": true,
                    "toggling_repeat_context": true,
                    "transferring_playback": true
                }
            }
        }"#;
        let parsed: ConnectPlayerState = serde_json::from_str(with_ctx).expect("valid player JSON");
        assert!(parsed.device.is_private_session);
        assert!(parsed.device.is_restricted);
        assert!(parsed.smart_shuffle);
        assert_eq!(parsed.currently_playing_type, "track");
        assert_eq!(parsed.timestamp, Some(1734500000000));
        assert_eq!(
            parsed.context.as_ref().map(|c| c.uri.as_str()),
            Some("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M")
        );
        assert!(parsed.actions.disallows.seeking);
        assert!(parsed.actions.disallows.skipping_prev);
        assert!(parsed.actions.disallows.is_restricted_participant());
        assert!(parsed.actions.disallows.any_disallowed());

        // Single-track / radio contexts set toggling_shuffle + toggling_repeat_context;
        // that alone must NOT flag a device as a restricted Jam participant.
        let radio_disallows = ConnectDisallows {
            toggling_shuffle: true,
            toggling_repeat_context: true,
            pausing: true,
            ..Default::default()
        };
        assert!(!radio_disallows.is_restricted_participant());

        let locked_transport = ConnectDisallows {
            pausing: true,
            resuming: true,
            ..Default::default()
        };
        assert!(locked_transport.is_restricted_participant());

        let with_null_ctx = r#"{
            "device": null,
            "context": null,
            "is_playing": false,
            "currently_playing_type": null,
            "actions": null
        }"#;
        let parsed_null: ConnectPlayerState =
            serde_json::from_str(with_null_ctx).expect("nullable fields deserialize safely");
        assert!(parsed_null.context.is_none());
        assert!(!parsed_null.actions.disallows.any_disallowed());
        assert!(!parsed_null.actions.disallows.is_restricted_participant());
    }
    #[test]
    fn playlists_decode_with_current_deprecated_and_both_field_names() {
        let entry = |keys: &[&str]| {
            let mut obj = serde_json::json!({ "is_local": false });
            for key in keys {
                obj[*key] = serde_json::json!({
                    "id": "t1", "uri": "spotify:track:t1", "name": "Song", "type": "track"
                });
            }
            obj
        };
        for (list_keys, item_keys) in [
            (vec!["items"], vec!["item"]),
            (vec!["tracks"], vec!["track"]),
            (vec!["items", "tracks"], vec!["item", "track"]),
        ] {
            let mut raw =
                serde_json::json!({ "id": "p", "uri": "spotify:playlist:p", "name": "P" });
            for key in &list_keys {
                raw[*key] = serde_json::json!({
                    "href": "", "limit": 50, "offset": 0, "total": 1, "items": [entry(&item_keys)]
                });
            }
            let full: Playlist = serde_json::from_str(&raw.to_string()).expect("full playlist");
            assert_eq!(full.total_items(), 1);
            assert_eq!(full.item_list()[0].track().unwrap().name, "Song");
            let simple: SimplePlaylist = serde_json::from_str(&raw.to_string()).expect("summary");
            assert_eq!(simple.items.total, 1);
        }
    }
}
