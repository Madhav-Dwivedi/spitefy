//! Last.fm and ListenBrainz scrobbling with Windows Credential Manager storage (MIT).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::Sender;
use parking_lot::Mutex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use spite_engine::types::Track;
use tokio::runtime::Handle;

const VAULT_SERVICE: &str = "SpiteFy.Scrobble";
const LB_VAULT_USER: &str = "listenbrainz-token";
const LASTFM_VAULT_USER: &str = "lastfm-config";

#[derive(Clone, Debug, Default)]
pub struct ScrobbleStatus {
    pub lb_connected: bool,
    pub lb_username: String,
    pub lastfm_connected: bool,
    pub lastfm_username: String,
    pub lastfm_pending_auth: bool,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScrobbleTrack {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub started_at_unix: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScrobbleEvent {
    NowPlaying(ScrobbleTrack),
    Scrobble(ScrobbleTrack),
}

struct ActiveScrobble {
    track: ScrobbleTrack,
    accumulated_ms: u64,
    last_tick: Instant,
    was_playing: bool,
    now_playing_sent: bool,
    scrobbled: bool,
}

#[derive(Default)]
pub struct ScrobbleTracker {
    active: Option<ActiveScrobble>,
}

impl ScrobbleTracker {
    pub fn update(
        &mut self,
        track: Option<&Track>,
        playing: bool,
        now: Instant,
        unix_now: u64,
    ) -> Vec<ScrobbleEvent> {
        let mut events = Vec::new();
        let Some(track) = track else {
            self.active = None;
            return events;
        };
        if track.uri.is_empty() || track.name.trim().is_empty() {
            return events;
        }

        let switched = self
            .active
            .as_ref()
            .is_none_or(|a| a.track.uri != track.uri);
        if switched {
            let artist = track
                .artist_names
                .first()
                .cloned()
                .unwrap_or_else(|| "Unknown Artist".to_owned());
            self.active = Some(ActiveScrobble {
                track: ScrobbleTrack {
                    uri: track.uri.clone(),
                    title: track.name.clone(),
                    artist,
                    album: track.album_name.clone(),
                    duration_ms: track.duration_ms,
                    started_at_unix: unix_now,
                },
                accumulated_ms: 0,
                last_tick: now,
                was_playing: playing,
                now_playing_sent: false,
                scrobbled: false,
            });
        }

        let Some(active) = self.active.as_mut() else {
            return events;
        };

        if active.was_playing {
            let delta = now.saturating_duration_since(active.last_tick).as_millis() as u64;
            active.accumulated_ms = active.accumulated_ms.saturating_add(delta.min(5_000));
        }
        active.last_tick = now;
        active.was_playing = playing;

        if playing && !active.now_playing_sent {
            active.now_playing_sent = true;
            events.push(ScrobbleEvent::NowPlaying(active.track.clone()));
        }

        if !active.scrobbled && active.track.duration_ms >= 30_000 {
            let threshold_ms = u64::from((active.track.duration_ms / 2).min(240_000));
            if active.accumulated_ms >= threshold_ms {
                active.scrobbled = true;
                events.push(ScrobbleEvent::Scrobble(active.track.clone()));
            }
        }

        events
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct LastFmConfig {
    api_key: String,
    api_secret: String,
    session_key: String,
    username: String,
}

#[derive(Clone, Default)]
struct PendingLastFmAuth {
    api_key: String,
    api_secret: String,
    token: String,
}

pub struct ScrobbleManager {
    http: Client,
    runtime: Handle,
    tracker: ScrobbleTracker,
    status: Arc<Mutex<ScrobbleStatus>>,
    lb_token: Arc<Mutex<Option<String>>>,
    lastfm_cfg: Arc<Mutex<Option<LastFmConfig>>>,
    pending_lfm: Arc<Mutex<Option<PendingLastFmAuth>>>,
    toast_tx: Sender<(String, bool)>,
    ctx: egui::Context,
}

impl ScrobbleManager {
    pub fn start(
        runtime: Handle,
        toast_tx: Sender<(String, bool)>,
        ctx: egui::Context,
    ) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("spite-fy/0.1.0")
            .build()
            .unwrap_or_else(|_| Client::new());

        let status = Arc::new(Mutex::new(ScrobbleStatus::default()));
        let lb_token = Arc::new(Mutex::new(None));
        let lastfm_cfg = Arc::new(Mutex::new(None));
        let pending_lfm = Arc::new(Mutex::new(None));

        let status_init = Arc::clone(&status);
        let lb_slot = Arc::clone(&lb_token);
        let lfm_slot = Arc::clone(&lastfm_cfg);
        let ctx_init = ctx.clone();
        runtime.spawn_blocking(move || {
            let saved_lb = read_vault(LB_VAULT_USER);
            let saved_lfm = read_vault(LASTFM_VAULT_USER)
                .and_then(|s| serde_json::from_str::<LastFmConfig>(&s).ok());
            {
                let mut st = status_init.lock();
                if let Some(tok) = saved_lb {
                    st.lb_connected = !tok.is_empty();
                    *lb_slot.lock() = Some(tok);
                }
                if let Some(cfg) = saved_lfm {
                    st.lastfm_connected = !cfg.session_key.is_empty();
                    st.lastfm_username = cfg.username.clone();
                    *lfm_slot.lock() = Some(cfg);
                }
            }
            ctx_init.request_repaint();
        });

        Self {
            http,
            runtime,
            tracker: ScrobbleTracker::default(),
            status,
            lb_token,
            lastfm_cfg,
            pending_lfm,
            toast_tx,
            ctx,
        }
    }

    pub fn status(&self) -> ScrobbleStatus {
        self.status.lock().clone()
    }

    pub fn save_listenbrainz_token(&self, raw_token: String) {
        let token = raw_token.trim().to_owned();
        if token.is_empty() {
            let _ = self
                .toast_tx
                .send(("Paste a ListenBrainz user token first".to_owned(), true));
            return;
        }
        self.status.lock().busy = true;
        let http = self.http.clone();
        let status = Arc::clone(&self.status);
        let lb_slot = Arc::clone(&self.lb_token);
        let toast_tx = self.toast_tx.clone();
        let ctx = self.ctx.clone();

        self.runtime.spawn(async move {
            let res: Result<String, String> = async {
                let resp = http
                    .get("https://api.listenbrainz.org/1/validate-token")
                    .header("Authorization", format!("Token {token}"))
                    .send()
                    .await
                    .map_err(|e| format!("ListenBrainz unreachable: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("ListenBrainz rejected token (HTTP {})", resp.status()));
                }
                let json: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|_| "ListenBrainz returned invalid response".to_owned())?;
                if !json["valid"].as_bool().unwrap_or(false) {
                    return Err("ListenBrainz token is invalid".to_owned());
                }
                let username = json["user_name"]
                    .as_str()
                    .unwrap_or("Connected")
                    .to_owned();
                let tok_save = token.clone();
                tokio::task::spawn_blocking(move || write_vault(LB_VAULT_USER, &tok_save))
                    .await
                    .map_err(|_| "Credential store task failed".to_owned())??;
                *lb_slot.lock() = Some(token);
                Ok(username)
            }
            .await;

            {
                let mut st = status.lock();
                st.busy = false;
                match &res {
                    Ok(user) => {
                        st.lb_connected = true;
                        st.lb_username = user.clone();
                    }
                    Err(_) => {}
                }
            }
            match res {
                Ok(user) => {
                    let _ = toast_tx.send((format!("Connected ListenBrainz as {user}"), false));
                }
                Err(err) => {
                    let _ = toast_tx.send((err, true));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn clear_listenbrainz_token(&self) {
        *self.lb_token.lock() = None;
        {
            let mut st = self.status.lock();
            st.lb_connected = false;
            st.lb_username.clear();
        }
        let toast_tx = self.toast_tx.clone();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            let _ = tokio::task::spawn_blocking(|| delete_vault(LB_VAULT_USER)).await;
            let _ = toast_tx.send(("Disconnected ListenBrainz".to_owned(), false));
            ctx.request_repaint();
        });
    }

    pub fn start_lastfm_auth(&self, api_key: String, api_secret: String) {
        let key = api_key.trim().to_owned();
        let secret = api_secret.trim().to_owned();
        if key.is_empty() || secret.is_empty() {
            let _ = self.toast_tx.send((
                "Enter both Last.fm API Key and Shared Secret".to_owned(),
                true,
            ));
            return;
        }
        self.status.lock().busy = true;
        let http = self.http.clone();
        let status = Arc::clone(&self.status);
        let pending = Arc::clone(&self.pending_lfm);
        let toast_tx = self.toast_tx.clone();
        let ctx = self.ctx.clone();

        self.runtime.spawn(async move {
            let res: Result<String, String> = async {
                let sig = lastfm_api_sig(
                    &[("api_key", &key), ("method", "auth.getToken")],
                    &secret,
                );
                let resp = http
                    .get("https://ws.audioscrobbler.com/2.0/")
                    .query(&[
                        ("method", "auth.getToken"),
                        ("api_key", key.as_str()),
                        ("api_sig", sig.as_str()),
                        ("format", "json"),
                    ])
                    .send()
                    .await
                    .map_err(|e| format!("Last.fm unreachable: {e}"))?;
                let json: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|_| "Last.fm returned invalid token response".to_owned())?;
                if let Some(msg) = json["message"].as_str() {
                    return Err(format!("Last.fm error: {msg}"));
                }
                let token = json["token"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "Last.fm did not return an auth token".to_owned())?
                    .to_owned();
                let auth_url = format!(
                    "https://www.last.fm/api/auth/?api_key={key}&token={token}"
                );
                *pending.lock() = Some(PendingLastFmAuth {
                    api_key: key,
                    api_secret: secret,
                    token,
                });
                open::that(&auth_url).map_err(|e| format!("Could not open browser: {e}"))?;
                Ok("Authorize spite-fy in your browser, then click Complete sign-in".to_owned())
            }
            .await;

            {
                let mut st = status.lock();
                st.busy = false;
                st.lastfm_pending_auth = pending.lock().is_some();
            }
            match res {
                Ok(msg) => {
                    let _ = toast_tx.send((msg, false));
                }
                Err(err) => {
                    let _ = toast_tx.send((err, true));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn complete_lastfm_auth(&self) {
        let Some(pend) = self.pending_lfm.lock().clone() else {
            let _ = self
                .toast_tx
                .send(("Start Last.fm authorization first".to_owned(), true));
            return;
        };
        self.status.lock().busy = true;
        let http = self.http.clone();
        let status = Arc::clone(&self.status);
        let cfg_slot = Arc::clone(&self.lastfm_cfg);
        let pending_slot = Arc::clone(&self.pending_lfm);
        let toast_tx = self.toast_tx.clone();
        let ctx = self.ctx.clone();

        self.runtime.spawn(async move {
            let res: Result<String, String> = async {
                let sig = lastfm_api_sig(
                    &[
                        ("api_key", &pend.api_key),
                        ("method", "auth.getSession"),
                        ("token", &pend.token),
                    ],
                    &pend.api_secret,
                );
                let resp = http
                    .get("https://ws.audioscrobbler.com/2.0/")
                    .query(&[
                        ("method", "auth.getSession"),
                        ("api_key", pend.api_key.as_str()),
                        ("token", pend.token.as_str()),
                        ("api_sig", sig.as_str()),
                        ("format", "json"),
                    ])
                    .send()
                    .await
                    .map_err(|e| format!("Last.fm unreachable: {e}"))?;
                let json: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|_| "Last.fm returned invalid session response".to_owned())?;
                if let Some(msg) = json["message"].as_str() {
                    return Err(format!("Last.fm error: {msg}"));
                }
                let session_key = json["session"]["key"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "Last.fm authorization was not completed yet".to_owned())?
                    .to_owned();
                let username = json["session"]["name"]
                    .as_str()
                    .unwrap_or("Last.fm")
                    .to_owned();

                let cfg = LastFmConfig {
                    api_key: pend.api_key,
                    api_secret: pend.api_secret,
                    session_key,
                    username: username.clone(),
                };
                let serialized = serde_json::to_string(&cfg)
                    .map_err(|_| "could not serialize Last.fm session".to_owned())?;
                tokio::task::spawn_blocking(move || write_vault(LASTFM_VAULT_USER, &serialized))
                    .await
                    .map_err(|_| "Credential store task failed".to_owned())??;
                *cfg_slot.lock() = Some(cfg);
                *pending_slot.lock() = None;
                Ok(username)
            }
            .await;

            {
                let mut st = status.lock();
                st.busy = false;
                st.lastfm_pending_auth = pending_slot.lock().is_some();
                if let Ok(user) = &res {
                    st.lastfm_connected = true;
                    st.lastfm_username = user.clone();
                }
            }
            match res {
                Ok(user) => {
                    let _ = toast_tx.send((format!("Connected Last.fm as {user}"), false));
                }
                Err(err) => {
                    let _ = toast_tx.send((err, true));
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn disconnect_lastfm(&self) {
        *self.lastfm_cfg.lock() = None;
        *self.pending_lfm.lock() = None;
        {
            let mut st = self.status.lock();
            st.lastfm_connected = false;
            st.lastfm_username.clear();
            st.lastfm_pending_auth = false;
        }
        let toast_tx = self.toast_tx.clone();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            let _ = tokio::task::spawn_blocking(|| delete_vault(LASTFM_VAULT_USER)).await;
            let _ = toast_tx.send(("Disconnected Last.fm".to_owned(), false));
            ctx.request_repaint();
        });
    }

    pub fn tick(
        &mut self,
        lb_enabled: bool,
        lfm_enabled: bool,
        track: Option<&Track>,
        playing: bool,
    ) {
        let now = Instant::now();
        let unix_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let events = self.tracker.update(track, playing, now, unix_now);
        if events.is_empty() || (!lb_enabled && !lfm_enabled) {
            return;
        }

        let lb_tok = lb_enabled
            .then(|| self.lb_token.lock().clone())
            .flatten();
        let lfm_cfg = lfm_enabled
            .then(|| self.lastfm_cfg.lock().clone())
            .flatten();

        if lb_tok.is_none() && lfm_cfg.is_none() {
            return;
        }

        let http = self.http.clone();
        self.runtime.spawn(async move {
            for ev in events {
                if let Some(tok) = &lb_tok {
                    submit_listenbrainz(&http, tok, &ev).await;
                }
                if let Some(cfg) = &lfm_cfg {
                    submit_lastfm(&http, cfg, &ev).await;
                }
            }
        });
    }
}

async fn submit_listenbrainz(http: &Client, token: &str, event: &ScrobbleEvent) {
    let (listen_type, t, include_ts) = match event {
        ScrobbleEvent::NowPlaying(t) => ("playing_now", t, false),
        ScrobbleEvent::Scrobble(t) => ("single", t, true),
    };

    let mut meta = serde_json::Map::new();
    meta.insert("artist_name".to_owned(), json!(t.artist));
    meta.insert("track_name".to_owned(), json!(t.title));
    if !t.album.is_empty() {
        meta.insert("release_name".to_owned(), json!(t.album));
    }
    if t.duration_ms > 0 {
        meta.insert(
            "additional_info".to_owned(),
            json!({
                "duration_ms": t.duration_ms,
                "media_player": "spite-fy",
            }),
        );
    }

    let mut listen = serde_json::Map::new();
    if include_ts {
        listen.insert("listened_at".to_owned(), json!(t.started_at_unix));
    }
    listen.insert("track_metadata".to_owned(), serde_json::Value::Object(meta));

    let body = json!({
        "listen_type": listen_type,
        "payload": [serde_json::Value::Object(listen)],
    });

    if let Err(err) = http
        .post("https://api.listenbrainz.org/1/submit-listens")
        .header("Authorization", format!("Token {token}"))
        .json(&body)
        .send()
        .await
    {
        log::debug!("ListenBrainz submit failed: {err}");
    }
}

async fn submit_lastfm(http: &Client, cfg: &LastFmConfig, event: &ScrobbleEvent) {
    match event {
        ScrobbleEvent::NowPlaying(t) => {
            let dur_secs = (t.duration_ms / 1000).to_string();
            let mut params = vec![
                ("api_key", cfg.api_key.as_str()),
                ("artist", t.artist.as_str()),
                ("method", "track.updateNowPlaying"),
                ("sk", cfg.session_key.as_str()),
                ("track", t.title.as_str()),
            ];
            if !t.album.is_empty() {
                params.push(("album", t.album.as_str()));
            }
            if t.duration_ms > 0 {
                params.push(("duration", dur_secs.as_str()));
            }
            let sig = lastfm_api_sig(&params, &cfg.api_secret);
            params.push(("api_sig", sig.as_str()));
            params.push(("format", "json"));
            let _ = http
                .post("https://ws.audioscrobbler.com/2.0/")
                .form(&params)
                .send()
                .await;
        }
        ScrobbleEvent::Scrobble(t) => {
            let ts = t.started_at_unix.to_string();
            let dur_secs = (t.duration_ms / 1000).to_string();
            let mut params = vec![
                ("api_key", cfg.api_key.as_str()),
                ("artist", t.artist.as_str()),
                ("method", "track.scrobble"),
                ("sk", cfg.session_key.as_str()),
                ("timestamp", ts.as_str()),
                ("track", t.title.as_str()),
            ];
            if !t.album.is_empty() {
                params.push(("album", t.album.as_str()));
            }
            if t.duration_ms > 0 {
                params.push(("duration", dur_secs.as_str()));
            }
            let sig = lastfm_api_sig(&params, &cfg.api_secret);
            params.push(("api_sig", sig.as_str()));
            params.push(("format", "json"));
            let _ = http
                .post("https://ws.audioscrobbler.com/2.0/")
                .form(&params)
                .send()
                .await;
        }
    }
}

fn vault_entry(user: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(VAULT_SERVICE, user)
        .map_err(|_| "native credential store unavailable".to_owned())
}

fn read_vault(user: &str) -> Option<String> {
    vault_entry(user).ok()?.get_password().ok()
}

fn write_vault(user: &str, value: &str) -> Result<(), String> {
    vault_entry(user)?
        .set_password(value)
        .map_err(|_| "could not save credential in Windows Credential Manager".to_owned())
}

fn delete_vault(user: &str) {
    if let Ok(entry) = vault_entry(user) {
        let _ = entry.delete_credential();
    }
}

pub fn lastfm_api_sig(params: &[(&str, &str)], secret: &str) -> String {
    let mut sorted: Vec<(&str, &str)> = params
        .iter()
        .copied()
        .filter(|(k, _)| *k != "format" && *k != "callback")
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));

    let mut raw = String::new();
    for (k, v) in sorted {
        raw.push_str(k);
        raw.push_str(v);
    }
    raw.push_str(secret);
    md5_hex(raw.as_bytes())
}

/// Pure-Rust RFC 1321 MD5 digest encoded as lowercase hex (zero extra dependencies).
pub fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0_u32; 16];
        for (idx, word) in chunk.chunks_exact(4).enumerate() {
            m[idx] = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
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

    let mut hex = String::with_capacity(32);
    for w in [a0, b0, c0, d0] {
        for byte in w.to_le_bytes() {
            hex.push_str(&format!("{byte:02x}"));
        }
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(uri: &str, duration_ms: u32) -> Track {
        Track {
            uri: uri.to_owned(),
            name: "Song".to_owned(),
            artist_names: vec!["Artist".to_owned()],
            album_name: "Album".to_owned(),
            duration_ms,
            ..Track::default()
        }
    }

    #[test]
    fn md5_matches_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn lastfm_signature_sorts_params_and_ignores_format() {
        let sig = lastfm_api_sig(
            &[
                ("format", "json"),
                ("track", "Song"),
                ("artist", "Artist"),
                ("api_key", "KEY123"),
            ],
            "SECRET",
        );
        assert_eq!(sig, md5_hex(b"api_keyKEY123artistArtisttrackSongSECRET"));
    }

    #[test]
    fn scrobble_tracker_enforces_duration_threshold_and_pause_exclusion() {
        let t0 = Instant::now();
        let mut tracker = ScrobbleTracker::default();

        // Short track (<30s) emits NowPlaying but never Scrobbles.
        let short = mk_track("spotify:track:short", 25_000);
        assert_eq!(
            tracker.update(Some(&short), true, t0, 100),
            vec![ScrobbleEvent::NowPlaying(ScrobbleTrack {
                uri: "spotify:track:short".into(),
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_ms: 25_000,
                started_at_unix: 100,
            })]
        );
        assert!(tracker
            .update(Some(&short), true, t0 + Duration::from_secs(20), 120)
            .is_empty());

        // Normal 120s track requires 60s active playback; paused time does not count.
        let norm = mk_track("spotify:track:norm", 120_000);
        let ev1 = tracker.update(Some(&norm), true, t0 + Duration::from_secs(21), 200);
        assert!(matches!(ev1.as_slice(), [ScrobbleEvent::NowPlaying(_)]));

        // Pause after 0s; 40s elapsed paused shouldn't count.
        assert!(tracker
            .update(Some(&norm), false, t0 + Duration::from_secs(25), 204)
            .is_empty());
        assert!(tracker
            .update(Some(&norm), false, t0 + Duration::from_secs(65), 244)
            .is_empty());

        // Resume and step in chunks past 60s total active time -> triggers Scrobble once.
        let mut t = t0 + Duration::from_secs(65);
        assert!(tracker.update(Some(&norm), true, t, 244).is_empty());
        let mut scrobbled = 0;
        for step in 1..=16 {
            t += Duration::from_secs(4);
            for e in tracker.update(Some(&norm), true, t, 244 + step * 4) {
                if matches!(e, ScrobbleEvent::Scrobble(_)) {
                    scrobbled += 1;
                }
            }
        }
        assert_eq!(scrobbled, 1);

        // Long 600s track caps at 240s.
        let long = mk_track("spotify:track:long", 600_000);
        let mut long_scrobbled = 0;
        t += Duration::from_secs(1);
        tracker.update(Some(&long), true, t, 400);
        for step in 1..=65 {
            t += Duration::from_secs(4);
            for e in tracker.update(Some(&long), true, t, 400 + step * 4) {
                if matches!(e, ScrobbleEvent::Scrobble(_)) {
                    long_scrobbled += 1;
                }
            }
        }
        assert_eq!(long_scrobbled, 1);
    }
}
