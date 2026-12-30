use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use tokio::sync::{Mutex as AsyncMutex, watch};

pub use crate::model::ScrobbleStatus;
use crate::model::{PlaybackSnapshot, PlaybackStatus, TrackRef};

const KEYRING_SERVICE: &str = "spitefy";
const KEY_LB_TOKEN: &str = "listenbrainz_token";
const KEY_LASTFM_SECRET: &str = "lastfm_api_secret";
const KEY_LASTFM_SESSION: &str = "lastfm_session_key";
const KEY_LASTFM_USERNAME: &str = "lastfm_username";

const MIN_SCROBBLE_DURATION_MS: u32 = 30_000;
const MAX_TICK_GAP: Duration = Duration::from_secs(10);
const MAX_RETRY_QUEUE: usize = 32;

const LISTENBRAINZ_SUBMIT_URL: &str = "https://api.listenbrainz.org/1/submit-listens";
const LASTFM_API_URL: &str = "https://ws.audioscrobbler.com/2.0/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScrobbleAction {
    NowPlaying(TrackRef),
    Scrobble { track: TrackRef, started_unix: u64 },
}

/// A finished track this close to its start is being played again.
const REPLAY_WINDOW_MS: u32 = 10_000;

/// Pure, clock-injected session tracker for ListenBrainz & Last.fm scrobbling.
#[derive(Debug, Default)]
pub struct ScrobbleTracker {
    track_key: Option<String>,
    track: Option<TrackRef>,
    started_unix: u64,
    accumulated_play_ms: u64,
    last_pos_ms: u32,
    last_tick: Option<Instant>,
    now_playing_sent: bool,
    scrobbled: bool,
}

impl ScrobbleTracker {
    pub fn on_snapshot(
        &mut self,
        snap: &PlaybackSnapshot,
        now: Instant,
        now_unix: u64,
    ) -> Vec<ScrobbleAction> {
        let mut actions = Vec::new();
        let Some(ref track) = snap.current_track else {
            self.reset();
            return actions;
        };

        let key = track_session_key(track);
        if key.is_none() || track.duration_ms < MIN_SCROBBLE_DURATION_MS {
            if self.track_key.as_ref() != key.as_ref() {
                self.reset();
            } else {
                self.last_tick = None;
            }
            return actions;
        }

        if self.track_key != key {
            self.track_key = key;
            self.track = Some(track.clone());
            self.start_listen();
        }

        // Repeat One and replays keep the same track, so a scrobbled listen that jumps
        // back to the beginning counts as a new listen (including mid-track restarts and >8m tracks).
        let cur_pos_ms = snap
            .position
            .projected_now(snap.status == PlaybackStatus::Playing);
        if snap.status == PlaybackStatus::Playing
            && self.scrobbled
            && cur_pos_ms < REPLAY_WINDOW_MS
            && self.last_pos_ms >= 30_000.min(track.duration_ms / 2)
        {
            self.start_listen();
        }
        self.last_pos_ms = cur_pos_ms;

        if snap.status == PlaybackStatus::Playing {
            let Some(ref active_track) = self.track else {
                return actions;
            };
            if !self.now_playing_sent {
                self.now_playing_sent = true;
                // Counted from here, because the track may have been loaded paused for hours.
                self.started_unix = now_unix;
                actions.push(ScrobbleAction::NowPlaying(active_track.clone()));
            }
            if let Some(prev) = self.last_tick {
                let delta = now.saturating_duration_since(prev).min(MAX_TICK_GAP);
                self.accumulated_play_ms = self
                    .accumulated_play_ms
                    .saturating_add(delta.as_millis() as u64);
            }
            self.last_tick = Some(now);

            let threshold_ms = u64::from(active_track.duration_ms / 2).min(240_000);
            if !self.scrobbled && self.accumulated_play_ms >= threshold_ms {
                self.scrobbled = true;
                actions.push(ScrobbleAction::Scrobble {
                    track: active_track.clone(),
                    started_unix: self.started_unix,
                });
            }
        } else {
            self.last_tick = None;
        }

        actions
    }

    fn start_listen(&mut self) {
        self.started_unix = 0;
        self.accumulated_play_ms = 0;
        self.last_pos_ms = 0;
        self.last_tick = None;
        self.now_playing_sent = false;
        self.scrobbled = false;
    }

    pub fn reset(&mut self) {
        self.track_key = None;
        self.track = None;
        self.start_listen();
    }
}

fn track_session_key(track: &TrackRef) -> Option<String> {
    let title = track.name.trim();
    let artist = track.artists.first().map(|s| s.trim()).unwrap_or("");
    if title.is_empty() || artist.is_empty() || artist == "Unknown Artist" {
        return None;
    }
    if !track.uri.trim().is_empty() {
        Some(track.uri.clone())
    } else {
        Some(format!("{artist}|{title}|{}", track.duration_ms))
    }
}

/// Pure RFC 1321 MD5 digest formatted as lowercase hexadecimal.
pub fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut data = Vec::with_capacity(input.len() + 72);
    data.extend_from_slice(input);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in data.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let base = i * 4;
            *word = u32::from_le_bytes([
                chunk[base],
                chunk[base + 1],
                chunk[base + 2],
                chunk[base + 3],
            ]);
        }

        let mut a = a0;
        let mut b = b0;
        let mut c = c0;
        let mut d = d0;

        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }

        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            let _ = write!(out, "{byte:02x}");
        }
    }
    out
}

/// Computes the Last.fm Web Services `api_sig` MD5 signature for sorted parameters.
pub fn lastfm_api_sig(params: &[(&str, &str)], api_secret: &str) -> String {
    let mut filtered: Vec<(&str, &str)> = params
        .iter()
        .copied()
        .filter(|(k, _)| *k != "format" && *k != "callback")
        .collect();
    filtered.sort_by(|a, b| a.0.cmp(b.0));

    let mut buf = String::new();
    for (k, v) in filtered {
        buf.push_str(k);
        buf.push_str(v);
    }
    buf.push_str(api_secret);
    md5_hex(buf.as_bytes())
}

pub fn build_listenbrainz_payload(
    listen_type: &str,
    track: &TrackRef,
    started_unix: u64,
) -> serde_json::Value {
    let mut additional_info = serde_json::Map::new();
    additional_info.insert("media_player".to_owned(), serde_json::json!("spitefy"));
    if track.duration_ms > 0 {
        additional_info.insert(
            "duration_ms".to_owned(),
            serde_json::json!(track.duration_ms),
        );
    }
    if let Some(id) = track.uri.strip_prefix("spotify:track:") {
        additional_info.insert(
            "spotify_id".to_owned(),
            serde_json::json!(format!("https://open.spotify.com/track/{id}")),
        );
    }

    let mut meta = serde_json::Map::new();
    meta.insert(
        "artist_name".to_owned(),
        serde_json::json!(track.artist_line()),
    );
    meta.insert("track_name".to_owned(), serde_json::json!(track.name));
    if !track.album_name.trim().is_empty() {
        meta.insert(
            "release_name".to_owned(),
            serde_json::json!(track.album_name),
        );
    }
    meta.insert(
        "additional_info".to_owned(),
        serde_json::Value::Object(additional_info),
    );

    let mut item = serde_json::Map::new();
    if listen_type != "playing_now" {
        item.insert("listened_at".to_owned(), serde_json::json!(started_unix));
    }
    item.insert("track_metadata".to_owned(), serde_json::Value::Object(meta));

    serde_json::json!({
        "listen_type": listen_type,
        "payload": [serde_json::Value::Object(item)],
    })
}

#[derive(Clone, Debug, Default)]
struct ScrobbleConfig {
    listenbrainz_enabled: bool,
    lastfm_enabled: bool,
    lastfm_api_key: String,
}

#[derive(Clone, Default)]
struct ScrobbleSecrets {
    listenbrainz_token: Option<String>,
    lastfm_api_secret: Option<String>,
    lastfm_session_key: Option<String>,
    lastfm_username: Option<String>,
}

#[derive(Clone, Debug)]
enum PendingTarget {
    ListenBrainz,
    LastFm,
}

#[derive(Clone, Debug)]
struct PendingScrobble {
    target: PendingTarget,
    track: TrackRef,
    started_unix: u64,
    attempts: u8,
}

pub struct ScrobbleManager {
    http: reqwest::Client,
    tracker: Mutex<ScrobbleTracker>,
    config: Mutex<ScrobbleConfig>,
    secrets: Mutex<ScrobbleSecrets>,
    pending_lastfm: Mutex<Option<(String, String)>>,
    retry_queue: Mutex<VecDeque<PendingScrobble>>,
    total_scrobbled: Mutex<u64>,
    last_scrobbled_track: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
    status_tx: watch::Sender<ScrobbleStatus>,
    submit_lock: AsyncMutex<()>,
}

impl ScrobbleManager {
    pub fn new(
        listenbrainz_enabled: bool,
        lastfm_enabled: bool,
        lastfm_api_key: String,
    ) -> Arc<Self> {
        Self::new_with_proxy(
            listenbrainz_enabled,
            lastfm_enabled,
            lastfm_api_key,
            "system",
            "",
        )
    }

    pub fn new_with_proxy(
        listenbrainz_enabled: bool,
        lastfm_enabled: bool,
        lastfm_api_key: String,
        proxy_mode: &str,
        proxy_url: &str,
    ) -> Arc<Self> {
        let http = spite_api::apply_proxy(
            reqwest::Client::builder()
                .user_agent("spitefy/0.2.0")
                .timeout(Duration::from_secs(12)),
            proxy_mode,
            proxy_url,
        )
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

        let config = ScrobbleConfig {
            listenbrainz_enabled,
            lastfm_enabled,
            lastfm_api_key: lastfm_api_key.trim().to_owned(),
        };
        let initial = ScrobbleStatus {
            listenbrainz_enabled,
            lastfm_enabled,
            ..ScrobbleStatus::default()
        };
        let (status_tx, _) = watch::channel(initial);
        let mgr = Arc::new(Self {
            http,
            tracker: Mutex::new(ScrobbleTracker::default()),
            config: Mutex::new(config),
            secrets: Mutex::new(ScrobbleSecrets::default()),
            pending_lastfm: Mutex::new(None),
            retry_queue: Mutex::new(VecDeque::new()),
            total_scrobbled: Mutex::new(0),
            last_scrobbled_track: Mutex::new(None),
            last_error: Mutex::new(None),
            status_tx,
            submit_lock: AsyncMutex::new(()),
        });
        mgr.publish_status();
        mgr
    }

    pub fn status(&self) -> ScrobbleStatus {
        self.status_tx.borrow().clone()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<ScrobbleStatus> {
        self.status_tx.subscribe()
    }

    pub fn update_config(
        &self,
        listenbrainz_enabled: bool,
        lastfm_enabled: bool,
        lastfm_api_key: String,
    ) {
        let trimmed_key = lastfm_api_key.trim().to_owned();
        let key_changed = {
            let mut cfg = self.config.lock();
            let changed = cfg.lastfm_api_key != trimmed_key;
            cfg.listenbrainz_enabled = listenbrainz_enabled;
            cfg.lastfm_enabled = lastfm_enabled;
            cfg.lastfm_api_key = trimmed_key;
            changed
        };
        if key_changed {
            *self.pending_lastfm.lock() = None;
        }
        self.publish_status();
    }

    pub async fn restore_secrets(&self) {
        let loaded = tokio::task::spawn_blocking(|| ScrobbleSecrets {
            listenbrainz_token: read_keyring_secret(KEY_LB_TOKEN),
            lastfm_api_secret: read_keyring_secret(KEY_LASTFM_SECRET),
            lastfm_session_key: read_keyring_secret(KEY_LASTFM_SESSION),
            lastfm_username: read_keyring_secret(KEY_LASTFM_USERNAME),
        })
        .await;
        if let Ok(sec) = loaded {
            *self.secrets.lock() = sec;
            self.publish_status();
        }
    }

    pub async fn save_listenbrainz_token(&self, token: &str) -> Result<(), String> {
        let trimmed = token.trim().to_owned();
        if trimmed.is_empty() {
            return Err("ListenBrainz user token cannot be empty.".to_owned());
        }
        let cloned = trimmed.clone();
        tokio::task::spawn_blocking(move || write_keyring_secret(KEY_LB_TOKEN, &cloned))
            .await
            .map_err(|e| e.to_string())??;
        self.secrets.lock().listenbrainz_token = Some(trimmed);
        *self.last_error.lock() = None;
        self.publish_status();
        Ok(())
    }

    pub async fn clear_listenbrainz_token(&self) -> Result<(), String> {
        tokio::task::spawn_blocking(|| delete_keyring_secret(KEY_LB_TOKEN))
            .await
            .map_err(|e| e.to_string())??;
        self.secrets.lock().listenbrainz_token = None;
        self.publish_status();
        Ok(())
    }

    pub async fn save_lastfm_api_secret(&self, secret: &str) -> Result<(), String> {
        let trimmed = secret.trim().to_owned();
        if trimmed.is_empty() {
            return Err("Last.fm API secret cannot be empty.".to_owned());
        }
        let cloned = trimmed.clone();
        tokio::task::spawn_blocking(move || write_keyring_secret(KEY_LASTFM_SECRET, &cloned))
            .await
            .map_err(|e| e.to_string())??;
        self.secrets.lock().lastfm_api_secret = Some(trimmed);
        *self.pending_lastfm.lock() = None;
        *self.last_error.lock() = None;
        self.publish_status();
        Ok(())
    }

    pub async fn clear_lastfm_api_secret(&self) -> Result<(), String> {
        tokio::task::spawn_blocking(|| delete_keyring_secret(KEY_LASTFM_SECRET))
            .await
            .map_err(|e| e.to_string())??;
        self.secrets.lock().lastfm_api_secret = None;
        *self.pending_lastfm.lock() = None;
        self.publish_status();
        Ok(())
    }

    pub async fn start_lastfm_auth(&self) -> Result<String, String> {
        let api_key = self.config.lock().lastfm_api_key.clone();
        let api_secret = self
            .secrets
            .lock()
            .lastfm_api_secret
            .clone()
            .ok_or_else(|| "Save your Last.fm API Secret before connecting.".to_owned())?;
        if api_key.is_empty() {
            return Err("Save your Last.fm API Key before connecting.".to_owned());
        }

        let params = [("api_key", api_key.as_str()), ("method", "auth.getToken")];
        let sig = lastfm_api_sig(&params, &api_secret);
        let resp = self
            .http
            .get(LASTFM_API_URL)
            .query(&[
                ("method", "auth.getToken"),
                ("api_key", api_key.as_str()),
                ("api_sig", sig.as_str()),
                ("format", "json"),
            ])
            .send()
            .await
            .map_err(|e| format!("Last.fm auth.getToken request failed: {e}"))?;

        let status = resp.status();
        let json: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Last.fm auth.getToken response: {e}"))?;
        if !status.is_success() || json.get("error").is_some() {
            let msg = json
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Last.fm returned an error");
            return Err(format!("Last.fm auth.getToken failed ({status}): {msg}"));
        }
        let token = json
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Last.fm response did not include a request token.".to_owned())?
            .to_owned();

        let auth_url = build_lastfm_auth_url(&api_key, &token)?;
        *self.pending_lastfm.lock() = Some((token, auth_url.clone()));
        *self.last_error.lock() = None;
        self.publish_status();
        Ok(auth_url)
    }

    pub fn cancel_lastfm_auth(&self) {
        *self.pending_lastfm.lock() = None;
        *self.last_error.lock() = None;
        self.publish_status();
    }

    pub async fn complete_lastfm_auth(&self) -> Result<String, String> {
        let token = self
            .pending_lastfm
            .lock()
            .as_ref()
            .map(|(tok, _)| tok.clone())
            .ok_or_else(|| {
                "No pending Last.fm authorization token. Click Authorize first.".to_owned()
            })?;
        let api_key = self.config.lock().lastfm_api_key.clone();
        let api_secret = self
            .secrets
            .lock()
            .lastfm_api_secret
            .clone()
            .ok_or_else(|| "Last.fm API Secret is missing.".to_owned())?;
        if api_key.is_empty() {
            return Err("Last.fm API Key is missing.".to_owned());
        }

        let params = [
            ("api_key", api_key.as_str()),
            ("method", "auth.getSession"),
            ("token", token.as_str()),
        ];
        let sig = lastfm_api_sig(&params, &api_secret);
        let resp = self
            .http
            .get(LASTFM_API_URL)
            .query(&[
                ("method", "auth.getSession"),
                ("api_key", api_key.as_str()),
                ("token", token.as_str()),
                ("api_sig", sig.as_str()),
                ("format", "json"),
            ])
            .send()
            .await
            .map_err(|e| format!("Last.fm auth.getSession request failed: {e}"))?;

        let status = resp.status();
        let json: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Last.fm auth.getSession response: {e}"))?;
        if !status.is_success() || json.get("error").is_some() {
            let msg = json
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Authorize the token in your browser before completing.");
            return Err(format!("Last.fm session exchange failed ({status}): {msg}"));
        }

        let session = json
            .get("session")
            .ok_or_else(|| "Last.fm response missing session object.".to_owned())?;
        let sk = session
            .get("key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Last.fm session missing key.".to_owned())?
            .to_owned();
        let username = session
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Last.fm User")
            .to_owned();

        let sk_save = sk.clone();
        let user_save = username.clone();
        tokio::task::spawn_blocking(move || {
            write_keyring_secret(KEY_LASTFM_SESSION, &sk_save)?;
            write_keyring_secret(KEY_LASTFM_USERNAME, &user_save)
        })
        .await
        .map_err(|e| e.to_string())??;

        {
            let mut sec = self.secrets.lock();
            sec.lastfm_session_key = Some(sk);
            sec.lastfm_username = Some(username.clone());
        }
        *self.pending_lastfm.lock() = None;
        *self.last_error.lock() = None;
        self.publish_status();
        Ok(username)
    }

    pub async fn disconnect_lastfm(&self) -> Result<(), String> {
        tokio::task::spawn_blocking(|| {
            let sess_res = delete_keyring_secret(KEY_LASTFM_SESSION);
            let user_res = delete_keyring_secret(KEY_LASTFM_USERNAME);
            sess_res.and(user_res)
        })
        .await
        .map_err(|e| e.to_string())??;

        {
            let mut sec = self.secrets.lock();
            sec.lastfm_session_key = None;
            sec.lastfm_username = None;
        }
        *self.pending_lastfm.lock() = None;
        self.publish_status();
        Ok(())
    }

    pub async fn on_playback_snapshot(&self, snap: &PlaybackSnapshot) {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let actions = self
            .tracker
            .lock()
            .on_snapshot(snap, Instant::now(), now_unix);
        if actions.is_empty() {
            return;
        }

        let _guard = self.submit_lock.lock().await;
        let (cfg, sec) = (self.config.lock().clone(), self.secrets.lock().clone());

        for action in actions {
            match action {
                ScrobbleAction::NowPlaying(track) => {
                    if cfg.listenbrainz_enabled
                        && let Some(ref token) = sec.listenbrainz_token
                        && let Err(err) = self
                            .submit_listenbrainz(token, "playing_now", &track, now_unix)
                            .await
                    {
                        log::debug!("ListenBrainz now-playing failed: {err}");
                    }
                    if cfg.lastfm_enabled
                        && !cfg.lastfm_api_key.is_empty()
                        && let (Some(secret), Some(sk)) = (
                            sec.lastfm_api_secret.as_deref(),
                            sec.lastfm_session_key.as_deref(),
                        )
                        && let Err(err) = self
                            .submit_lastfm_now_playing(&cfg.lastfm_api_key, secret, sk, &track)
                            .await
                    {
                        log::debug!("Last.fm now-playing failed: {err}");
                    }
                }
                ScrobbleAction::Scrobble {
                    track,
                    started_unix,
                } => {
                    let mut any_error: Option<String> = None;
                    let mut any_ok = false;

                    if cfg.listenbrainz_enabled
                        && let Some(ref token) = sec.listenbrainz_token
                    {
                        match self
                            .submit_listenbrainz(token, "single", &track, started_unix)
                            .await
                        {
                            Ok(()) => any_ok = true,
                            Err(err) => {
                                any_error = Some(err);
                                self.enqueue_retry(PendingScrobble {
                                    target: PendingTarget::ListenBrainz,
                                    track: track.clone(),
                                    started_unix,
                                    attempts: 1,
                                });
                            }
                        }
                    }

                    if cfg.lastfm_enabled
                        && !cfg.lastfm_api_key.is_empty()
                        && let (Some(secret), Some(sk)) = (
                            sec.lastfm_api_secret.as_deref(),
                            sec.lastfm_session_key.as_deref(),
                        )
                    {
                        match self
                            .submit_lastfm_scrobble(
                                &cfg.lastfm_api_key,
                                secret,
                                sk,
                                &track,
                                started_unix,
                            )
                            .await
                        {
                            Ok(()) => any_ok = true,
                            Err(err) => {
                                any_error = Some(err);
                                self.enqueue_retry(PendingScrobble {
                                    target: PendingTarget::LastFm,
                                    track: track.clone(),
                                    started_unix,
                                    attempts: 1,
                                });
                            }
                        }
                    }

                    if any_ok {
                        let mut total = self.total_scrobbled.lock();
                        *total = total.saturating_add(1);
                        *self.last_scrobbled_track.lock() =
                            Some(format!("{} — {}", track.artist_line(), track.name));
                    }
                    *self.last_error.lock() = any_error;
                    self.publish_status();
                }
            }
        }
    }

    pub async fn flush_retries(&self) {
        let count = self.retry_queue.lock().len();
        if count == 0 {
            return;
        }
        let _guard = self.submit_lock.lock().await;
        let (cfg, sec) = (self.config.lock().clone(), self.secrets.lock().clone());

        let mut remaining = VecDeque::new();
        let batch: Vec<PendingScrobble> = self.retry_queue.lock().drain(..).collect();
        for mut item in batch {
            let res = match item.target {
                PendingTarget::ListenBrainz => {
                    if !cfg.listenbrainz_enabled {
                        continue;
                    }
                    let Some(ref token) = sec.listenbrainz_token else {
                        continue;
                    };
                    self.submit_listenbrainz(token, "single", &item.track, item.started_unix)
                        .await
                }
                PendingTarget::LastFm => {
                    if !cfg.lastfm_enabled || cfg.lastfm_api_key.is_empty() {
                        continue;
                    }
                    let (Some(secret), Some(sk)) = (
                        sec.lastfm_api_secret.as_deref(),
                        sec.lastfm_session_key.as_deref(),
                    ) else {
                        continue;
                    };
                    self.submit_lastfm_scrobble(
                        &cfg.lastfm_api_key,
                        secret,
                        sk,
                        &item.track,
                        item.started_unix,
                    )
                    .await
                }
            };
            match res {
                Ok(()) => {
                    let mut total = self.total_scrobbled.lock();
                    *total = total.saturating_add(1);
                    *self.last_scrobbled_track.lock() = Some(format!(
                        "{} — {}",
                        item.track.artist_line(),
                        item.track.name
                    ));
                    *self.last_error.lock() = None;
                }
                Err(err) => {
                    *self.last_error.lock() = Some(err);
                    item.attempts = item.attempts.saturating_add(1);
                    if item.attempts < 5 {
                        remaining.push_back(item);
                    }
                }
            }
        }
        {
            let mut q = self.retry_queue.lock();
            for item in remaining {
                if q.len() >= MAX_RETRY_QUEUE {
                    q.pop_front();
                }
                q.push_back(item);
            }
        }
        self.publish_status();
    }

    fn enqueue_retry(&self, item: PendingScrobble) {
        let mut q = self.retry_queue.lock();
        if q.len() >= MAX_RETRY_QUEUE {
            q.pop_front();
        }
        q.push_back(item);
    }

    async fn submit_listenbrainz(
        &self,
        token: &str,
        listen_type: &str,
        track: &TrackRef,
        started_unix: u64,
    ) -> Result<(), String> {
        let body = build_listenbrainz_payload(listen_type, track, started_unix);
        let resp = self
            .http
            .post(LISTENBRAINZ_SUBMIT_URL)
            .header("Authorization", format!("Token {token}"))
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("ListenBrainz request failed: {e}"))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            Err(format!("ListenBrainz HTTP {status}: {text}"))
        }
    }

    async fn submit_lastfm_now_playing(
        &self,
        api_key: &str,
        api_secret: &str,
        sk: &str,
        track: &TrackRef,
    ) -> Result<(), String> {
        // Last.fm files "A, B" as a separate artist, so only the main artist is sent.
        let artist = track.artists.first().cloned().unwrap_or_default();
        let dur_secs = (track.duration_ms / 1000).to_string();
        let mut pairs: Vec<(&str, &str)> = vec![
            ("api_key", api_key),
            ("artist", artist.as_str()),
            ("duration", dur_secs.as_str()),
            ("method", "track.updateNowPlaying"),
            ("sk", sk),
            ("track", track.name.as_str()),
        ];
        if !track.album_name.trim().is_empty() {
            pairs.push(("album", track.album_name.as_str()));
        }
        let sig = lastfm_api_sig(&pairs, api_secret);
        let mut form = pairs;
        form.push(("api_sig", sig.as_str()));
        form.push(("format", "json"));

        let resp = self
            .http
            .post(LASTFM_API_URL)
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Last.fm now-playing failed: {e}"))?;
        let status = resp.status();
        let json: serde_json::Value = resp.json().await.unwrap_or_default();
        if status.is_success() && json.get("error").is_none() {
            Ok(())
        } else {
            let msg = json
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("unknown error");
            Err(format!("Last.fm now-playing error ({status}): {msg}"))
        }
    }

    async fn submit_lastfm_scrobble(
        &self,
        api_key: &str,
        api_secret: &str,
        sk: &str,
        track: &TrackRef,
        started_unix: u64,
    ) -> Result<(), String> {
        // Last.fm files "A, B" as a separate artist, so only the main artist is sent.
        let artist = track.artists.first().cloned().unwrap_or_default();
        let ts_str = started_unix.to_string();
        let dur_secs = (track.duration_ms / 1000).to_string();
        let mut pairs: Vec<(&str, &str)> = vec![
            ("api_key", api_key),
            ("artist", artist.as_str()),
            ("duration", dur_secs.as_str()),
            ("method", "track.scrobble"),
            ("sk", sk),
            ("timestamp", ts_str.as_str()),
            ("track", track.name.as_str()),
        ];
        if !track.album_name.trim().is_empty() {
            pairs.push(("album", track.album_name.as_str()));
        }
        let sig = lastfm_api_sig(&pairs, api_secret);
        let mut form = pairs;
        form.push(("api_sig", sig.as_str()));
        form.push(("format", "json"));

        let resp = self
            .http
            .post(LASTFM_API_URL)
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Last.fm scrobble failed: {e}"))?;
        let status = resp.status();
        let json: serde_json::Value = resp.json().await.unwrap_or_default();
        if status.is_success() && json.get("error").is_none() {
            Ok(())
        } else {
            let msg = json
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("unknown error");
            Err(format!("Last.fm scrobble error ({status}): {msg}"))
        }
    }

    fn publish_status(&self) {
        let cfg = self.config.lock().clone();
        let sec = self.secrets.lock().clone();
        let pending_lastfm_url = self
            .pending_lastfm
            .lock()
            .as_ref()
            .map(|(_, url)| url.clone());
        let next = ScrobbleStatus {
            listenbrainz_enabled: cfg.listenbrainz_enabled,
            listenbrainz_configured: sec.listenbrainz_token.is_some(),
            lastfm_enabled: cfg.lastfm_enabled,
            lastfm_connected: sec.lastfm_session_key.is_some(),
            lastfm_username: sec.lastfm_username,
            lastfm_has_api_secret: sec.lastfm_api_secret.is_some(),
            lastfm_auth_pending: pending_lastfm_url.is_some(),
            lastfm_auth_url: pending_lastfm_url,
            pending_retries: self.retry_queue.lock().len(),
            total_scrobbled: *self.total_scrobbled.lock(),
            last_scrobbled_track: self.last_scrobbled_track.lock().clone(),
            last_error: self.last_error.lock().clone(),
        };
        self.status_tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
    }
}

pub(crate) fn build_lastfm_auth_url(api_key: &str, token: &str) -> Result<String, String> {
    url::Url::parse_with_params(
        "https://www.last.fm/api/auth/",
        &[("api_key", api_key), ("token", token)],
    )
    .map(|u| u.to_string())
    .map_err(|e| format!("failed to construct Last.fm auth URL: {e}"))
}

fn read_keyring_secret(account: &str) -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, account).ok()?;
    match entry.get_password() {
        Ok(val) if !val.trim().is_empty() => Some(val),
        Ok(_) | Err(keyring::Error::NoEntry) => None,
        Err(err) => {
            log::debug!("keyring read failed for {account}: {err}");
            None
        }
    }
}

fn write_keyring_secret(account: &str, secret: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, account)
        .map_err(|e| format!("keyring entry error: {e}"))?;
    entry
        .set_password(secret)
        .map_err(|e| format!("failed to write credential to OS store: {e}"))
}

fn delete_keyring_secret(account: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, account)
        .map_err(|e| format!("keyring entry error: {e}"))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(format!("failed to delete credential from OS store: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(uri: &str, name: &str, duration_ms: u32) -> TrackRef {
        TrackRef {
            id: uri.to_owned(),
            uri: uri.to_owned(),
            name: name.to_owned(),
            artists: vec!["Linkin Park".to_owned()],
            album_name: "LIVING THINGS".to_owned(),
            duration_ms,
            ..TrackRef::default()
        }
    }

    fn playing_snap(track: Option<TrackRef>, status: PlaybackStatus) -> PlaybackSnapshot {
        PlaybackSnapshot {
            status,
            current_track: track,
            ..PlaybackSnapshot::default()
        }
    }

    #[test]
    fn md5_matches_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"a"), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
        assert_eq!(
            md5_hex(b"abcdefghijklmnopqrstuvwxyz"),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
    }

    #[test]
    fn lastfm_api_sig_sorts_keys_excludes_format_and_hashes() {
        let params = [
            ("track", "Numb"),
            ("format", "json"),
            ("api_key", "k123"),
            ("method", "track.scrobble"),
            ("artist", "Linkin Park"),
        ];
        // Expected canonical string:
        // "api_keyk123artistLinkin Parkmethodtrack.scrobbletrackNumbmy_secret"
        let expected =
            md5_hex(b"api_keyk123artistLinkin Parkmethodtrack.scrobbletrackNumbmy_secret");
        assert_eq!(lastfm_api_sig(&params, "my_secret"), expected);
    }

    #[test]
    fn scrobble_tracker_respects_duration_pause_cap_and_4min_threshold() {
        let mut tracker = ScrobbleTracker::default();
        let t0 = Instant::now();

        // Short track (<30s) is never now-playing or scrobbled.
        let short = sample_track("spotify:track:short", "Interlude", 25_000);
        let actions = tracker.on_snapshot(
            &playing_snap(Some(short), PlaybackStatus::Playing),
            t0,
            1000,
        );
        assert!(actions.is_empty());

        // 10-minute track (600s) has threshold capped at 240s, with tick gap capped at 10s.
        let long = sample_track("spotify:track:long", "Epic", 600_000);
        let a1 = tracker.on_snapshot(
            &playing_snap(Some(long.clone()), PlaybackStatus::Playing),
            t0,
            2000,
        );
        assert_eq!(a1.len(), 1);
        assert!(matches!(a1[0], ScrobbleAction::NowPlaying(_)));

        // Big jump (500s at once) only credits 10s!
        let a2 = tracker.on_snapshot(
            &playing_snap(Some(long.clone()), PlaybackStatus::Playing),
            t0 + Duration::from_secs(500),
            2500,
        );
        assert!(a2.is_empty());

        // Pausing resets tick timer without counting paused wall time.
        let _ = tracker.on_snapshot(
            &playing_snap(Some(long.clone()), PlaybackStatus::Paused),
            t0 + Duration::from_secs(600),
            2600,
        );

        // Resume + advance in 10s steps until 240s threshold is met -> 1 single scrobble.
        let mut cur = t0 + Duration::from_secs(600);
        let mut scrobbles = 0;
        let _ = tracker.on_snapshot(
            &playing_snap(Some(long.clone()), PlaybackStatus::Playing),
            cur,
            2600,
        );
        for step in 1..=25 {
            cur += Duration::from_secs(10);
            let out = tracker.on_snapshot(
                &playing_snap(Some(long.clone()), PlaybackStatus::Playing),
                cur,
                2600 + step * 10,
            );
            for act in out {
                if matches!(act, ScrobbleAction::Scrobble { .. }) {
                    scrobbles += 1;
                }
            }
        }
        assert_eq!(scrobbles, 1);
    }

    #[test]
    fn listenbrainz_payload_formats_playing_now_and_single_cleanly() {
        let track = sample_track("spotify:track:abc123", "CASTLE OF GLASS", 205_000);
        let np = build_listenbrainz_payload("playing_now", &track, 1_700_000_000);
        assert_eq!(np["listen_type"], "playing_now");
        assert!(np["payload"][0].get("listened_at").is_none());
        assert_eq!(
            np["payload"][0]["track_metadata"]["track_name"],
            "CASTLE OF GLASS"
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["additional_info"]["spotify_id"],
            "https://open.spotify.com/track/abc123"
        );

        let single = build_listenbrainz_payload("single", &track, 1_700_000_000);
        assert_eq!(single["listen_type"], "single");
        assert_eq!(single["payload"][0]["listened_at"], 1_700_000_000);
    }

    #[test]
    fn cancel_lastfm_auth_clears_pending_token_and_url() {
        let mgr = ScrobbleManager::new(false, true, "k123".to_owned());
        *mgr.pending_lastfm.lock() = Some((
            "tok123".to_owned(),
            "https://www.last.fm/api/auth/?api_key=k123&token=tok123".to_owned(),
        ));
        *mgr.last_error.lock() = Some("transient failure".to_owned());
        mgr.publish_status();

        let before = mgr.status();
        assert!(before.lastfm_auth_pending);
        assert_eq!(
            before.lastfm_auth_url.as_deref(),
            Some("https://www.last.fm/api/auth/?api_key=k123&token=tok123")
        );
        assert!(before.last_error.is_some());

        mgr.cancel_lastfm_auth();
        let after = mgr.status();
        assert!(!after.lastfm_auth_pending);
        assert!(after.lastfm_auth_url.is_none());
        assert!(after.last_error.is_none());
    }

    #[test]
    fn build_lastfm_auth_url_encodes_query_params() {
        let built =
            build_lastfm_auth_url("key&evil=1", "tok with space+plus").expect("valid encoded URL");
        let parsed = url::Url::parse(&built).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("www.last.fm"));
        assert_eq!(parsed.path(), "/api/auth/");
        let pairs: std::collections::HashMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(pairs.get("api_key").map(String::as_str), Some("key&evil=1"));
        assert_eq!(
            pairs.get("token").map(String::as_str),
            Some("tok with space+plus")
        );
    }

    #[test]
    fn updating_lastfm_api_key_clears_pending_auth() {
        let mgr = ScrobbleManager::new(false, true, "k_orig".to_owned());
        *mgr.pending_lastfm.lock() = Some((
            "tok123".to_owned(),
            "https://www.last.fm/api/auth/?api_key=k_orig&token=tok123".to_owned(),
        ));
        mgr.publish_status();
        assert!(mgr.status().lastfm_auth_pending);

        // Unchanged API key preserves pending authorization.
        mgr.update_config(false, true, "  k_orig  ".to_owned());
        assert!(mgr.status().lastfm_auth_pending);

        // Changed API key clears stale pending authorization.
        mgr.update_config(false, true, "k_new".to_owned());
        assert!(!mgr.status().lastfm_auth_pending);
        assert!(mgr.status().lastfm_auth_url.is_none());
    }
    #[test]
    fn resumed_and_repeated_tracks_get_their_own_correct_scrobble() {
        let mut tracker = ScrobbleTracker::default();
        let t0 = Instant::now();
        let mut snap = PlaybackSnapshot {
            status: PlaybackStatus::Paused,
            current_track: Some(sample_track("spotify:track:r1", "Loop", 40_000)),
            ..PlaybackSnapshot::default()
        };
        // Loaded paused at 1000, but resumed only at 9000.
        assert!(tracker.on_snapshot(&snap, t0, 1_000).is_empty());
        snap.status = PlaybackStatus::Playing;

        let mut started = Vec::new();
        for step in 0..=18_u64 {
            // 40 s track on Repeat One, observed every 5 s.
            snap.position.position_ms = ((step * 5_000) % 40_000) as u32;
            let now = t0 + std::time::Duration::from_secs(step * 5);
            for action in tracker.on_snapshot(&snap, now, 9_000 + step * 5) {
                if let ScrobbleAction::Scrobble { started_unix, .. } = action {
                    started.push(started_unix);
                }
            }
        }
        assert_eq!(started, vec![9_000, 9_040]);
    }
}
