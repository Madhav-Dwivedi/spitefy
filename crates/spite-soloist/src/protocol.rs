use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DEFAULT_DEVICE_NAME: &str = "spitefy";

/// Repeat mode supported by Spotify Soloist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

impl RepeatMode {
    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw {
            Some("track") => Self::Track,
            Some("context") => Self::Context,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Context => "context",
            Self::Track => "track",
        }
    }
}

/// High-level commands sent over Soloist's local JSON WebSocket API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoloistCommand {
    Play,
    PlayUri(String),
    Pause,
    Next,
    Prev,
    Seek(u32),
    SetVolume(u8),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    AddToQueue(String),
    Activate,
    Deactivate,
    GetAuthState,
}

/// Encodes one high-level command into the JSON text frame(s) expected by
/// Spotify Soloist's WebSocket API (matching `soloist ctl`).
pub fn encode_commands(command: &SoloistCommand) -> Vec<String> {
    match command {
        SoloistCommand::Play => vec![json!({"type": "command", "command": "play"}).to_string()],
        SoloistCommand::PlayUri(uri) => {
            vec![json!({"type": "command", "command": "play", "uri": uri}).to_string()]
        }
        SoloistCommand::Pause => vec![json!({"type": "command", "command": "pause"}).to_string()],
        SoloistCommand::Next => {
            vec![json!({"type": "command", "command": "skip_next"}).to_string()]
        }
        SoloistCommand::Prev => {
            vec![json!({"type": "command", "command": "skip_prev"}).to_string()]
        }
        SoloistCommand::Seek(position_ms) => vec![
            json!({
                "type": "command",
                "command": "seek",
                "position_ms": position_ms,
            })
            .to_string(),
        ],
        SoloistCommand::SetVolume(volume) => vec![
            json!({
                "type": "command",
                "command": "set_volume",
                "volume": (*volume).min(100),
            })
            .to_string(),
        ],
        SoloistCommand::SetShuffle(enabled) => vec![
            json!({
                "type": "command",
                "command": "set_shuffle",
                "enabled": enabled,
            })
            .to_string(),
        ],
        SoloistCommand::SetRepeat(mode) => match mode {
            RepeatMode::Track => vec![
                json!({"type": "command", "command": "set_repeat_context", "enabled": false})
                    .to_string(),
                json!({"type": "command", "command": "set_repeat_track", "enabled": true})
                    .to_string(),
            ],
            RepeatMode::Context => vec![
                json!({"type": "command", "command": "set_repeat_track", "enabled": false})
                    .to_string(),
                json!({"type": "command", "command": "set_repeat_context", "enabled": true})
                    .to_string(),
            ],
            RepeatMode::Off => vec![
                json!({"type": "command", "command": "set_repeat_track", "enabled": false})
                    .to_string(),
                json!({"type": "command", "command": "set_repeat_context", "enabled": false})
                    .to_string(),
            ],
        },
        SoloistCommand::AddToQueue(uri) => vec![
            json!({
                "type": "command",
                "command": "add_to_queue",
                "uri": uri,
            })
            .to_string(),
        ],
        SoloistCommand::Activate => {
            vec![json!({"type": "command", "command": "activate"}).to_string()]
        }
        SoloistCommand::Deactivate => {
            vec![json!({"type": "command", "command": "deactivate"}).to_string()]
        }
        SoloistCommand::GetAuthState => {
            vec![json!({"type": "command", "command": "get_auth_state"}).to_string()]
        }
    }
}

/// Position object emitted in `playback_state` and `position_sync` events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SoloistPosition {
    pub position_ms: u32,
    pub timestamp_ms: u64,
    pub speed: f64,
}

impl SoloistPosition {
    /// Projects the reported position to the current wall clock when playing
    /// and `timestamp_ms` is a recent epoch timestamp.
    pub fn projected_now(&self, playing: bool) -> u32 {
        if !playing || self.timestamp_ms == 0 {
            return self.position_ms;
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if now_ms <= self.timestamp_ms {
            return self.position_ms;
        }
        let delta = now_ms.saturating_sub(self.timestamp_ms);
        // Ignore implausibly stale timestamps (> 60 minutes) to avoid bogus jumps
        // while still projecting long tracks and podcasts smoothly.
        if delta > 3_600_000 {
            return self.position_ms;
        }
        let speed = if self.speed.is_finite() && self.speed > 0.0 {
            self.speed
        } else {
            1.0
        };
        let advance = (delta as f64 * speed).round().min(u32::MAX as f64) as u32;
        self.position_ms.saturating_add(advance)
    }

    /// Projects the current playback position and clamps it to `duration_ms` when non-zero.
    pub fn projected_clamped(&self, playing: bool, duration_ms: u32) -> u32 {
        let raw = self.projected_now(playing);
        if duration_ms > 0 {
            raw.min(duration_ms)
        } else {
            raw
        }
    }
}

/// Common entity envelope used by Soloist for items, contexts, and queue rows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoloistEntity {
    pub uri: String,
    pub entity_type: String,
    pub name: String,
    pub cover_url: String,
    pub parent_uri: String,
    pub parent_name: String,
    pub creator_names: Vec<String>,
    pub creator_ids: Vec<String>,
    pub duration_ms: u32,
    pub explicit: bool,
}

impl SoloistEntity {
    pub fn is_empty(&self) -> bool {
        self.uri.is_empty()
    }
}

/// Full playback snapshot emitted by Soloist's `playback_state` event.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SoloistSnapshot {
    pub status: String,
    pub item: SoloistEntity,
    pub context: SoloistEntity,
    pub position: SoloistPosition,
    pub volume: u8,
    pub is_active: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

/// Parsed inbound WebSocket events from Soloist (plus internal disconnect notice).
#[derive(Clone, Debug, PartialEq)]
pub enum SoloistEvent {
    AuthState {
        logged_in: bool,
        is_active: bool,
        device_name: String,
    },
    PlaybackState(Box<SoloistSnapshot>),
    TrackChanged {
        item: SoloistEntity,
    },
    PlaybackChanged {
        status: String,
    },
    PositionSync {
        position: SoloistPosition,
    },
    VolumeChanged {
        volume: u8,
    },
    DeviceChanged {
        is_active: bool,
        device_name: String,
    },
    ContextChanged {
        context: SoloistEntity,
    },
    OptionsChanged {
        shuffle: bool,
        repeat: RepeatMode,
    },
    QueueChanged {
        upcoming: Vec<SoloistEntity>,
    },
    CommandResult {
        command: String,
    },
    Error {
        message: String,
    },
    Disconnected,
}

/// Extracts `<id>` from a 3-part `spotify:<kind>:<id>` URI.
pub fn spotify_uri_id(uri: &str) -> Option<&str> {
    let mut parts = uri.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("spotify"), Some(_kind), Some(id), None) if !id.is_empty() => Some(id),
        _ => None,
    }
}

fn pick_cover_url(covers: Option<&Vec<Value>>) -> String {
    let Some(covers) = covers else {
        return String::new();
    };
    let rank = |size: &str| match size {
        "large" => 0,
        "default" => 1,
        "xlarge" => 2,
        "small" => 3,
        _ => 4,
    };
    covers
        .iter()
        .filter_map(|entry| {
            let url = entry.get("url").and_then(Value::as_str)?.trim();
            if url.is_empty() {
                return None;
            }
            let size = entry.get("size").and_then(Value::as_str).unwrap_or("");
            Some((rank(size), url))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, url)| url.to_owned())
        .unwrap_or_default()
}

fn parse_entity(value: Option<&Value>) -> SoloistEntity {
    let Some(obj) = value.and_then(Value::as_object) else {
        return SoloistEntity::default();
    };
    let uri = obj
        .get("uri")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let entity_type = obj
        .get("entity_type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let decorations = obj.get("decorations");
    let name = decorations
        .and_then(|d| d.get("identity"))
        .and_then(|i| i.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let cover_url = pick_cover_url(
        decorations
            .and_then(|d| d.get("visual_identity"))
            .and_then(|v| v.get("cover"))
            .and_then(Value::as_array),
    );
    let parent_entity = decorations
        .and_then(|d| d.get("parent"))
        .and_then(|p| p.get("entity"));
    let parent_uri = parent_entity
        .and_then(|p| p.get("uri"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let parent_name = parent_entity
        .and_then(|p| p.get("decorations"))
        .and_then(|d| d.get("identity"))
        .and_then(|i| i.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut creator_names = Vec::new();
    let mut creator_ids = Vec::new();
    if let Some(creators) = decorations
        .and_then(|d| d.get("creators"))
        .and_then(Value::as_array)
    {
        for creator in creators {
            let entity = creator.get("entity").unwrap_or(creator);
            let cname = entity
                .get("decorations")
                .and_then(|d| d.get("identity"))
                .and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !cname.is_empty() {
                creator_names.push(cname.to_owned());
                let cid = entity
                    .get("uri")
                    .and_then(Value::as_str)
                    .and_then(spotify_uri_id)
                    .unwrap_or_default()
                    .to_owned();
                creator_ids.push(cid);
            }
        }
    }
    let playback = decorations.and_then(|d| d.get("playback"));
    let duration_ms = playback
        .and_then(|p| p.get("duration_ms"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32;
    let explicit = playback
        .and_then(|p| p.get("content_ratings"))
        .and_then(Value::as_array)
        .is_some_and(|ratings| {
            ratings.iter().any(|r| {
                r.as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("explicit"))
            })
        });
    SoloistEntity {
        uri,
        entity_type,
        name,
        cover_url,
        parent_uri,
        parent_name,
        creator_names,
        creator_ids,
        duration_ms,
        explicit,
    }
}

fn parse_position(value: Option<&Value>) -> SoloistPosition {
    let Some(obj) = value.and_then(Value::as_object) else {
        return SoloistPosition::default();
    };
    SoloistPosition {
        position_ms: obj
            .get("position_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32,
        timestamp_ms: obj.get("timestamp_ms").and_then(Value::as_u64).unwrap_or(0),
        speed: obj.get("speed").and_then(Value::as_f64).unwrap_or(1.0),
    }
}

/// Parses one JSON text frame emitted by Soloist's WebSocket server.
pub fn parse_event(text: &str) -> Option<SoloistEvent> {
    let value: Value = serde_json::from_str(text).ok()?;
    let event_type = value.get("type").and_then(Value::as_str)?;
    match event_type {
        "auth_state" => Some(SoloistEvent::AuthState {
            logged_in: value
                .get("logged_in")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_active: value
                .get("is_active")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            device_name: value
                .get("device_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        }),
        "playback_state" => {
            let options = value.get("options");
            Some(SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
                status: value
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("idle")
                    .to_owned(),
                item: parse_entity(value.get("item")),
                context: parse_entity(value.get("context")),
                position: parse_position(value.get("position")),
                volume: value
                    .get("volume")
                    .and_then(Value::as_u64)
                    .unwrap_or(100)
                    .min(100) as u8,
                is_active: value
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                shuffle: options
                    .and_then(|o| o.get("shuffle"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                repeat: RepeatMode::from_wire(
                    options
                        .and_then(|o| o.get("repeat"))
                        .and_then(Value::as_str),
                ),
            })))
        }
        "track_changed" => Some(SoloistEvent::TrackChanged {
            item: parse_entity(value.get("item")),
        }),
        "playback_changed" => Some(SoloistEvent::PlaybackChanged {
            status: value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_owned(),
        }),
        "position_sync" => Some(SoloistEvent::PositionSync {
            position: parse_position(value.get("position")),
        }),
        "volume_changed" => Some(SoloistEvent::VolumeChanged {
            volume: value
                .get("volume")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .min(100) as u8,
        }),
        "device_changed" => Some(SoloistEvent::DeviceChanged {
            is_active: value
                .get("is_active")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            device_name: value
                .get("device_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        }),
        "context_changed" => Some(SoloistEvent::ContextChanged {
            context: parse_entity(value.get("context")),
        }),
        "options_changed" => {
            let options = value.get("options");
            Some(SoloistEvent::OptionsChanged {
                shuffle: options
                    .and_then(|o| o.get("shuffle"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                repeat: RepeatMode::from_wire(
                    options
                        .and_then(|o| o.get("repeat"))
                        .and_then(Value::as_str),
                ),
            })
        }
        "queue_changed" => {
            let upcoming = value
                .get("upcoming")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| parse_entity(entry.get("item").or(Some(entry))))
                        .filter(|entity| !entity.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            Some(SoloistEvent::QueueChanged { upcoming })
        }
        "command_result" => Some(SoloistEvent::CommandResult {
            command: value
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }),
        "error" => Some(SoloistEvent::Error {
            message: value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Spotify Soloist reported an error")
                .to_owned(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_all_wire_commands_accurately() {
        assert_eq!(
            encode_commands(&SoloistCommand::Play),
            vec![r#"{"command":"play","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::PlayUri("spotify:track:abc".into())),
            vec![r#"{"command":"play","type":"command","uri":"spotify:track:abc"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Pause),
            vec![r#"{"command":"pause","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Next),
            vec![r#"{"command":"skip_next","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Prev),
            vec![r#"{"command":"skip_prev","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Seek(42_500)),
            vec![r#"{"command":"seek","position_ms":42500,"type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::SetVolume(150)),
            vec![r#"{"command":"set_volume","type":"command","volume":100}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::SetShuffle(true)),
            vec![r#"{"command":"set_shuffle","enabled":true,"type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::AddToQueue("spotify:track:xyz".into())),
            vec![r#"{"command":"add_to_queue","type":"command","uri":"spotify:track:xyz"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Activate),
            vec![r#"{"command":"activate","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::Deactivate),
            vec![r#"{"command":"deactivate","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::GetAuthState),
            vec![r#"{"command":"get_auth_state","type":"command"}"#]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::SetRepeat(RepeatMode::Off)),
            vec![
                r#"{"command":"set_repeat_track","enabled":false,"type":"command"}"#,
                r#"{"command":"set_repeat_context","enabled":false,"type":"command"}"#,
            ]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::SetRepeat(RepeatMode::Context)),
            vec![
                r#"{"command":"set_repeat_track","enabled":false,"type":"command"}"#,
                r#"{"command":"set_repeat_context","enabled":true,"type":"command"}"#,
            ]
        );
        assert_eq!(
            encode_commands(&SoloistCommand::SetRepeat(RepeatMode::Track)),
            vec![
                r#"{"command":"set_repeat_context","enabled":false,"type":"command"}"#,
                r#"{"command":"set_repeat_track","enabled":true,"type":"command"}"#,
            ]
        );
    }

    #[test]
    fn parses_playback_state_and_entity_details() {
        let raw = r#"{
            "type": "playback_state",
            "status": "playing",
            "item": {
                "uri": "spotify:track:2JRo0gjbX4GrCqBYdRohoo",
                "entity_type": "track",
                "decorations": {
                    "identity": { "name": "My Song" },
                    "visual_identity": {
                        "cover": [
                            { "url": "https://i.scdn.co/small", "size": "small" },
                            { "url": "https://i.scdn.co/large", "size": "large" }
                        ]
                    },
                    "parent": {
                        "entity": {
                            "uri": "spotify:album:4aawyAB9vmqN3uQ7FjRGTy",
                            "entity_type": "album",
                            "decorations": { "identity": { "name": "Album Name" } }
                        }
                    },
                    "creators": [
                        {
                            "entity": {
                                "uri": "spotify:artist:12345",
                                "entity_type": "artist",
                                "decorations": { "identity": { "name": "Artist One" } }
                            }
                        }
                    ],
                    "playback": { "duration_ms": 210000, "content_ratings": ["explicit"] }
                }
            },
            "context": {
                "uri": "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
                "entity_type": "playlist"
            },
            "position": { "position_ms": 45000, "timestamp_ms": 0, "speed": 1.0 },
            "volume": 65,
            "is_active": true,
            "options": { "shuffle": false, "repeat": "context" }
        }"#;
        let event = parse_event(raw).expect("valid playback_state");
        match event {
            SoloistEvent::PlaybackState(snap) => {
                assert_eq!(snap.status, "playing");
                assert_eq!(snap.item.name, "My Song");
                assert_eq!(snap.item.cover_url, "https://i.scdn.co/large");
                assert_eq!(snap.item.parent_name, "Album Name");
                assert_eq!(snap.item.creator_names, vec!["Artist One"]);
                assert_eq!(snap.item.creator_ids, vec!["12345"]);
                assert!(snap.item.explicit);
                assert_eq!(snap.repeat, RepeatMode::Context);
                assert_eq!(snap.volume, 65);
                assert!(snap.is_active);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn parses_queue_auth_and_error_events() {
        let queue_json = r#"{
            "type": "queue_changed",
            "upcoming": [
                { "item": { "uri": "spotify:track:111", "entity_type": "track", "decorations": { "identity": { "name": "Next Up" } } } },
                { "uri": "spotify:track:222", "entity_type": "track", "decorations": { "identity": { "name": "Two Up" } } }
            ]
        }"#;
        match parse_event(queue_json) {
            Some(SoloistEvent::QueueChanged { upcoming }) => {
                assert_eq!(upcoming.len(), 2);
                assert_eq!(upcoming[0].name, "Next Up");
                assert_eq!(upcoming[1].name, "Two Up");
            }
            other => panic!("unexpected queue event: {other:?}"),
        }

        match parse_event(
            r#"{"type":"auth_state","logged_in":true,"is_active":false,"device_name":"spitefy"}"#,
        ) {
            Some(SoloistEvent::AuthState {
                logged_in,
                is_active,
                device_name,
            }) => {
                assert!(logged_in);
                assert!(!is_active);
                assert_eq!(device_name, "spitefy");
            }
            other => panic!("unexpected auth event: {other:?}"),
        }

        match parse_event(r#"{"type":"error","message":"boom"}"#) {
            Some(SoloistEvent::Error { message }) => assert_eq!(message, "boom"),
            other => panic!("unexpected error event: {other:?}"),
        }
    }

    #[test]
    fn projects_position_when_playing() {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let pos = SoloistPosition {
            position_ms: 10_000,
            timestamp_ms: now_ms.saturating_sub(1_500),
            speed: 1.0,
        };
        assert_eq!(pos.projected_now(false), 10_000);
        let projected = pos.projected_now(true);
        assert!(
            (11_400..=12_200).contains(&projected),
            "unexpected projected position: {projected}"
        );

        let long_pos = SoloistPosition {
            position_ms: 60_000,
            timestamp_ms: now_ms.saturating_sub(360_000),
            speed: 1.0,
        };
        let long_projected = long_pos.projected_now(true);
        assert!(
            (419_000..=422_000).contains(&long_projected),
            "expected >5m projection to advance: {long_projected}"
        );
        assert_eq!(long_pos.projected_clamped(true, 300_000), 300_000);

        let stale_pos = SoloistPosition {
            position_ms: 15_000,
            timestamp_ms: now_ms.saturating_sub(3_700_000),
            speed: 1.0,
        };
        assert_eq!(stale_pos.projected_now(true), 15_000);
    }
}
