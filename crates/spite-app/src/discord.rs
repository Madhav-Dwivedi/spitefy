//! Clean-room Discord Rich Presence client over local Discord IPC named pipes (MIT).

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde_json::{Value, json};
use spite_engine::types::PlaybackState;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscordPresence {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String,
    pub start_unix_secs: u64,
    pub end_unix_secs: Option<u64>,
}

enum DiscordCmd {
    Configure {
        enabled: bool,
        client_id: String,
    },
    SetPresence(Option<DiscordPresence>),
    Shutdown,
}

/// Manages background Discord Rich Presence updates without blocking the UI thread.
pub struct DiscordController {
    tx: Sender<DiscordCmd>,
    status: Arc<Mutex<String>>,
    last_enabled: bool,
    last_uri: String,
    last_playing: bool,
    last_start_secs: u64,
}

impl DiscordController {
    pub fn start(enabled: bool, client_id: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(initial_status_label(enabled, &client_id)));
        let worker_status = Arc::clone(&status);

        if let Err(err) = std::thread::Builder::new()
            .name("spite-discord".to_owned())
            .spawn(move || worker_loop(rx, worker_status, enabled, client_id))
        {
            log::warn!("failed to spawn Discord RPC worker: {err}");
        }

        Self {
            tx,
            status,
            last_enabled: enabled,
            last_uri: String::new(),
            last_playing: false,
            last_start_secs: 0,
        }
    }

    pub fn status(&self) -> String {
        self.status.lock().clone()
    }

    pub fn configure(&mut self, enabled: bool, client_id: String) {
        self.last_enabled = enabled;
        self.last_uri.clear();
        self.last_playing = false;
        let _ = self.tx.send(DiscordCmd::Configure { enabled, client_id });
    }

    pub fn sync_playback(&mut self, state: &PlaybackState, position_ms: u32, duration_ms: u32) {
        if !self.last_enabled {
            return;
        }
        let Some(track) = state.current_index.and_then(|idx| state.queue.get(idx)) else {
            if !self.last_uri.is_empty() || self.last_playing {
                self.last_uri.clear();
                self.last_playing = false;
                let _ = self.tx.send(DiscordCmd::SetPresence(None));
            }
            return;
        };

        if !state.playing {
            if self.last_playing {
                self.last_playing = false;
                let _ = self.tx.send(DiscordCmd::SetPresence(None));
            }
            return;
        }

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let pos_secs = u64::from(position_ms / 1000);
        let dur_secs = u64::from(duration_ms / 1000);
        let start_secs = now_secs.saturating_sub(pos_secs);
        let end_secs = (dur_secs > 0).then(|| start_secs.saturating_add(dur_secs));

        let track_changed = self.last_uri != track.uri;
        let resumed = !self.last_playing;
        let drifted = start_secs.abs_diff(self.last_start_secs) >= 4;
        if !track_changed && !resumed && !drifted {
            return;
        }

        self.last_uri = track.uri.clone();
        self.last_playing = true;
        self.last_start_secs = start_secs;

        let presence = DiscordPresence {
            uri: track.uri.clone(),
            title: track.name.clone(),
            artist: track.artist_names.join(", "),
            album: track.album_name.clone(),
            cover_url: track.cover_url.clone(),
            start_unix_secs: start_secs,
            end_unix_secs: end_secs,
        };
        let _ = self.tx.send(DiscordCmd::SetPresence(Some(presence)));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(DiscordCmd::Shutdown);
    }
}

fn initial_status_label(enabled: bool, client_id: &str) -> String {
    if !enabled {
        "Disabled".to_owned()
    } else if client_id.trim().is_empty() {
        "Add Discord Application ID".to_owned()
    } else {
        "Connecting to Discord".to_owned()
    }
}

fn clamp_discord_text(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out: String = trimmed.chars().take(128).collect();
    if out.chars().count() < 2 {
        out.push(' ');
    }
    out
}

pub fn build_activity_payload(
    pid: u32,
    nonce: u64,
    presence: Option<&DiscordPresence>,
) -> Value {
    let activity = presence.map(|p| {
        let mut obj = serde_json::Map::new();
        obj.insert("type".to_owned(), json!(2)); // Listening to
        let details = clamp_discord_text(&p.title);
        if !details.is_empty() {
            obj.insert("details".to_owned(), json!(details));
        }
        let state = clamp_discord_text(&p.artist);
        if !state.is_empty() {
            obj.insert("state".to_owned(), json!(state));
        }
        let mut timestamps = serde_json::Map::new();
        timestamps.insert("start".to_owned(), json!(p.start_unix_secs));
        if let Some(end) = p.end_unix_secs {
            timestamps.insert("end".to_owned(), json!(end));
        }
        obj.insert("timestamps".to_owned(), Value::Object(timestamps));

        let mut assets = serde_json::Map::new();
        if p.cover_url.starts_with("https://") || p.cover_url.starts_with("http://") {
            assets.insert("large_image".to_owned(), json!(p.cover_url));
        }
        let album = clamp_discord_text(&p.album);
        if !album.is_empty() {
            assets.insert("large_text".to_owned(), json!(album));
        }
        if !assets.is_empty() {
            obj.insert("assets".to_owned(), Value::Object(assets));
        }
        Value::Object(obj)
    });

    json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": format!("spite-fy-{nonce}"),
    })
}

pub fn encode_ipc_frame(opcode: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string();
    let len = body.len() as u32;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out
}

pub fn decode_ipc_frame(reader: &mut impl Read) -> io::Result<(u32, Value)> {
    let mut header = [0_u8; 8];
    reader.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 4 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized Discord IPC frame",
        ));
    }
    let mut body = vec![0_u8; len];
    reader.read_exact(&mut body)?;
    let val: Value = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((opcode, val))
}

#[cfg(windows)]
fn open_discord_pipe(client_id: &str) -> Result<std::fs::File, String> {
    use std::fs::OpenOptions;

    for slot in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{slot}");
        match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(mut pipe) => {
                let hs = json!({
                    "v": 1,
                    "client_id": client_id.trim(),
                });
                let frame = encode_ipc_frame(OP_HANDSHAKE, &hs);
                pipe.write_all(&frame)
                    .and_then(|_| pipe.flush())
                    .map_err(|e| format!("Discord IPC handshake write failed: {e}"))?;
                let (_op, _reply) = decode_ipc_frame(&mut pipe)
                    .map_err(|e| format!("Discord IPC handshake read failed: {e}"))?;
                return Ok(pipe);
            }
            Err(_) => continue,
        }
    }
    Err("Discord not running".to_owned())
}

#[cfg(not(windows))]
fn open_discord_pipe(_client_id: &str) -> Result<std::fs::File, String> {
    Err("Discord named pipe IPC is only wired on Windows".to_owned())
}

fn close_pipe(pipe_opt: &mut Option<std::fs::File>, nonce: &mut u64) {
    if let Some(mut pipe) = pipe_opt.take() {
        *nonce = nonce.wrapping_add(1);
        let clear = build_activity_payload(std::process::id(), *nonce, None);
        let _ = pipe.write_all(&encode_ipc_frame(OP_FRAME, &clear));
        let _ = pipe.write_all(&encode_ipc_frame(OP_CLOSE, &json!({})));
        let _ = pipe.flush();
    }
}

fn worker_loop(
    rx: mpsc::Receiver<DiscordCmd>,
    status: Arc<Mutex<String>>,
    mut enabled: bool,
    mut client_id: String,
) {
    let mut presence: Option<DiscordPresence> = None;
    let mut pipe: Option<std::fs::File> = None;
    let mut next_connect_attempt = Instant::now();
    let mut nonce: u64 = 1;
    let pid = std::process::id();

    loop {
        let can_connect = enabled && !client_id.trim().is_empty();
        if !can_connect {
            if pipe.is_some() {
                close_pipe(&mut pipe, &mut nonce);
            }
            *status.lock() = initial_status_label(enabled, &client_id);
        } else if pipe.is_none() && Instant::now() >= next_connect_attempt {
            match open_discord_pipe(&client_id) {
                Ok(mut p) => {
                    *status.lock() = "Connected".to_owned();
                    nonce = nonce.wrapping_add(1);
                    let payload = build_activity_payload(pid, nonce, presence.as_ref());
                    if p.write_all(&encode_ipc_frame(OP_FRAME, &payload)).is_ok() {
                        let _ = decode_ipc_frame(&mut p);
                        pipe = Some(p);
                    } else {
                        *status.lock() = "Discord not running".to_owned();
                        next_connect_attempt = Instant::now() + Duration::from_secs(5);
                    }
                }
                Err(msg) => {
                    *status.lock() = msg;
                    next_connect_attempt = Instant::now() + Duration::from_secs(5);
                }
            }
        }

        let wait = if can_connect && pipe.is_none() {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(60)
        };

        let cmd = match rx.recv_timeout(wait) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let need_send = match cmd {
            DiscordCmd::Configure {
                enabled: next_en,
                client_id: next_id,
            } => {
                if next_id.trim() != client_id.trim() {
                    close_pipe(&mut pipe, &mut nonce);
                }
                enabled = next_en;
                client_id = next_id;
                next_connect_attempt = Instant::now();
                true
            }
            DiscordCmd::SetPresence(next_p) => {
                presence = next_p;
                true
            }
            DiscordCmd::Shutdown => {
                close_pipe(&mut pipe, &mut nonce);
                break;
            }
        };

        if need_send && enabled && !client_id.trim().is_empty() {
            if let Some(p) = pipe.as_mut() {
                nonce = nonce.wrapping_add(1);
                let payload = build_activity_payload(pid, nonce, presence.as_ref());
                let frame = encode_ipc_frame(OP_FRAME, &payload);
                if p.write_all(&frame).is_err() || decode_ipc_frame(p).is_err() {
                    pipe = None;
                    *status.lock() = "Discord not running".to_owned();
                    next_connect_attempt = Instant::now() + Duration::from_secs(5);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn ipc_frame_roundtrips() {
        let payload = json!({ "cmd": "SET_ACTIVITY", "nonce": "abc" });
        let bytes = encode_ipc_frame(OP_FRAME, &payload);
        let mut cursor = Cursor::new(bytes);
        let (op, decoded) = decode_ipc_frame(&mut cursor).unwrap();
        assert_eq!(op, OP_FRAME);
        assert_eq!(decoded, payload);
    }

    #[test]
    fn activity_payload_sets_listening_type_timestamps_and_filters_local_art() {
        let web = DiscordPresence {
            uri: "spotify:track:1".to_owned(),
            title: "Track One".to_owned(),
            artist: "Artist A".to_owned(),
            album: "Album X".to_owned(),
            cover_url: "https://i.scdn.co/image/abc".to_owned(),
            start_unix_secs: 1_700_000_000,
            end_unix_secs: Some(1_700_000_180),
        };
        let v = build_activity_payload(42, 7, Some(&web));
        assert_eq!(v["args"]["pid"], 42);
        assert_eq!(v["args"]["activity"]["type"], 2);
        assert_eq!(v["args"]["activity"]["details"], "Track One");
        assert_eq!(v["args"]["activity"]["state"], "Artist A");
        assert_eq!(
            v["args"]["activity"]["assets"]["large_image"],
            "https://i.scdn.co/image/abc"
        );

        let local = DiscordPresence {
            cover_url: "local-art://deadbeef".to_owned(),
            ..web
        };
        let v_local = build_activity_payload(42, 8, Some(&local));
        assert!(v_local["args"]["activity"]["assets"].get("large_image").is_none());

        let cleared = build_activity_payload(42, 9, None);
        assert!(cleared["args"]["activity"].is_null());
    }
}
