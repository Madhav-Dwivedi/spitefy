use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, watch};

pub use crate::model::DiscordRpcStatus;
use crate::model::{PlaybackSnapshot, PlaybackStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameDecodeError {
    TooShort,
    IncompletePayload { expected: usize, actual: usize },
    InvalidUtf8,
}

pub fn encode_ipc_frame(opcode: u32, payload_json: &str) -> Vec<u8> {
    let bytes = payload_json.as_bytes();
    let len = bytes.len() as u32;
    let mut out = Vec::with_capacity(8 + bytes.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

pub fn decode_ipc_frame(buf: &[u8]) -> Result<(u32, String), FrameDecodeError> {
    if buf.len() < 8 {
        return Err(FrameDecodeError::TooShort);
    }
    let opcode = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let actual = buf.len() - 8;
    if actual < len {
        return Err(FrameDecodeError::IncompletePayload {
            expected: len,
            actual,
        });
    }
    let payload = std::str::from_utf8(&buf[8..8 + len])
        .map_err(|_| FrameDecodeError::InvalidUtf8)?
        .to_owned();
    Ok((opcode, payload))
}

pub fn truncate_discord_field(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

pub fn is_valid_discord_client_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    let len = trimmed.len();
    (17..=22).contains(&len) && trimmed.bytes().all(|b| b.is_ascii_digit())
}

fn pad_discord_field(raw: &str, max_chars: usize) -> String {
    let mut s = truncate_discord_field(raw, max_chars);
    if s.chars().count() == 1 {
        // Discord requires details/state/large_text to be at least 2 characters.
        s.push('\u{00A0}');
    }
    s
}

pub fn build_set_activity_payload(
    snap: &PlaybackSnapshot,
    pid: u32,
    nonce: &str,
    now_unix_secs: u64,
) -> serde_json::Value {
    let activity = match (&snap.current_track, snap.status) {
        (Some(track), status)
            if !matches!(status, PlaybackStatus::Idle) && !track.name.trim().is_empty() =>
        {
            let mut act = serde_json::Map::new();
            // Discord ActivityType::Listening = 2
            act.insert("type".to_owned(), serde_json::json!(2));
            act.insert(
                "details".to_owned(),
                serde_json::json!(pad_discord_field(&track.name, 128)),
            );
            let artist_line = track.artist_line();
            if !artist_line.trim().is_empty() {
                act.insert(
                    "state".to_owned(),
                    serde_json::json!(pad_discord_field(&artist_line, 128)),
                );
            }

            let mut assets = serde_json::Map::new();
            if track.cover_url.starts_with("https://") || track.cover_url.starts_with("http://") {
                assets.insert("large_image".to_owned(), serde_json::json!(track.cover_url));
            } else {
                assets.insert("large_image".to_owned(), serde_json::json!("spitefy_logo"));
            }
            if !track.album_name.trim().is_empty() {
                assets.insert(
                    "large_text".to_owned(),
                    serde_json::json!(pad_discord_field(&track.album_name, 128)),
                );
            }
            assets.insert("small_image".to_owned(), serde_json::json!("spitefy_logo"));
            assets.insert(
                "small_text".to_owned(),
                serde_json::json!(if status == PlaybackStatus::Playing {
                    "Playing on spitefy"
                } else {
                    "Paused on spitefy"
                }),
            );
            act.insert("assets".to_owned(), serde_json::Value::Object(assets));

            if status == PlaybackStatus::Playing && track.duration_ms > 0 {
                let pos_ms = snap.position.projected_clamped(true, track.duration_ms);
                let pos_secs = u64::from(pos_ms / 1000);
                let dur_secs = u64::from(track.duration_ms / 1000);
                let start = now_unix_secs.saturating_sub(pos_secs);
                let end = start.saturating_add(dur_secs);
                act.insert(
                    "timestamps".to_owned(),
                    serde_json::json!({
                        "start": start,
                        "end": end,
                    }),
                );
            }

            serde_json::Value::Object(act)
        }
        _ => serde_json::Value::Null,
    };

    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": nonce,
    })
}

pub struct DiscordRpcManager {
    enabled: Mutex<bool>,
    client_id: Mutex<String>,
    latest_snapshot: Mutex<PlaybackSnapshot>,
    status_tx: watch::Sender<DiscordRpcStatus>,
    notify: Notify,
}

impl DiscordRpcManager {
    pub fn new(enabled: bool, client_id: String) -> Arc<Self> {
        let initial = if enabled {
            DiscordRpcStatus::Connecting
        } else {
            DiscordRpcStatus::Disabled
        };
        let (status_tx, _) = watch::channel(initial);
        Arc::new(Self {
            enabled: Mutex::new(enabled),
            client_id: Mutex::new(client_id.trim().to_owned()),
            latest_snapshot: Mutex::new(PlaybackSnapshot::default()),
            status_tx,
            notify: Notify::new(),
        })
    }

    pub fn status(&self) -> DiscordRpcStatus {
        *self.status_tx.borrow()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<DiscordRpcStatus> {
        self.status_tx.subscribe()
    }

    pub fn set_enabled(&self, enabled: bool) {
        *self.enabled.lock() = enabled;
        if !enabled {
            self.set_status(DiscordRpcStatus::Disabled);
        } else {
            self.set_status(DiscordRpcStatus::Connecting);
        }
        self.notify.notify_one();
    }

    pub fn set_client_id(&self, client_id: &str) {
        *self.client_id.lock() = client_id.trim().to_owned();
        self.notify.notify_one();
    }

    pub fn update_snapshot(&self, snap: PlaybackSnapshot) {
        let mut guard = self.latest_snapshot.lock();
        if *guard != snap {
            *guard = snap;
            self.notify.notify_one();
        }
    }

    pub fn trigger_shutdown(&self) {
        *self.enabled.lock() = false;
        self.set_status(DiscordRpcStatus::Disabled);
        self.notify.notify_one();
    }

    fn set_status(&self, next: DiscordRpcStatus) {
        self.status_tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
    }

    pub async fn run_loop(self: Arc<Self>) {
        let mut pipe: Option<IpcStream> = None;
        let mut connected_client_id = String::new();
        let mut backoff_secs = 5u64;
        let mut nonce_seq = 0u64;

        loop {
            let enabled = *self.enabled.lock();
            let client_id = self.client_id.lock().clone();

            if !enabled || !is_valid_discord_client_id(&client_id) {
                if let Some(mut stream) = pipe.take() {
                    nonce_seq = nonce_seq.saturating_add(1);
                    let clear = build_set_activity_payload(
                        &PlaybackSnapshot::default(),
                        std::process::id(),
                        &format!("spite-clr-{nonce_seq}"),
                        unix_now_secs(),
                    );
                    let _ = send_frame(&mut stream, 1, &clear.to_string()).await;
                    let _ = stream.shutdown().await;
                }
                connected_client_id.clear();
                self.set_status(if enabled {
                    DiscordRpcStatus::NotRunning
                } else {
                    DiscordRpcStatus::Disabled
                });
                self.notify.notified().await;
                continue;
            }

            if connected_client_id != client_id {
                pipe = None;
            }

            if pipe.is_none() {
                self.set_status(DiscordRpcStatus::Connecting);
                match connect_discord_ipc(&client_id).await {
                    Ok(stream) => {
                        pipe = Some(stream);
                        connected_client_id = client_id.clone();
                        backoff_secs = 5;
                        self.set_status(DiscordRpcStatus::Connected);
                    }
                    Err(err) => {
                        log::debug!("Discord IPC not ready: {err}");
                        self.set_status(DiscordRpcStatus::NotRunning);
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                            _ = self.notify.notified() => {}
                        }
                        backoff_secs = (backoff_secs.saturating_mul(2)).min(30);
                        continue;
                    }
                }
            }

            if let Some(ref mut stream) = pipe {
                let snap = self.latest_snapshot.lock().clone();
                nonce_seq = nonce_seq.saturating_add(1);
                let payload = build_set_activity_payload(
                    &snap,
                    std::process::id(),
                    &format!("spite-{nonce_seq}"),
                    unix_now_secs(),
                );
                if let Err(err) = send_frame(stream, 1, &payload.to_string()).await {
                    log::debug!("Discord IPC write error: {err}");
                    pipe = None;
                    connected_client_id.clear();
                    self.set_status(DiscordRpcStatus::NotRunning);
                    continue;
                }
                // Drain Discord's JSON reply frame so the OS pipe/socket buffer never fills up
                // and deadlocks future writes.
                if let Err(err) = drain_reply_frame(stream).await {
                    log::debug!("Discord IPC reply read error: {err}");
                    pipe = None;
                    connected_client_id.clear();
                    self.set_status(DiscordRpcStatus::NotRunning);
                    continue;
                }
            }

            tokio::select! {
                _ = self.notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(15)) => {}
            }
        }
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
type IpcStream = tokio::net::windows::named_pipe::NamedPipeClient;

#[cfg(unix)]
type IpcStream = tokio::net::UnixStream;

async fn send_frame(stream: &mut IpcStream, opcode: u32, payload_json: &str) -> Result<(), String> {
    let frame = encode_ipc_frame(opcode, payload_json);
    tokio::time::timeout(Duration::from_secs(3), async {
        stream
            .write_all(&frame)
            .await
            .map_err(|e| format!("IPC write failed: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("IPC flush failed: {e}"))
    })
    .await
    .map_err(|_| "IPC write timed out".to_owned())?
}

async fn drain_reply_frame(stream: &mut IpcStream) -> Result<(), String> {
    let mut header = [0u8; 8];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut header))
        .await
        .map_err(|_| "Discord IPC reply timed out".to_owned())?
        .map_err(|e| format!("Discord IPC reply header read failed: {e}"))?;
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 65_536 {
        return Err("Discord IPC reply payload too large".to_owned());
    }
    let mut body = vec![0u8; len];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut body))
        .await
        .map_err(|_| "Discord IPC reply body timed out".to_owned())?
        .map_err(|e| format!("Discord IPC reply body read failed: {e}"))?;
    if opcode == 2 {
        return Err("Discord IPC closed connection".to_owned());
    }
    Ok(())
}

async fn read_handshake_reply(stream: &mut IpcStream) -> Result<(), String> {
    let mut header = [0u8; 8];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut header))
        .await
        .map_err(|_| "Discord IPC handshake timed out".to_owned())?
        .map_err(|e| format!("Discord IPC handshake header read failed: {e}"))?;
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 65_536 {
        return Err("Discord IPC handshake payload too large".to_owned());
    }
    let mut body = vec![0u8; len];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut body))
        .await
        .map_err(|_| "Discord IPC handshake body timed out".to_owned())?
        .map_err(|e| format!("Discord IPC handshake body read failed: {e}"))?;
    if opcode != 1 {
        return Err(format!("Discord IPC handshake rejected (opcode {opcode})"));
    }
    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&body)
        && json.get("evt").and_then(|v| v.as_str()) == Some("ERROR")
    {
        return Err("Discord IPC handshake returned ERROR".to_owned());
    }
    Ok(())
}

#[cfg(windows)]
async fn connect_discord_ipc(client_id: &str) -> Result<IpcStream, String> {
    use tokio::net::windows::named_pipe::ClientOptions;

    for idx in 0..10 {
        let pipe_name = format!(r"\\.\pipe\discord-ipc-{idx}");
        if let Ok(mut client) = ClientOptions::new().open(&pipe_name) {
            let handshake = serde_json::json!({ "v": 1, "client_id": client_id }).to_string();
            if let Err(err) = send_frame(&mut client, 0, &handshake).await {
                log::debug!("Discord pipe {pipe_name} handshake send failed: {err}");
                continue;
            }
            if let Err(err) = read_handshake_reply(&mut client).await {
                log::debug!("Discord pipe {pipe_name} handshake failed: {err}");
                continue;
            }
            return Ok(client);
        }
    }
    Err("Discord IPC pipe not found".to_owned())
}

#[cfg(unix)]
async fn connect_discord_ipc(client_id: &str) -> Result<IpcStream, String> {
    let mut dirs = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
        && !xdg.trim().is_empty()
    {
        dirs.push(xdg);
    }
    dirs.push("/tmp".to_owned());

    for dir in dirs {
        for idx in 0..10 {
            let path = format!("{dir}/discord-ipc-{idx}");
            if let Ok(mut client) = tokio::net::UnixStream::connect(&path).await {
                let handshake = serde_json::json!({ "v": 1, "client_id": client_id }).to_string();
                if send_frame(&mut client, 0, &handshake).await.is_err()
                    || read_handshake_reply(&mut client).await.is_err()
                {
                    continue;
                }
                return Ok(client);
            }
        }
    }
    Err("Discord IPC socket not found".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TrackRef;
    use spite_soloist::SoloistPosition;

    #[test]
    fn ipc_frame_roundtrips_cleanly_and_rejects_truncated() {
        let encoded = encode_ipc_frame(1, r#"{"cmd":"SET_ACTIVITY"}"#);
        let (op, json) = decode_ipc_frame(&encoded).unwrap();
        assert_eq!(op, 1);
        assert_eq!(json, r#"{"cmd":"SET_ACTIVITY"}"#);

        assert_eq!(
            decode_ipc_frame(&[1, 2, 3]),
            Err(FrameDecodeError::TooShort)
        );
        assert!(matches!(
            decode_ipc_frame(&encoded[..encoded.len() - 2]),
            Err(FrameDecodeError::IncompletePayload { .. })
        ));
    }

    #[test]
    fn set_activity_payload_formats_playing_paused_and_idle_states() {
        let track = TrackRef {
            uri: "spotify:track:t1".into(),
            name: "Papercut".into(),
            artists: vec!["Linkin Park".into()],
            album_name: "Hybrid Theory".into(),
            cover_url: "https://i.scdn.co/image/cover123".into(),
            duration_ms: 185_000,
            ..TrackRef::default()
        };

        let playing = PlaybackSnapshot {
            status: PlaybackStatus::Playing,
            current_track: Some(track.clone()),
            position: SoloistPosition {
                position_ms: 35_000,
                timestamp_ms: 0,
                speed: 1.0,
            },
            ..PlaybackSnapshot::default()
        };
        let payload = build_set_activity_payload(&playing, 4242, "n1", 1_700_000_100);
        assert_eq!(payload["cmd"], "SET_ACTIVITY");
        assert_eq!(payload["args"]["activity"]["type"], 2);
        assert_eq!(payload["args"]["activity"]["details"], "Papercut");
        assert_eq!(payload["args"]["activity"]["state"], "Linkin Park");
        assert_eq!(
            payload["args"]["activity"]["timestamps"]["start"],
            1_700_000_065
        );
        assert_eq!(
            payload["args"]["activity"]["timestamps"]["end"],
            1_700_000_250
        );
        assert_eq!(
            payload["args"]["activity"]["assets"]["large_image"],
            "https://i.scdn.co/image/cover123"
        );

        let paused = PlaybackSnapshot {
            status: PlaybackStatus::Paused,
            current_track: Some(track),
            ..PlaybackSnapshot::default()
        };
        let paused_payload = build_set_activity_payload(&paused, 4242, "n2", 1_700_000_100);
        assert!(
            paused_payload["args"]["activity"]
                .get("timestamps")
                .is_none()
        );

        let idle_payload =
            build_set_activity_payload(&PlaybackSnapshot::default(), 4242, "n3", 1_700_000_100);
        assert!(idle_payload["args"]["activity"].is_null());
    }
}
