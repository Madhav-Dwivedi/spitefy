use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rand::Rng as _;
use spite_api::{ApiError, PlayOffset, SpotifyApiClient, Track as ApiTrack};
use spite_audio::{LocalAudioEngine, LocalAudioState, LocalPlaybackStatus, path_from_local_uri, read_metadata};
use spite_soloist::{
    RepeatMode, SoloistCommand, SoloistError, SoloistEvent, SoloistManager, SoloistPosition,
    SoloistState, SoloistStatus,
};
use spite_store::Store;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::jam::ConnectSessionMeta;
use crate::model::{
    PlaybackSnapshot, PlaybackStatus, PlaybackTarget, QueueSnapshot, TrackRef, TrackSource,
};

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Soloist(#[from] SoloistError),
    #[error(transparent)]
    SpotifyApi(#[from] ApiError),
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Extension seam for Local Files audio engine (`spite-audio`).
pub trait LocalPlaybackBackend: Send + Sync {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>>;
    fn pause(&self) -> BoxFuture<'_, Result<(), String>>;
    fn resume(&self) -> BoxFuture<'_, Result<(), String>>;
    fn seek(&self, position_ms: u32) -> BoxFuture<'_, Result<(), String>>;
    fn set_volume(&self, volume: u8) -> BoxFuture<'_, Result<(), String>>;
    fn stop(&self) -> BoxFuture<'_, Result<(), String>>;
    fn subscribe_state(&self) -> Option<watch::Receiver<LocalAudioState>> {
        None
    }
}

pub struct CoreLocalAudioBackend {
    engine: Arc<LocalAudioEngine>,
    volume: AtomicU8,
}

impl Default for CoreLocalAudioBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreLocalAudioBackend {
    pub fn new() -> Self {
        Self {
            engine: Arc::new(LocalAudioEngine::new()),
            volume: AtomicU8::new(85),
        }
    }
}

impl LocalPlaybackBackend for CoreLocalAudioBackend {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        let uri = uri_or_path.to_owned();
        let vol = self.volume.load(Ordering::Relaxed);
        Box::pin(async move { engine.play(&uri, vol).await })
    }

    fn pause(&self) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.pause().await })
    }

    fn resume(&self) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.resume().await })
    }

    fn seek(&self, position_ms: u32) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.seek(position_ms).await })
    }

    fn set_volume(&self, volume: u8) -> BoxFuture<'_, Result<(), String>> {
        let clamped = volume.min(100);
        self.volume.store(clamped, Ordering::Relaxed);
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.set_volume(clamped) })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.stop() })
    }

    fn subscribe_state(&self) -> Option<watch::Receiver<LocalAudioState>> {
        Some(self.engine.subscribe())
    }
}

#[derive(Default)]
pub struct NoopLocalBackend;

impl LocalPlaybackBackend for NoopLocalBackend {
    fn play_local(&self, _uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async {
            Err("Local Files playback engine is not enabled in this phase.".to_owned())
        })
    }

    fn pause(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn resume(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn seek(&self, _position_ms: u32) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn set_volume(&self, _volume: u8) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteTarget {
    Soloist { needs_activate: bool },
    RemoteConnect { device_id: Option<String> },
    Local,
    Unavailable(&'static str),
}

fn remote_device_fallback(
    current_target: &PlaybackTarget,
    preferred_remote_device_id: Option<&str>,
) -> Option<String> {
    match current_target {
        PlaybackTarget::RemoteConnect { device_id, .. } if !device_id.is_empty() => {
            Some(device_id.clone())
        }
        _ => preferred_remote_device_id
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    }
}

/// Pure routing decision function for playback commands.
pub fn choose_route(
    current_target: &PlaybackTarget,
    soloist: &SoloistStatus,
    explicit_spotify_uri: bool,
    is_local_uri: bool,
    preferred_remote_device_id: Option<&str>,
    explicit_remote_selected: bool,
    prefer_soloist_takeover: bool,
) -> RouteTarget {
    if is_local_uri || (matches!(current_target, PlaybackTarget::Local) && !explicit_spotify_uri) {
        return RouteTarget::Local;
    }

    if soloist.logged_in && soloist.is_active {
        if explicit_remote_selected
            && let Some(id) = remote_device_fallback(current_target, preferred_remote_device_id)
        {
            return RouteTarget::RemoteConnect {
                device_id: Some(id),
            };
        }
        return RouteTarget::Soloist {
            needs_activate: false,
        };
    }

    if soloist.logged_in && soloist.state == SoloistState::Ready {
        if explicit_remote_selected
            && let Some(id) = remote_device_fallback(current_target, preferred_remote_device_id)
        {
            return RouteTarget::RemoteConnect {
                device_id: Some(id),
            };
        }
        if !prefer_soloist_takeover && matches!(current_target, PlaybackTarget::RemoteConnect { .. }) {
            let dev = remote_device_fallback(current_target, preferred_remote_device_id);
            return RouteTarget::RemoteConnect { device_id: dev };
        }
        return RouteTarget::Soloist {
            needs_activate: !soloist.is_active,
        };
    }

    if let PlaybackTarget::RemoteConnect { device_id, .. } = current_target {
        return RouteTarget::RemoteConnect {
            device_id: Some(device_id.clone()),
        };
    }

    if let Some(id) = preferred_remote_device_id {
        return RouteTarget::RemoteConnect {
            device_id: Some(id.to_owned()),
        };
    }

    RouteTarget::Unavailable(
        "No active playback target. Enable and pair Soloist or select a Spotify Connect device.",
    )
}

pub struct PlaybackController {
    soloist: Arc<SoloistManager>,
    api: Arc<SpotifyApiClient>,
    store: Arc<Store>,
    local_backend: Arc<dyn LocalPlaybackBackend>,
    snapshot_tx: watch::Sender<PlaybackSnapshot>,
    queue_tx: watch::Sender<QueueSnapshot>,
    preferred_remote_device_id: Mutex<Option<String>>,
    explicit_remote_device: Mutex<bool>,
    connect_meta: Mutex<ConnectSessionMeta>,
    local_queued_uris: Mutex<Vec<(String, Instant)>>,
    soloist_base_queue: Mutex<Vec<TrackRef>>,
    remote_base_queue: Mutex<Vec<TrackRef>>,
    extended_connect_tail: Mutex<Vec<TrackRef>>,
    context_lookahead: Mutex<(Option<String>, Vec<TrackRef>)>,
    last_local_play_at: Mutex<Option<Instant>>,
    local_queue: Mutex<(Vec<TrackRef>, usize)>,
    local_user_queue: Mutex<VecDeque<TrackRef>>,
    local_shuffle: Mutex<bool>,
    local_repeat: Mutex<RepeatMode>,
    local_generation_handled: Mutex<u64>,
    cmd_lock: AsyncMutex<()>,
}

impl PlaybackController {
    pub fn new(
        soloist: Arc<SoloistManager>,
        api: Arc<SpotifyApiClient>,
        store: Arc<Store>,
        local_backend: Option<Arc<dyn LocalPlaybackBackend>>,
    ) -> Arc<Self> {
        let (snapshot_tx, _) = watch::channel(PlaybackSnapshot::default());
        let (queue_tx, _) = watch::channel(QueueSnapshot::default());
        Arc::new(Self {
            soloist,
            api,
            store,
            local_backend: local_backend.unwrap_or_else(|| Arc::new(CoreLocalAudioBackend::new())),
            snapshot_tx,
            queue_tx,
            preferred_remote_device_id: Mutex::new(None),
            explicit_remote_device: Mutex::new(false),
            connect_meta: Mutex::new(ConnectSessionMeta::default()),
            local_queued_uris: Mutex::new(Vec::new()),
            soloist_base_queue: Mutex::new(Vec::new()),
            remote_base_queue: Mutex::new(Vec::new()),
            extended_connect_tail: Mutex::new(Vec::new()),
            context_lookahead: Mutex::new((None, Vec::new())),
            last_local_play_at: Mutex::new(None),
            local_queue: Mutex::new((Vec::new(), 0)),
            local_user_queue: Mutex::new(VecDeque::new()),
            local_shuffle: Mutex::new(false),
            local_repeat: Mutex::new(RepeatMode::Off),
            local_generation_handled: Mutex::new(0),
            cmd_lock: AsyncMutex::new(()),
        })
    }

    pub fn local_audio_subscribe(&self) -> Option<watch::Receiver<LocalAudioState>> {
        self.local_backend.subscribe_state()
    }

    pub fn connect_meta(&self) -> ConnectSessionMeta {
        self.connect_meta.lock().clone()
    }

    pub fn clear_connect_meta(&self) {
        *self.connect_meta.lock() = ConnectSessionMeta::default();
    }

    pub fn set_optimistic_remote_target(&self, device_id: &str, device_name: &str) {
        self.snapshot_tx.send_modify(|cur| {
            cur.target = PlaybackTarget::RemoteConnect {
                device_id: device_id.to_owned(),
                device_name: device_name.to_owned(),
            };
        });
    }

    pub fn set_optimistic_soloist_target(&self) {
        self.snapshot_tx.send_modify(|cur| {
            cur.target = PlaybackTarget::Soloist;
        });
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot_tx.borrow().clone()
    }

    pub fn subscribe_snapshot(&self) -> watch::Receiver<PlaybackSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn queue(&self) -> QueueSnapshot {
        self.queue_tx.borrow().clone()
    }

    pub fn subscribe_queue(&self) -> watch::Receiver<QueueSnapshot> {
        self.queue_tx.subscribe()
    }

    pub fn set_preferred_remote_device(&self, device_id: Option<String>) {
        *self.preferred_remote_device_id.lock() = device_id;
    }

    pub fn set_explicit_remote_device(&self, explicit: bool) {
        *self.explicit_remote_device.lock() = explicit;
    }

    pub fn is_explicit_remote(&self) -> bool {
        *self.explicit_remote_device.lock()
    }

    pub fn set_autoplay_uris(&self, uris: Vec<String>) {
        self.queue_tx.send_modify(|q| {
            q.autoplay_uris = uris;
        });
    }

    pub fn set_remote_upcoming(&self, upcoming: Vec<TrackRef>, autoplay_uris: Vec<String>) {
        *self.soloist_base_queue.lock() = Vec::new();
        *self.remote_base_queue.lock() = upcoming;
        *self.extended_connect_tail.lock() = Vec::new();
        self.queue_tx.send_modify(|q| {
            q.autoplay_uris = autoplay_uris;
        });
        self.refresh_context_lookahead_from_store();
    }

    pub fn refresh_context_lookahead_from_store(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let snap = self.snapshot_tx.borrow().clone();
        let (head, head_count) = {
            let s_base = self.soloist_base_queue.lock().clone();
            let r_base = self.remote_base_queue.lock().clone();
            let tail = self.extended_connect_tail.lock().clone();
            let base = if !s_base.is_empty() { s_base } else { r_base };
            let mut combined = base;
            combined.extend(tail);
            let len = combined.len();
            (combined, len)
        };

        if snap.shuffle || snap.context_uri.is_none() || head_count >= MAX_QUEUE_DEPTH {
            *self.context_lookahead.lock() = (snap.context_uri.clone(), Vec::new());
            self.rebuild_upcoming_queue();
            return;
        }

        let ctx_uri = snap.context_uri.as_deref().unwrap_or("");
        let context_tracks: Vec<TrackRef> = if let Some(pid) = ctx_uri.strip_prefix("spotify:playlist:") {
            self.store
                .get_playlist_tracks(pid)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|raw| serde_json::from_str::<TrackRef>(&raw).ok())
                .collect()
        } else if let Some(aid) = ctx_uri.strip_prefix("spotify:album:") {
            self.store
                .get_api_cache(&format!("album_tracks:{aid}"))
                .ok()
                .flatten()
                .and_then(|entry| serde_json::from_str::<Vec<TrackRef>>(&entry.payload_json).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut lookahead = Vec::new();
        if !context_tracks.is_empty() {
            let start_idx = head
                .iter()
                .rev()
                .find_map(|ht| {
                    context_tracks
                        .iter()
                        .position(|ct| !ct.uri.is_empty() && ct.uri == ht.uri)
                        .map(|idx| idx + 1)
                })
                .or_else(|| {
                    snap.current_track.as_ref().and_then(|cur| {
                        context_tracks
                            .iter()
                            .position(|ct| !ct.uri.is_empty() && ct.uri == cur.uri)
                            .map(|idx| idx + 1)
                    })
                });

            if let Some(start) = start_idx {
                let mut seen: HashSet<String> = head.iter().map(|t| t.uri.clone()).collect();
                if let Some(ref cur) = snap.current_track {
                    seen.insert(cur.uri.clone());
                }
                let budget = MAX_QUEUE_DEPTH.saturating_sub(head_count);
                for tr in context_tracks.into_iter().skip(start) {
                    if lookahead.len() >= budget {
                        break;
                    }
                    if !tr.uri.is_empty() && seen.insert(tr.uri.clone()) {
                        lookahead.push(tr);
                    }
                }
            }
        }

        *self.context_lookahead.lock() = (snap.context_uri, lookahead);
        self.rebuild_upcoming_queue();
    }

    fn rebuild_upcoming_queue(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let current_uri = self
            .snapshot_tx
            .borrow()
            .current_track
            .as_ref()
            .map(|t| t.uri.clone());

        let (combined, lookahead_len) = {
            let s_base = self.soloist_base_queue.lock().clone();
            let r_base = self.remote_base_queue.lock().clone();
            let tail = self.extended_connect_tail.lock().clone();
            let (_, lookahead) = self.context_lookahead.lock().clone();

            let base = if !s_base.is_empty() { s_base } else { r_base };
            let mut out = Vec::with_capacity(
                (base.len() + tail.len() + lookahead.len()).min(MAX_QUEUE_DEPTH),
            );
            let mut seen = HashSet::new();
            if let Some(ref cur) = current_uri {
                seen.insert(cur.clone());
            }
            for t in base.into_iter().chain(tail) {
                if out.len() >= MAX_QUEUE_DEPTH {
                    break;
                }
                if !t.uri.is_empty() && seen.insert(t.uri.clone()) {
                    out.push(t);
                }
            }
            let head_len = out.len();
            for t in lookahead {
                if out.len() >= MAX_QUEUE_DEPTH {
                    break;
                }
                if !t.uri.is_empty() && seen.insert(t.uri.clone()) {
                    out.push(t);
                }
            }
            let added_lookahead = out.len().saturating_sub(head_len);
            (out, added_lookahead)
        };

        let local_uris = self.prune_local_queued_uris(current_uri.as_deref(), &combined);
        self.queue_tx.send_if_modified(|q| {
            let mut changed = false;
            if q.upcoming != combined {
                q.upcoming = combined.clone();
                changed = true;
            }
            let prev_auto_len = q.autoplay_uris.len();
            q.autoplay_uris.retain(|uri| {
                Some(uri.as_str()) != current_uri.as_deref()
                    && q.upcoming.iter().any(|t| t.uri == *uri)
            });
            if q.autoplay_uris.len() != prev_auto_len {
                changed = true;
            }
            if q.local_queued_uris != local_uris {
                q.local_queued_uris = local_uris.clone();
                changed = true;
            }
            if q.context_lookahead_count != lookahead_len {
                q.context_lookahead_count = lookahead_len;
                changed = true;
            }
            changed
        });
    }

    fn maybe_record_spotify_play(&self, track: &TrackRef, context_uri: Option<&str>) {
        if track.name.trim().is_empty() || !matches!(track.source, TrackSource::Spotify) {
            return;
        }
        if let Ok(json) = serde_json::to_string(track)
            && let Err(err) = self.store.record_play(&track.uri, &json, context_uri)
        {
            log::debug!("failed to record play history: {err}");
        }
    }

    fn record_local_queued_uri(&self, uri: &str) {
        if uri.is_empty() {
            return;
        }
        let local_uris = {
            let mut list = self.local_queued_uris.lock();
            if !list.iter().any(|(u, _)| u == uri) {
                if list.len() >= 50 {
                    list.remove(0);
                }
                list.push((uri.to_owned(), Instant::now()));
            }
            list.iter().map(|(u, _)| u.clone()).collect::<Vec<_>>()
        };
        self.queue_tx.send_modify(|q| {
            q.local_queued_uris = local_uris;
        });
    }

    fn prune_local_queued_uris(
        &self,
        current_uri: Option<&str>,
        upcoming: &[TrackRef],
    ) -> Vec<String> {
        let now = Instant::now();
        let mut list = self.local_queued_uris.lock();
        list.retain(|(uri, added_at)| {
            if Some(uri.as_str()) == current_uri {
                return false;
            }
            let within_grace = now.duration_since(*added_at) < Duration::from_secs(4);
            within_grace || upcoming.iter().any(|t| t.uri == *uri)
        });
        list.iter().map(|(u, _)| u.clone()).collect()
    }

    /// Hydrates undecorated Soloist `current_track` and `upcoming` queue items using
    /// full Spotify Web API metadata AND merges extended Connect queue tail items (tracks 11–20)
    /// beyond Soloist's 10-track WebSocket window without altering `autoplay_uris`.
    pub fn hydrate_from_connect_queue(
        &self,
        currently_playing: Option<&ApiTrack>,
        queue: &[ApiTrack],
    ) {
        let cur_api = currently_playing.map(TrackRef::from_api_track);
        let queue_refs: Vec<TrackRef> = queue
            .iter()
            .filter(|t| t.is_track() && !t.uri.is_empty())
            .map(TrackRef::from_api_track)
            .collect();
        let find_hydrated = |uri: &str| -> Option<&TrackRef> {
            cur_api
                .as_ref()
                .filter(|t| t.uri == uri && !t.name.trim().is_empty())
                .or_else(|| {
                    queue_refs
                        .iter()
                        .find(|t| t.uri == uri && !t.name.trim().is_empty())
                })
        };

        let mut newly_hydrated_current: Option<(TrackRef, Option<String>)> = None;
        self.snapshot_tx.send_if_modified(|cur| {
            let Some(ref existing) = cur.current_track else {
                return false;
            };
            let was_unnamed = existing.name.trim().is_empty();
            if !was_unnamed {
                return false;
            }
            let Some(hydrated) = find_hydrated(&existing.uri) else {
                return false;
            };
            let merged = merge_track_metadata(existing.clone(), Some(hydrated));
            if merged != *existing {
                if !merged.name.trim().is_empty() {
                    newly_hydrated_current = Some((merged.clone(), cur.context_uri.clone()));
                }
                cur.current_track = Some(merged);
                true
            } else {
                false
            }
        });
        if let Some((track, ctx)) = newly_hydrated_current {
            self.maybe_record_spotify_play(&track, ctx.as_deref());
        }

        {
            let mut base = self.soloist_base_queue.lock();
            for tr in base.iter_mut() {
                if tr.name.trim().is_empty()
                    && let Some(hydrated) = find_hydrated(&tr.uri)
                {
                    *tr = merge_track_metadata(tr.clone(), Some(hydrated));
                }
            }
            let base_ref = if !base.is_empty() {
                base.clone()
            } else {
                queue_refs.clone()
            };
            if base.is_empty() && !queue_refs.is_empty() {
                *self.remote_base_queue.lock() = queue_refs.clone();
                *self.extended_connect_tail.lock() = Vec::new();
            } else {
                let new_tail = extract_extended_connect_tail(&base_ref, &queue_refs);
                *self.extended_connect_tail.lock() = new_tail;
            }
        }
        self.refresh_context_lookahead_from_store();
    }

    /// Updates internal playback and queue snapshots from one inbound Soloist
    /// WebSocket event, returning `Some(TrackRef)` when a new track starts.
    pub fn apply_soloist_event(&self, event: &SoloistEvent) -> Option<TrackRef> {
        let mut new_track: Option<TrackRef> = None;
        let is_remote_target = matches!(
            self.snapshot_tx.borrow().target,
            PlaybackTarget::RemoteConnect { .. }
        );
        let soloist_currently_active = self.soloist.status().is_active;

        match event {
            SoloistEvent::PlaybackState(snap) => {
                if !snap.is_active && is_remote_target {
                    return None;
                }
                let existing_cur = self.snapshot_tx.borrow().current_track.clone();
                let maybe_track = TrackRef::from_soloist_entity(&snap.item)
                    .map(|t| merge_track_metadata(t, existing_cur.as_ref()));
                let prev_uri = existing_cur.as_ref().map(|t| t.uri.as_str());
                if let Some(ref t) = maybe_track
                    && prev_uri != Some(t.uri.as_str())
                {
                    new_track = Some(t.clone());
                }
                if snap.is_active {
                    *self.explicit_remote_device.lock() = false;
                    self.clear_connect_meta();
                }
                self.snapshot_tx.send_modify(|cur| {
                    if snap.is_active {
                        cur.target = PlaybackTarget::Soloist;
                    }
                    cur.status = PlaybackStatus::from_soloist(&snap.status);
                    cur.current_track = maybe_track.clone();
                    cur.context_uri = (!snap.context.uri.is_empty()).then(|| snap.context.uri.clone());
                    cur.context_name =
                        (!snap.context.name.is_empty()).then(|| snap.context.name.clone());
                    cur.position = snap.position;
                    cur.volume = snap.volume;
                    cur.shuffle = snap.shuffle;
                    cur.repeat = snap.repeat;
                });
            }
            SoloistEvent::TrackChanged { item } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let existing_cur = self.snapshot_tx.borrow().current_track.clone();
                let maybe_track = TrackRef::from_soloist_entity(item)
                    .map(|t| merge_track_metadata(t, existing_cur.as_ref()));
                let prev_uri = existing_cur.as_ref().map(|t| t.uri.as_str());
                if let Some(ref t) = maybe_track
                    && prev_uri != Some(t.uri.as_str())
                {
                    new_track = Some(t.clone());
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.current_track = maybe_track;
                    cur.position = SoloistPosition {
                        position_ms: 0,
                        timestamp_ms: 0,
                        speed: 1.0,
                    };
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::PlaybackChanged { status } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                self.snapshot_tx.send_modify(|cur| {
                    let next = PlaybackStatus::from_soloist(status);
                    if cur.status == PlaybackStatus::Playing && next != PlaybackStatus::Playing {
                        let dur = cur.current_track.as_ref().map_or(0, |t| t.duration_ms);
                        cur.position.position_ms = cur.position.projected_clamped(true, dur);
                        cur.position.timestamp_ms = 0;
                    }
                    cur.status = next;
                });
            }
            SoloistEvent::PositionSync { position } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.position = *position;
                });
            }
            SoloistEvent::VolumeChanged { volume } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.volume = *volume;
                });
            }
            SoloistEvent::DeviceChanged { is_active, .. } => {
                if *is_active {
                    *self.explicit_remote_device.lock() = false;
                    *self.remote_base_queue.lock() = Vec::new();
                    self.clear_connect_meta();
                } else {
                    *self.soloist_base_queue.lock() = Vec::new();
                    *self.extended_connect_tail.lock() = Vec::new();
                    *self.context_lookahead.lock() = (None, Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    if *is_active {
                        cur.target = PlaybackTarget::Soloist;
                    } else if matches!(cur.target, PlaybackTarget::Soloist) {
                        cur.target = PlaybackTarget::None;
                    }
                });
            }
            SoloistEvent::ContextChanged { context } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let next_uri = (!context.uri.is_empty()).then(|| context.uri.clone());
                if self.context_lookahead.lock().0 != next_uri {
                    *self.context_lookahead.lock() = (next_uri.clone(), Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.context_uri = next_uri;
                    cur.context_name = (!context.name.is_empty()).then(|| context.name.clone());
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::OptionsChanged { shuffle, repeat } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                if *shuffle {
                    *self.context_lookahead.lock() = (None, Vec::new());
                }
                self.snapshot_tx.send_modify(|cur| {
                    cur.shuffle = *shuffle;
                    cur.repeat = *repeat;
                });
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::QueueChanged { upcoming } => {
                if !soloist_currently_active && is_remote_target {
                    return None;
                }
                let raw_items: Vec<TrackRef> = upcoming
                    .iter()
                    .filter_map(TrackRef::from_soloist_entity)
                    .collect();
                let current_uri = self
                    .snapshot_tx
                    .borrow()
                    .current_track
                    .as_ref()
                    .map(|t| t.uri.clone());
                let prev_items = self.queue_tx.borrow().upcoming.clone();
                let merged_base: Vec<TrackRef> = raw_items
                    .into_iter()
                    .map(|t| {
                        let existing = prev_items.iter().find(|prev| prev.uri == t.uri);
                        merge_track_metadata(t, existing)
                    })
                    .collect();

                {
                    *self.soloist_base_queue.lock() = merged_base.clone();
                    *self.remote_base_queue.lock() = Vec::new();
                    let mut tail = self.extended_connect_tail.lock();
                    if merged_base.is_empty() {
                        tail.clear();
                    } else {
                        while let Some(front) = tail.first() {
                            if Some(front.uri.as_str()) == current_uri.as_deref()
                                || merged_base.iter().any(|b| b.uri == front.uri)
                            {
                                tail.remove(0);
                            } else {
                                break;
                            }
                        }
                    }
                }
                self.refresh_context_lookahead_from_store();
            }
            SoloistEvent::Disconnected => {
                *self.soloist_base_queue.lock() = Vec::new();
                *self.remote_base_queue.lock() = Vec::new();
                *self.extended_connect_tail.lock() = Vec::new();
                *self.context_lookahead.lock() = (None, Vec::new());
                self.snapshot_tx.send_modify(|cur| {
                    if matches!(cur.target, PlaybackTarget::Soloist) {
                        cur.target = PlaybackTarget::None;
                        cur.status = PlaybackStatus::Idle;
                    }
                });
            }
            SoloistEvent::AuthState {
                is_active, ..
            } => {
                if *is_active {
                    *self.explicit_remote_device.lock() = false;
                    self.clear_connect_meta();
                    self.snapshot_tx.send_modify(|cur| {
                        cur.target = PlaybackTarget::Soloist;
                    });
                }
            }
            SoloistEvent::CommandResult { .. } | SoloistEvent::Error { .. } => {}
        }

        if let Some(ref track) = new_track {
            let ctx = self.snapshot_tx.borrow().context_uri.clone();
            self.maybe_record_spotify_play(track, ctx.as_deref());
        }
        new_track
    }

    pub async fn refresh_connect_state(&self) -> Result<(), PlaybackError> {
        let Some(state) = self.api.player_state().await? else {
            self.clear_connect_meta();
            return Ok(());
        };
        let soloist_status = self.soloist.status();
        let soloist_dev_id = self.soloist.device_id();
        let is_soloist_dev = soloist_dev_id
            .as_deref()
            .is_some_and(|sid| state.device.id.as_deref() == Some(sid))
            || (!soloist_status.device_name.is_empty()
                && state
                    .device
                    .name
                    .eq_ignore_ascii_case(&soloist_status.device_name));

        if !is_soloist_dev && let Some(dev_id) = state.device.id.clone() {
            *self.preferred_remote_device_id.lock() = Some(dev_id);
        }

        let context_uri = state
            .context
            .as_ref()
            .map(|c| c.uri.clone())
            .filter(|s| !s.is_empty());

        let mut soloist_active = soloist_status.is_active;

        // Split-brain detection: if Spotify Connect says a *different* device is actively
        // playing while local Soloist also thinks it is active, yield Soloist immediately
        // unless we literally just triggered local playback in the last 4 seconds.
        if soloist_active && !is_soloist_dev && state.is_playing {
            let just_started_local = self
                .last_local_play_at
                .lock()
                .is_some_and(|ts| ts.elapsed() < Duration::from_secs(4));
            if !just_started_local {
                log::warn!(
                    "Connect reports active playback on {}; yielding local Soloist to prevent split-brain",
                    state.device.name
                );
                let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                let _ = self.soloist.send_command(SoloistCommand::Deactivate).await;
                *self.soloist_base_queue.lock() = Vec::new();
                *self.extended_connect_tail.lock() = Vec::new();
                soloist_active = false;
            }
        }

        if is_soloist_dev {
            *self.connect_meta.lock() = ConnectSessionMeta {
                device_id: state.device.id.clone(),
                device_name: state.device.name.clone(),
                device_kind: state.device.kind.clone(),
                is_private_session: state.device.is_private_session,
                is_restricted_device: false,
                smart_shuffle: state.smart_shuffle,
                disallows: spite_api::ConnectDisallows::default(),
                context_uri: context_uri.clone(),
            };
        } else if !soloist_active {
            *self.connect_meta.lock() = ConnectSessionMeta {
                device_id: state.device.id.clone(),
                device_name: state.device.name.clone(),
                device_kind: state.device.kind.clone(),
                is_private_session: state.device.is_private_session,
                is_restricted_device: state.device.is_restricted,
                smart_shuffle: state.smart_shuffle,
                disallows: state.actions.disallows.clone(),
                context_uri: context_uri.clone(),
            };
        } else {
            self.clear_connect_meta();
        }

        // Only overwrite snapshot when Soloist itself isn't actively driving local playback.
        if !soloist_active {
            let prev_track_uri = self
                .snapshot_tx
                .borrow()
                .current_track
                .as_ref()
                .map(|t| t.uri.clone());
            let track = state.item.as_ref().map(TrackRef::from_api_track);
            let target = match state.device.id {
                Some(id) => PlaybackTarget::RemoteConnect {
                    device_id: id,
                    device_name: state.device.name,
                },
                None => PlaybackTarget::None,
            };
            self.snapshot_tx.send_modify(|cur| {
                cur.target = target;
                cur.status = if state.is_playing {
                    PlaybackStatus::Playing
                } else {
                    PlaybackStatus::Paused
                };
                cur.current_track = track.clone();
                cur.context_uri = context_uri.clone();
                cur.position = SoloistPosition {
                    position_ms: state.progress_ms.unwrap_or(0),
                    timestamp_ms: if state.is_playing {
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0)
                    } else {
                        0
                    },
                    speed: 1.0,
                };
                cur.volume = state.device.volume_percent.unwrap_or(cur.volume);
                cur.shuffle = state.shuffle_state;
                cur.repeat = RepeatMode::from_wire(Some(state.repeat_state.as_str()));
            });
            if state.is_playing
                && let Some(ref t) = track
                && prev_track_uri.as_deref() != Some(t.uri.as_str())
            {
                self.maybe_record_spotify_play(t, context_uri.as_deref());
            }
        } else if is_soloist_dev
            && let Some(ref item) = state.item
            && !item.name.trim().is_empty()
        {
            let hydrated = TrackRef::from_api_track(item);
            let mut recorded: Option<(TrackRef, Option<String>)> = None;
            self.snapshot_tx.send_if_modified(|cur| {
                let Some(ref existing) = cur.current_track else {
                    return false;
                };
                if !existing.name.trim().is_empty() || existing.uri != hydrated.uri {
                    return false;
                }
                let merged = merge_track_metadata(existing.clone(), Some(&hydrated));
                if !merged.name.trim().is_empty() {
                    recorded = Some((merged.clone(), cur.context_uri.clone()));
                }
                cur.current_track = Some(merged);
                true
            });
            if let Some((t, ctx)) = recorded {
                self.maybe_record_spotify_play(&t, ctx.as_deref());
            }
        }
        Ok(())
    }

    fn resolve_route(&self, explicit_uri: Option<&str>, prefer_soloist_takeover: bool) -> RouteTarget {
        let cur = self.snapshot();
        let soloist = self.soloist.status();
        let preferred = self.preferred_remote_device_id.lock().clone();
        let explicit_remote = *self.explicit_remote_device.lock();
        let is_local = explicit_uri.is_some_and(|u| {
            u.starts_with("local:") || (u.contains("://") && !u.starts_with("spotify:"))
        });
        choose_route(
            &cur.target,
            &soloist,
            explicit_uri.is_some(),
            is_local,
            preferred.as_deref(),
            explicit_remote,
            prefer_soloist_takeover,
        )
    }

    /// Verifies Soloist's Connect device ID against live `/me/player/devices` so
    /// we never pass a stale `.device_id` or `None` (which targets the wrong Connect device).
    async fn verified_soloist_device_id(&self) -> Option<String> {
        let local_id = self.soloist.device_id();
        let target_name = self.soloist.status().device_name;
        for attempt in 0..2_u8 {
            if let Ok(devices) = self.api.devices().await {
                if let Some(found) = devices.into_iter().find(|d| {
                    local_id
                        .as_deref()
                        .is_some_and(|lid| d.id.as_deref() == Some(lid))
                        || (!target_name.is_empty() && d.name.eq_ignore_ascii_case(&target_name))
                }) && let Some(id) = found.id
                {
                    return Some(id);
                }
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        None
    }

    async fn wait_if_soloist_starting(&self) {
        let state = self.soloist.status().state;
        if !matches!(
            state,
            SoloistState::Starting | SoloistState::Downloading | SoloistState::Updating
        ) {
            return;
        }
        let mut rx = self.soloist.subscribe_status();
        let _ = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let s = rx.borrow_and_update().state;
                if !matches!(
                    s,
                    SoloistState::Starting | SoloistState::Downloading | SoloistState::Updating
                ) {
                    break;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }

    async fn ensure_soloist_active(&self) -> Result<(), PlaybackError> {
        if self.soloist.status().is_active {
            return Ok(());
        }
        if self
            .soloist
            .activate_and_wait(Duration::from_secs(4))
            .await?
        {
            *self.explicit_remote_device.lock() = false;
            return Ok(());
        }

        let target_name = self.soloist.status().device_name;
        let mut dev_id = self.soloist.device_id();
        if dev_id.is_none()
            && let Ok(devices) = self.api.devices().await
        {
            dev_id = devices
                .into_iter()
                .find(|d| d.name.eq_ignore_ascii_case(&target_name))
                .and_then(|d| d.id);
        }
        if let Some(id) = dev_id {
            let mut status_rx = self.soloist.subscribe_status();
            self.api.transfer_playback(&id, false).await?;
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if status_rx.borrow_and_update().is_active {
                        return;
                    }
                    if status_rx.changed().await.is_err() {
                        return;
                    }
                }
            })
            .await;
            if self.soloist.status().is_active {
                *self.explicit_remote_device.lock() = false;
                return Ok(());
            }
        }

        Err(PlaybackError::Unavailable(format!(
            "Could not activate local \"{}\" Connect device. Open Spotify and check Connect devices.",
            self.soloist.status().device_name
        )))
    }

    pub async fn stop_local_playback(&self) {
        self.stop_local_if_active().await;
    }

    async fn stop_local_if_active(&self) {
        let was_local = matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local);
        *self.local_queue.lock() = (Vec::new(), 0);
        self.local_user_queue.lock().clear();
        if was_local {
            let _ = self.local_backend.stop().await;
        }
    }

    fn rebuild_local_queue_snapshot(&self) {
        const MAX_QUEUE_DEPTH: usize = 85;
        let user_q: Vec<TrackRef> = self.local_user_queue.lock().iter().cloned().collect();
        let (tracks, idx) = self.local_queue.lock().clone();
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();

        let mut upcoming = Vec::with_capacity(MAX_QUEUE_DEPTH);
        let mut user_uris = Vec::with_capacity(user_q.len());
        for t in user_q {
            if upcoming.len() >= MAX_QUEUE_DEPTH {
                break;
            }
            user_uris.push(t.uri.clone());
            upcoming.push(t);
        }

        if !tracks.is_empty() && !shuffle {
            let mut cursor = idx.saturating_add(1);
            while upcoming.len() < MAX_QUEUE_DEPTH && cursor < tracks.len() {
                upcoming.push(tracks[cursor].clone());
                cursor += 1;
            }
            if repeat == RepeatMode::Context {
                for t in tracks.iter().take(idx) {
                    if upcoming.len() >= MAX_QUEUE_DEPTH {
                        break;
                    }
                    upcoming.push(t.clone());
                }
            }
        }

        self.queue_tx.send_modify(|q| {
            q.upcoming = upcoming;
            q.autoplay_uris.clear();
            q.local_queued_uris = user_uris;
            q.context_lookahead_count = 0;
        });
    }

    async fn start_local_track_unlocked(
        &self,
        track: TrackRef,
    ) -> Result<(), PlaybackError> {
        self.local_backend
            .play_local(&track.uri)
            .await
            .map_err(PlaybackError::Unavailable)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let shuffle = *self.local_shuffle.lock();
        let repeat = *self.local_repeat.lock();
        self.snapshot_tx.send_modify(|cur| {
            cur.target = PlaybackTarget::Local;
            cur.status = PlaybackStatus::Playing;
            cur.current_track = Some(track);
            cur.context_uri = Some("local:library".to_owned());
            cur.context_name = Some("Local Files".to_owned());
            cur.position = SoloistPosition {
                position_ms: 0,
                timestamp_ms: now_ms,
                speed: 1.0,
            };
            cur.shuffle = shuffle;
            cur.repeat = repeat;
        });
        self.rebuild_local_queue_snapshot();
        Ok(())
    }

    pub async fn play_local_track_list(
        &self,
        tracks: Vec<TrackRef>,
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        if tracks.is_empty() {
            return Ok(());
        }
        let _cmd = self.cmd_lock.lock().await;
        if self.soloist.status().is_active {
            let _ = self.soloist.send_command(SoloistCommand::Pause).await;
        }
        *self.soloist_base_queue.lock() = Vec::new();
        *self.remote_base_queue.lock() = Vec::new();
        *self.extended_connect_tail.lock() = Vec::new();
        *self.context_lookahead.lock() = (None, Vec::new());
        *self.explicit_remote_device.lock() = false;
        self.clear_connect_meta();

        let idx = start_index.min(tracks.len().saturating_sub(1));
        let chosen = tracks[idx].clone();
        *self.local_queue.lock() = (tracks, idx);
        self.local_user_queue.lock().clear();
        self.start_local_track_unlocked(chosen).await
    }

    async fn step_local_unlocked(&self, advance: bool, is_auto_finish: bool) -> Result<(), PlaybackError> {
        let repeat = *self.local_repeat.lock();
        let shuffle = *self.local_shuffle.lock();

        if is_auto_finish && repeat == RepeatMode::Track {
            let current = {
                let (tracks, idx) = self.local_queue.lock().clone();
                tracks.get(idx).cloned()
            }
            .or_else(|| self.snapshot_tx.borrow().current_track.clone());
            if let Some(track) = current {
                return self.start_local_track_unlocked(track).await;
            }
            return Ok(());
        }

        if advance {
            let queued_opt = self.local_user_queue.lock().pop_front();
            if let Some(queued) = queued_opt {
                return self.start_local_track_unlocked(queued).await;
            }
            let next_track: Option<TrackRef> = {
                let mut q = self.local_queue.lock();
                if q.0.is_empty() {
                    None
                } else if shuffle && q.0.len() > 1 {
                    let cur = q.1;
                    let mut rng = rand::rng();
                    let mut picked = rng.random_range(0..q.0.len());
                    if picked == cur {
                        picked = (picked + 1) % q.0.len();
                    }
                    q.1 = picked;
                    Some(q.0[picked].clone())
                } else if q.1 + 1 < q.0.len() {
                    q.1 += 1;
                    Some(q.0[q.1].clone())
                } else if repeat == RepeatMode::Context {
                    q.1 = 0;
                    Some(q.0[0].clone())
                } else {
                    None
                }
            };

            if let Some(track) = next_track {
                return self.start_local_track_unlocked(track).await;
            }
            let _ = self.local_backend.stop().await;
            self.snapshot_tx.send_modify(|cur| {
                if matches!(cur.target, PlaybackTarget::Local) {
                    cur.status = PlaybackStatus::Idle;
                    cur.position = SoloistPosition::default();
                }
            });
            self.rebuild_local_queue_snapshot();
            return Ok(());
        }

        // Previous track: restart if > 3s into track, else step back.
        let snap = self.snapshot_tx.borrow().clone();
        let dur = snap.current_track.as_ref().map_or(0, |t| t.duration_ms);
        let projected = snap
            .position
            .projected_clamped(snap.status == PlaybackStatus::Playing, dur);
        if projected > 3_000 {
            self.local_backend
                .seek(0)
                .await
                .map_err(PlaybackError::Unavailable)?;
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.snapshot_tx.send_modify(|cur| {
                cur.position.position_ms = 0;
                cur.position.timestamp_ms = if cur.status == PlaybackStatus::Playing {
                    now_ms
                } else {
                    0
                };
            });
            return Ok(());
        }

        let prev_track = {
            let mut q = self.local_queue.lock();
            if q.0.is_empty() {
                None
            } else if q.1 > 0 {
                q.1 -= 1;
                Some(q.0[q.1].clone())
            } else if repeat == RepeatMode::Context {
                q.1 = q.0.len() - 1;
                Some(q.0[q.1].clone())
            } else {
                Some(q.0[0].clone())
            }
        };
        if let Some(track) = prev_track {
            return self.start_local_track_unlocked(track).await;
        }
        Ok(())
    }

    pub async fn handle_local_audio_state(&self, st: &LocalAudioState) {
        if !matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
            return;
        }

        if st.finished_generation > 0
            && st.finished_generation == st.generation
            && st.status == LocalPlaybackStatus::Idle
        {
            let should_handle = {
                let mut handled = self.local_generation_handled.lock();
                if *handled < st.finished_generation {
                    *handled = st.finished_generation;
                    true
                } else {
                    false
                }
            };
            if should_handle {
                let _cmd = self.cmd_lock.lock().await;
                if matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
                    let _ = self.step_local_unlocked(true, true).await;
                }
            }
            return;
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.snapshot_tx.send_if_modified(|cur| {
            if !matches!(cur.target, PlaybackTarget::Local) {
                return false;
            }
            let next_status = match st.status {
                LocalPlaybackStatus::Playing => PlaybackStatus::Playing,
                LocalPlaybackStatus::Paused => PlaybackStatus::Paused,
                LocalPlaybackStatus::Idle => PlaybackStatus::Idle,
            };
            let next_ts = if next_status == PlaybackStatus::Playing {
                now_ms
            } else {
                0
            };
            if cur.status != next_status || cur.position.position_ms != st.position_ms {
                cur.status = next_status;
                cur.position = SoloistPosition {
                    position_ms: st.position_ms,
                    timestamp_ms: next_ts,
                    speed: 1.0,
                };
                true
            } else {
                false
            }
        });
    }

    pub async fn play(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let takeover = !matches!(self.snapshot().target, PlaybackTarget::RemoteConnect { .. });
        match self.resolve_route(None, takeover) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                self.soloist.send_command(SoloistCommand::Play).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                self.api
                    .remote_play(device_id.as_deref(), None, None, None)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .resume()
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                self.snapshot_tx.send_modify(|cur| {
                    cur.status = PlaybackStatus::Playing;
                    cur.position.timestamp_ms = now_ms;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_uri(&self, uri: &str) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                self.soloist
                    .send_command(SoloistCommand::PlayUri(uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                if uri.starts_with("spotify:track:") {
                    let list = [uri];
                    self.api
                        .remote_play(device_id.as_deref(), None, Some(&list), None)
                        .await?;
                } else {
                    self.api
                        .remote_play(device_id.as_deref(), Some(uri), None, None)
                        .await?;
                }
                Ok(())
            }
            RouteTarget::Local => {
                if self.soloist.status().is_active {
                    let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                }
                let track = local_track_from_uri(uri);
                *self.local_queue.lock() = (vec![track.clone()], 0);
                self.local_user_queue.lock().clear();
                self.start_local_track_unlocked(track).await
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_context(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<&str>,
    ) -> Result<(), PlaybackError> {
        let fallback_uris: Vec<String> = fallback_track_uri.into_iter().map(str::to_owned).collect();
        self.play_context_with_fallback_uris(context_uri, offset, &fallback_uris, 0)
            .await
    }

    /// Plays `context_uri` (album or playlist) at `offset`, always targeting a verified
    /// Soloist Connect device ID so Spotify never routes an untargeted `PUT /me/player/play`
    /// onto another PC/phone. If Web API context play is unavailable or returns an error,
    /// plays `fallback_uris[start_index]` via Soloist and queues the remaining context tracks
    /// cleanly so album/playlist order is preserved.
    pub async fn play_context_with_fallback_uris(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_uris: &[String],
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(context_uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                if let Some(dev_id) = self.verified_soloist_device_id().await {
                    match self
                        .api
                        .remote_play_with_offset(
                            Some(&dev_id),
                            Some(context_uri),
                            None,
                            offset.as_ref(),
                            None,
                        )
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            log::warn!(
                                "Web API play_context failed ({err}); falling back to Soloist track queue"
                            );
                        }
                    }
                } else {
                    log::warn!(
                        "Soloist Connect device not visible in /me/player/devices; falling back to Soloist track queue"
                    );
                }

                if !fallback_uris.is_empty() {
                    let idx = start_index.min(fallback_uris.len() - 1);
                    self.soloist
                        .send_command(SoloistCommand::PlayUri(fallback_uris[idx].clone()))
                        .await?;
                    for uri in fallback_uris[idx + 1..].iter().take(49) {
                        let _ = self
                            .soloist
                            .send_command(SoloistCommand::AddToQueue(uri.clone()))
                            .await;
                    }
                    return Ok(());
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(context_uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                self.api
                    .remote_play_with_offset(
                        device_id.as_deref(),
                        Some(context_uri),
                        None,
                        offset.as_ref(),
                        None,
                    )
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                if !fallback_uris.is_empty() {
                    let tracks: Vec<TrackRef> =
                        fallback_uris.iter().map(|u| local_track_from_uri(u)).collect();
                    let idx = start_index.min(tracks.len().saturating_sub(1));
                    let chosen = tracks[idx].clone();
                    *self.local_queue.lock() = (tracks, idx);
                    self.local_user_queue.lock().clear();
                    self.start_local_track_unlocked(chosen).await
                } else {
                    Err(PlaybackError::Unavailable(
                        "Cannot play context URI on Local Files backend.".to_owned(),
                    ))
                }
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_track_list(
        &self,
        uris: &[String],
        start_index: usize,
    ) -> Result<(), PlaybackError> {
        if uris.is_empty() {
            return Ok(());
        }
        let idx = start_index.min(uris.len().saturating_sub(1));
        let (window_start, rel_pos) = if uris.len() <= 50 {
            (0_usize, PlayOffset::Position(idx as u32))
        } else {
            (idx, PlayOffset::Position(0))
        };
        let window_refs: Vec<&str> = uris[window_start..]
            .iter()
            .take(50)
            .map(String::as_str)
            .collect();

        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(&uris[idx]), true) {
            RouteTarget::Soloist { needs_activate } => {
                self.stop_local_if_active().await;
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                *self.last_local_play_at.lock() = Some(Instant::now());
                if let Some(dev_id) = self.verified_soloist_device_id().await {
                    match self
                        .api
                        .remote_play_with_offset(
                            Some(&dev_id),
                            None,
                            Some(&window_refs),
                            Some(&rel_pos),
                            None,
                        )
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            log::warn!(
                                "Web API play_track_list failed ({err}); falling back to Soloist track queue"
                            );
                        }
                    }
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(uris[idx].clone()))
                    .await?;
                for uri in uris[idx + 1..].iter().take(49) {
                    let _ = self
                        .soloist
                        .send_command(SoloistCommand::AddToQueue(uri.clone()))
                        .await;
                }
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.stop_local_if_active().await;
                self.api
                    .remote_play_with_offset(
                        device_id.as_deref(),
                        None,
                        Some(&window_refs),
                        Some(&rel_pos),
                        None,
                    )
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                if self.soloist.status().is_active {
                    let _ = self.soloist.send_command(SoloistCommand::Pause).await;
                }
                let tracks: Vec<TrackRef> = uris.iter().map(|u| local_track_from_uri(u)).collect();
                let chosen = tracks[idx].clone();
                *self.local_queue.lock() = (tracks, idx);
                self.local_user_queue.lock().clear();
                self.start_local_track_unlocked(chosen).await
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn pause(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Pause).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_pause(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .pause()
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                self.snapshot_tx.send_modify(|cur| {
                    if cur.status == PlaybackStatus::Playing {
                        let dur = cur.current_track.as_ref().map_or(0, |t| t.duration_ms);
                        cur.position.position_ms = cur.position.projected_clamped(true, dur);
                        cur.position.timestamp_ms = 0;
                    }
                    cur.status = PlaybackStatus::Paused;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn next(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Next).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_next(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => self.step_local_unlocked(true, false).await,
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn prev(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Prev).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_prev(device_id.as_deref()).await?;
                Ok(())
            }
            RouteTarget::Local => self.step_local_unlocked(false, false).await,
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn seek(&self, position_ms: u32) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::Seek(position_ms))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_seek(device_id.as_deref(), position_ms)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .seek(position_ms)
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                self.snapshot_tx.send_modify(|cur| {
                    cur.position.position_ms = position_ms;
                    cur.position.timestamp_ms = if cur.status == PlaybackStatus::Playing {
                        now_ms
                    } else {
                        0
                    };
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_volume(&self, volume: u8) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let vol = volume.min(100);
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetVolume(vol))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api.remote_volume(device_id.as_deref(), vol).await?;
                Ok(())
            }
            RouteTarget::Local => {
                self.local_backend
                    .set_volume(vol)
                    .await
                    .map_err(PlaybackError::Unavailable)?;
                self.snapshot_tx.send_modify(|cur| {
                    cur.volume = vol;
                });
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_shuffle(&self, enabled: bool) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetShuffle(enabled))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_shuffle(device_id.as_deref(), enabled)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                *self.local_shuffle.lock() = enabled;
                self.snapshot_tx.send_modify(|cur| {
                    cur.shuffle = enabled;
                });
                self.rebuild_local_queue_snapshot();
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_repeat(&self, mode: RepeatMode) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::SetRepeat(mode))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_repeat(device_id.as_deref(), mode.as_str())
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                *self.local_repeat.lock() = mode;
                self.snapshot_tx.send_modify(|cur| {
                    cur.repeat = mode;
                });
                self.rebuild_local_queue_snapshot();
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn deactivate_soloist(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        *self.soloist_base_queue.lock() = Vec::new();
        *self.extended_connect_tail.lock() = Vec::new();
        self.clear_connect_meta();
        if self.soloist.status().is_active {
            let _ = self.soloist.send_command(SoloistCommand::Pause).await;
            self.soloist
                .send_command(SoloistCommand::Deactivate)
                .await?;
        }
        self.snapshot_tx.send_modify(|cur| {
            if matches!(cur.target, PlaybackTarget::Soloist) {
                cur.target = PlaybackTarget::None;
                cur.status = PlaybackStatus::Idle;
            }
        });
        Ok(())
    }

    pub async fn add_to_queue(&self, uri: &str) -> Result<(), PlaybackError> {
        self.add_to_queue_inner(uri, false).await
    }

    pub async fn add_autoplay_to_queue(&self, uri: &str) -> Result<(), PlaybackError> {
        self.add_to_queue_inner(uri, true).await
    }

    async fn add_to_queue_inner(&self, uri: &str, is_autoplay: bool) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let res = match self.resolve_route(Some(uri), false) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::AddToQueue(uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_add_to_queue(device_id.as_deref(), uri)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => {
                if !uri.starts_with("local:") && uri.starts_with("spotify:") {
                    return Err(PlaybackError::Unavailable(
                        "Cannot insert a Spotify URI into the Local Files queue.".to_owned(),
                    ));
                }
                let matched = self
                    .local_queue
                    .lock()
                    .0
                    .iter()
                    .find(|t| t.uri == uri)
                    .cloned()
                    .unwrap_or_else(|| local_track_from_uri(uri));
                self.local_user_queue.lock().push_back(matched);
                self.rebuild_local_queue_snapshot();
                Ok(())
            }
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        };
        if res.is_ok() && !is_autoplay && !uri.starts_with("local:") {
            self.record_local_queued_uri(uri);
        }
        res
    }
}

fn local_track_from_uri(uri: &str) -> TrackRef {
    if let Some(path) = path_from_local_uri(uri) {
        if let Some(meta) = read_metadata(&path, None) {
            return TrackRef::from_local_meta(&meta);
        }
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Local Track")
            .to_owned();
        return TrackRef {
            id: uri.to_owned(),
            uri: uri.to_owned(),
            name: fallback_name,
            artists: vec!["Unknown Artist".to_owned()],
            album_name: "Local Files".to_owned(),
            source: TrackSource::Local(path),
            ..TrackRef::default()
        };
    }
    TrackRef {
        id: uri.to_owned(),
        uri: uri.to_owned(),
        name: "Local Track".to_owned(),
        artists: vec!["Unknown Artist".to_owned()],
        album_name: "Local Files".to_owned(),
        source: TrackSource::Local(std::path::PathBuf::new()),
        ..TrackRef::default()
    }
}

fn extract_extended_connect_tail(base: &[TrackRef], connect_queue: &[TrackRef]) -> Vec<TrackRef> {
    if connect_queue.is_empty() {
        return Vec::new();
    }
    if base.is_empty() {
        return connect_queue.to_vec();
    }
    if let Some(last_base) = base.last()
        && let Some(pos) = connect_queue.iter().rposition(|t| t.uri == last_base.uri)
    {
        return connect_queue[pos + 1..].to_vec();
    }
    if connect_queue.len() > base.len() {
        return connect_queue[base.len()..].to_vec();
    }
    Vec::new()
}

fn merge_track_metadata(mut incoming: TrackRef, existing: Option<&TrackRef>) -> TrackRef {
    let Some(prev) = existing else {
        return incoming;
    };
    if incoming.uri != prev.uri || !incoming.name.trim().is_empty() {
        return incoming;
    }
    if !prev.name.trim().is_empty() {
        incoming.name = prev.name.clone();
    }
    if incoming.artists.is_empty() && !prev.artists.is_empty() {
        incoming.artists = prev.artists.clone();
    }
    if incoming.artist_ids.is_empty() && !prev.artist_ids.is_empty() {
        incoming.artist_ids = prev.artist_ids.clone();
    }
    if incoming.album_id.is_empty() && !prev.album_id.is_empty() {
        incoming.album_id = prev.album_id.clone();
    }
    if incoming.album_name.is_empty() && !prev.album_name.is_empty() {
        incoming.album_name = prev.album_name.clone();
    }
    if incoming.cover_url.is_empty() && !prev.cover_url.is_empty() {
        incoming.cover_url = prev.cover_url.clone();
    }
    if incoming.duration_ms == 0 && prev.duration_ms > 0 {
        incoming.duration_ms = prev.duration_ms;
    }
    incoming
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soloist_status(logged_in: bool, is_active: bool, state: SoloistState) -> SoloistStatus {
        SoloistStatus {
            supported: true,
            enabled: true,
            installed: true,
            version: "1.0.0".into(),
            has_api_key: true,
            state,
            logged_in,
            is_active,
            device_name: "spitefy".into(),
            error: String::new(),
        }
    }

    #[test]
    fn choose_route_prefers_active_soloist_and_activates_on_ready_play() {
        let active = soloist_status(true, true, SoloistState::Ready);
        assert_eq!(
            choose_route(
                &PlaybackTarget::None,
                &active,
                false,
                false,
                Some("dev1"),
                false,
                true,
            ),
            RouteTarget::Soloist {
                needs_activate: false
            }
        );

        let ready_inactive = soloist_status(true, false, SoloistState::Ready);
        assert_eq!(
            choose_route(
                &PlaybackTarget::None,
                &ready_inactive,
                true,
                false,
                None,
                false,
                true,
            ),
            RouteTarget::Soloist {
                needs_activate: true
            }
        );

        let remote_target = PlaybackTarget::RemoteConnect {
            device_id: "speaker-1".into(),
            device_name: "Kitchen".into(),
        };
        // Passive RemoteConnect (not explicitly selected) prefers ready Soloist on play.
        assert_eq!(
            choose_route(
                &remote_target,
                &ready_inactive,
                false,
                false,
                None,
                false,
                true,
            ),
            RouteTarget::Soloist {
                needs_activate: true
            }
        );
        // Passive RemoteConnect stays on speaker for pause / add_to_queue (prefer_soloist_takeover = false).
        assert_eq!(
            choose_route(
                &remote_target,
                &ready_inactive,
                true,
                false,
                None,
                false,
                false,
            ),
            RouteTarget::RemoteConnect {
                device_id: Some("speaker-1".into())
            }
        );
        // Explicitly selected RemoteConnect stays on the remote speaker even on explicit URI clicks.
        assert_eq!(
            choose_route(
                &remote_target,
                &ready_inactive,
                true,
                false,
                None,
                true,
                true,
            ),
            RouteTarget::RemoteConnect {
                device_id: Some("speaker-1".into())
            }
        );
        // Clicking an explicit Spotify URI escapes Local target cleanly.
        assert_eq!(
            choose_route(
                &PlaybackTarget::Local,
                &ready_inactive,
                true,
                false,
                None,
                false,
                true,
            ),
            RouteTarget::Soloist {
                needs_activate: true
            }
        );

        let unpaired = soloist_status(false, false, SoloistState::NeedsPairing);
        assert!(matches!(
            choose_route(&PlaybackTarget::None, &unpaired, true, false, None, false, true),
            RouteTarget::Unavailable(_)
        ));
    }

    #[test]
    fn soloist_undecorated_updates_preserve_hydrated_metadata_and_autoplay_uris() {
        use spite_api::SpotifyAuth;
        use spite_soloist::{SoloistConfig, SoloistEntity, SoloistSnapshot};

        let dir = std::env::temp_dir().join(format!("spite_pb_hydrate_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = spite_store::AppPaths::in_dir(dir.clone());
        paths.ensure_dirs().unwrap();
        let store = Store::open(&paths.db_path).unwrap();
        let auth = SpotifyAuth::new(String::new());
        let api = SpotifyApiClient::new(auth);
        let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
        let ctrl = PlaybackController::new(soloist, api, Arc::clone(&store), None);

        let cur_uri = "spotify:track:cur123";
        let q1_uri = "spotify:track:q1";
        let q2_uri = "spotify:track:auto2";

        ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
            status: "playing".into(),
            item: SoloistEntity {
                uri: cur_uri.into(),
                name: String::new(),
                duration_ms: 202_000,
                ..Default::default()
            },
            is_active: true,
            ..Default::default()
        })));
        ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
            upcoming: vec![
                SoloistEntity {
                    uri: q1_uri.into(),
                    name: String::new(),
                    ..Default::default()
                },
                SoloistEntity {
                    uri: q2_uri.into(),
                    name: String::new(),
                    ..Default::default()
                },
            ],
        });
        ctrl.set_autoplay_uris(vec![q2_uri.into()]);

        // Undecorated track should not be recorded into play history yet.
        assert!(store.recent_history(5).unwrap().is_empty());

        let api_track = |id: &str, name: &str, artist: &str| ApiTrack {
            id: id.into(),
            uri: format!("spotify:track:{id}"),
            name: name.into(),
            duration_ms: 202_000,
            artists: vec![spite_api::SimpleArtist {
                id: format!("art-{id}"),
                uri: format!("spotify:artist:art-{id}"),
                name: artist.into(),
            }],
            album: spite_api::SimpleAlbum {
                id: format!("alb-{id}"),
                uri: format!("spotify:album:alb-{id}"),
                name: "Test Album".into(),
                ..Default::default()
            },
            ..Default::default()
        };

        let hydrated_cur = api_track("cur123", "Current Song", "Artist A");
        let hydrated_q = vec![
            api_track("q1", "First Queued", "Artist B"),
            api_track("auto2", "Autoplay Pick", "Artist C"),
        ];
        ctrl.hydrate_from_connect_queue(Some(&hydrated_cur), &hydrated_q);

        assert_eq!(
            ctrl.snapshot().current_track.as_ref().map(|t| t.name.as_str()),
            Some("Current Song")
        );
        let q_snap = ctrl.queue();
        assert_eq!(q_snap.upcoming[0].name, "First Queued");
        assert_eq!(q_snap.upcoming[1].name, "Autoplay Pick");
        assert_eq!(q_snap.autoplay_uris, vec![q2_uri.to_owned()]);

        // Subsequent undecorated Soloist updates for same URIs preserve hydrated names.
        ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
            status: "playing".into(),
            item: SoloistEntity {
                uri: cur_uri.into(),
                name: String::new(),
                duration_ms: 202_000,
                ..Default::default()
            },
            is_active: true,
            ..Default::default()
        })));
        ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
            upcoming: vec![
                SoloistEntity {
                    uri: q1_uri.into(),
                    name: String::new(),
                    ..Default::default()
                },
                SoloistEntity {
                    uri: q2_uri.into(),
                    name: String::new(),
                    ..Default::default()
                },
            ],
        });

        assert_eq!(
            ctrl.snapshot().current_track.as_ref().map(|t| t.name.as_str()),
            Some("Current Song")
        );
        let q_snap_after = ctrl.queue();
        assert_eq!(q_snap_after.upcoming[0].name, "First Queued");
        assert_eq!(q_snap_after.upcoming[1].name, "Autoplay Pick");
        assert_eq!(q_snap_after.autoplay_uris, vec![q2_uri.to_owned()]);

        // Deep queue merge: 10 Soloist items + 20 Connect queue items preserves all 20
        // even after a subsequent 10-track QueueChanged event.
        let ten_soloist: Vec<SoloistEntity> = (1..=10)
            .map(|i| SoloistEntity {
                uri: format!("spotify:track:t{i}"),
                name: format!("Track {i}"),
                ..Default::default()
            })
            .collect();
        ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
            upcoming: ten_soloist.clone(),
        });
        let twenty_api: Vec<ApiTrack> = (1..=20)
            .map(|i| api_track(&format!("t{i}"), &format!("Track {i}"), "Artist X"))
            .collect();
        ctrl.hydrate_from_connect_queue(Some(&hydrated_cur), &twenty_api);
        assert_eq!(ctrl.queue().upcoming.len(), 20);
        assert_eq!(ctrl.queue().upcoming[19].uri, "spotify:track:t20");

        ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
            upcoming: ten_soloist,
        });
        assert_eq!(ctrl.queue().upcoming.len(), 20);
        assert_eq!(ctrl.queue().upcoming[10].uri, "spotify:track:t11");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn context_lookahead_extends_unshuffled_playlist_queue_past_20_and_clears_on_shuffle() {
        use spite_api::SpotifyAuth;
        use spite_soloist::{SoloistConfig, SoloistEntity, SoloistSnapshot};

        let dir = std::env::temp_dir().join(format!("spite_pb_lookahead_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = spite_store::AppPaths::in_dir(dir.clone());
        paths.ensure_dirs().unwrap();
        let store = Store::open(&paths.db_path).unwrap();
        let auth = SpotifyAuth::new(String::new());
        let api = SpotifyApiClient::new(auth);
        let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
        let ctrl = PlaybackController::new(soloist, api, Arc::clone(&store), None);

        let playlist_tracks: Vec<String> = (1..=50)
            .map(|i| {
                serde_json::to_string(&TrackRef {
                    id: format!("p{i}"),
                    uri: format!("spotify:track:p{i}"),
                    name: format!("Track {i}"),
                    artists: vec!["Artist".into()],
                    ..TrackRef::default()
                })
                .unwrap()
            })
            .collect();
        store
            .replace_playlist_snapshot("pl_deep", "snap1", "\"Deep\"", &playlist_tracks)
            .unwrap();

        ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
            status: "playing".into(),
            item: SoloistEntity {
                uri: "spotify:track:p1".into(),
                name: "Track 1".into(),
                duration_ms: 180_000,
                ..Default::default()
            },
            context: SoloistEntity {
                uri: "spotify:playlist:pl_deep".into(),
                name: "Deep".into(),
                ..Default::default()
            },
            shuffle: false,
            is_active: true,
            ..Default::default()
        })));
        let ten_next: Vec<SoloistEntity> = (2..=11)
            .map(|i| SoloistEntity {
                uri: format!("spotify:track:p{i}"),
                name: format!("Track {i}"),
                ..Default::default()
            })
            .collect();
        ctrl.apply_soloist_event(&SoloistEvent::QueueChanged { upcoming: ten_next });

        let q = ctrl.queue();
        assert_eq!(q.upcoming.len(), 49);
        assert_eq!(q.context_lookahead_count, 39);
        assert_eq!(q.upcoming.last().unwrap().uri, "spotify:track:p50");

        ctrl.apply_soloist_event(&SoloistEvent::OptionsChanged {
            shuffle: true,
            repeat: RepeatMode::Off,
        });
        let q_shuf = ctrl.queue();
        assert_eq!(q_shuf.upcoming.len(), 10);
        assert_eq!(q_shuf.context_lookahead_count, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct MockLocalBackend {
        played: Mutex<Vec<String>>,
        stopped: Mutex<usize>,
    }

    impl LocalPlaybackBackend for MockLocalBackend {
        fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
            self.played.lock().push(uri_or_path.to_owned());
            Box::pin(async { Ok(()) })
        }
        fn pause(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn resume(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn seek(&self, _position_ms: u32) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn set_volume(&self, _volume: u8) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn stop(&self) -> BoxFuture<'_, Result<(), String>> {
            *self.stopped.lock() += 1;
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn local_queue_playback_next_prev_repeat_and_auto_advance_work() {
        use spite_api::SpotifyAuth;
        use spite_soloist::SoloistConfig;

        let dir = std::env::temp_dir().join(format!("spite_pb_local_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = spite_store::AppPaths::in_dir(dir.clone());
        paths.ensure_dirs().unwrap();
        let store = Store::open(&paths.db_path).unwrap();
        let auth = SpotifyAuth::new(String::new());
        let api = SpotifyApiClient::new(auth);
        let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
        let mock = Arc::new(MockLocalBackend {
            played: Mutex::new(Vec::new()),
            stopped: Mutex::new(0),
        });
        let ctrl = PlaybackController::new(
            soloist,
            api,
            Arc::clone(&store),
            Some(mock.clone()),
        );

        let local_tracks: Vec<TrackRef> = (1..=3)
            .map(|i| TrackRef {
                id: format!("local:file:C:\\Music\\t{i}.flac"),
                uri: format!("local:file:C:\\Music\\t{i}.flac"),
                name: format!("Local {i}"),
                artists: vec!["Local Artist".into()],
                duration_ms: 180_000,
                source: TrackSource::Local(std::path::PathBuf::from(format!("C:\\Music\\t{i}.flac"))),
                ..TrackRef::default()
            })
            .collect();

        ctrl.play_local_track_list(local_tracks.clone(), 0).await.unwrap();
        assert_eq!(ctrl.snapshot().target, PlaybackTarget::Local);
        assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 1");
        assert_eq!(ctrl.queue().upcoming.len(), 2);

        // User queue track jumps ahead of album/folder track 2.
        ctrl.add_to_queue("local:file:C:\\Music\\bonus.flac").await.unwrap();
        assert_eq!(ctrl.queue().upcoming.len(), 3);
        assert_eq!(ctrl.queue().upcoming[0].uri, "local:file:C:\\Music\\bonus.flac");

        // Auto-finish plays bonus track, and only once per generation.
        let finish_gen1 = LocalAudioState {
            status: LocalPlaybackStatus::Idle,
            path: None,
            position_ms: 180_000,
            generation: 1,
            finished_generation: 1,
        };
        ctrl.handle_local_audio_state(&finish_gen1).await;
        ctrl.handle_local_audio_state(&finish_gen1).await;
        assert_eq!(
            ctrl.snapshot().current_track.unwrap().uri,
            "local:file:C:\\Music\\bonus.flac"
        );

        // Next resumes folder list at Local 2, then next goes to Local 3.
        ctrl.next().await.unwrap();
        assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 2");
        ctrl.next().await.unwrap();
        assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 3");

        // Enable context repeat -> wraps back to Local 1.
        ctrl.set_repeat(RepeatMode::Context).await.unwrap();
        ctrl.next().await.unwrap();
        assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 1");

        // Prev at start with context repeat wraps back to Local 3.
        ctrl.prev().await.unwrap();
        assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 3");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
