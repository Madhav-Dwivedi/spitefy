mod advance;
mod commands;
mod listening;
mod local;
pub mod queue;
mod routing;
mod state;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use parking_lot::Mutex;
use spite_api::{ApiError, SpotifyApiClient};
use spite_audio::{LocalAudioEngine, LocalAudioState};
use spite_soloist::{RepeatMode, SoloistError, SoloistManager};
use spite_store::Store;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::jam::ConnectSessionMeta;
use crate::model::{PlaybackSnapshot, PlaybackStatus, PlaybackTarget, QueueSnapshot, TrackRef};

pub use queue::VirtualQueue;
pub(crate) use routing::soloist_id;
pub use routing::{RouteTarget, choose_route};

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Soloist(#[from] SoloistError),
    #[error(transparent)]
    SpotifyApi(#[from] ApiError),
}

/// True for URIs played by the local audio backend instead of Spotify.
pub fn is_local_uri(uri: &str) -> bool {
    uri.starts_with("local:") || (uri.contains("://") && !uri.starts_with("spotify:"))
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Extension seam for Local Files audio engine (`spite-audio`).
pub trait LocalPlaybackBackend: Send + Sync {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>>;
    fn play_local_with_crossfade(
        &self,
        uri_or_path: &str,
        _crossfade_ms: Option<u32>,
    ) -> BoxFuture<'_, Result<(), String>> {
        self.play_local(uri_or_path)
    }
    fn pause(&self) -> BoxFuture<'_, Result<(), String>>;
    fn resume(&self) -> BoxFuture<'_, Result<(), String>>;
    fn seek(&self, position_ms: u32) -> BoxFuture<'_, Result<(), String>>;
    fn set_volume(&self, volume: u8) -> BoxFuture<'_, Result<(), String>>;
    fn stop(&self) -> BoxFuture<'_, Result<(), String>>;
    fn set_eq_config(&self, _cfg: spite_audio::EqConfig) {}
    fn set_output_device(&self, _name: Option<String>) {}
    fn queue_next_gapless(&self, _uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Err("gapless queue not supported by backend".to_owned()) })
    }
    fn clear_queued_next(&self) {}
    fn set_crossfade_secs(&self, _secs: u8) {}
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
        self.play_local_with_crossfade(uri_or_path, None)
    }

    fn play_local_with_crossfade(
        &self,
        uri_or_path: &str,
        crossfade_ms: Option<u32>,
    ) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        let uri = uri_or_path.to_owned();
        let vol = self.volume.load(Ordering::Relaxed);
        Box::pin(async move { engine.play_with_crossfade(&uri, vol, crossfade_ms).await })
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

    fn set_eq_config(&self, cfg: spite_audio::EqConfig) {
        self.engine.set_eq_config(cfg);
    }

    fn set_output_device(&self, name: Option<String>) {
        if let Err(err) = self.engine.set_output_device(name) {
            log::warn!("could not switch local audio device: {err}");
        }
    }

    fn queue_next_gapless(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
        let engine = Arc::clone(&self.engine);
        let uri = uri_or_path.to_owned();
        Box::pin(async move { engine.queue_next_gapless(&uri).await })
    }

    fn clear_queued_next(&self) {
        self.engine.clear_queued_next();
    }

    fn set_crossfade_secs(&self, secs: u8) {
        self.engine.set_crossfade_secs(secs);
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

type GaplessQueued = (TrackRef, bool, Option<usize>, u64);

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
    local_shuffle: Mutex<bool>,
    local_repeat: Mutex<RepeatMode>,
    local_generation_handled: Mutex<u64>,
    virtual_queue: Mutex<VirtualQueue>,
    /// The head of `virtual_queue` was already given to Soloist for this track.
    handed_to_soloist: Mutex<bool>,
    /// Soloist was paused so queued local files could play; continue it afterwards.
    resume_soloist_after_local: Mutex<bool>,
    /// Spotify track that interrupts the local list in `local_queue`; the list goes on after it.
    local_list_bridge: Mutex<Option<String>>,
    /// Next Spotify track already placed in Soloist's queue for the current track's end.
    pending_local_list_bridge: Mutex<Option<String>>,
    local_started_at: Mutex<Option<Instant>>,
    listen: Mutex<Option<listening::Listen>>,
    /// Volume of spitefy's own output (Soloist and local files, not remote speakers).
    own_volume: AtomicU8,
    local_gapless_enabled: AtomicBool,
    local_crossfade_secs: AtomicU8,
    /// Pre-queued next local track for sample-accurate gapless promotion:
    /// `(track, from_virtual_queue, next_list_idx, queued_at_generation)`.
    gapless_queued: Mutex<Option<GaplessQueued>>,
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
            local_shuffle: Mutex::new(false),
            local_repeat: Mutex::new(RepeatMode::Off),
            local_generation_handled: Mutex::new(0),
            virtual_queue: Mutex::new(VirtualQueue::default()),
            handed_to_soloist: Mutex::new(false),
            resume_soloist_after_local: Mutex::new(false),
            local_list_bridge: Mutex::new(None),
            pending_local_list_bridge: Mutex::new(None),
            local_started_at: Mutex::new(None),
            listen: Mutex::new(None),
            own_volume: AtomicU8::new(85),
            local_gapless_enabled: AtomicBool::new(true),
            local_crossfade_secs: AtomicU8::new(0),
            gapless_queued: Mutex::new(None),
            cmd_lock: AsyncMutex::new(()),
        })
    }

    pub fn set_local_gapless(&self, enabled: bool) {
        self.local_gapless_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            *self.gapless_queued.lock() = None;
            self.local_backend.clear_queued_next();
        }
    }

    pub fn set_local_crossfade_secs(&self, secs: u8) {
        let clamped = secs.min(12);
        self.local_crossfade_secs.store(clamped, Ordering::Relaxed);
        self.local_backend.set_crossfade_secs(clamped);
        if clamped > 0 {
            *self.gapless_queued.lock() = None;
            self.local_backend.clear_queued_next();
        }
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

    pub fn set_local_eq(&self, cfg: spite_audio::EqConfig) {
        self.local_backend.set_eq_config(cfg);
    }

    pub fn set_local_output_device(&self, name: Option<String>) {
        self.local_backend.set_output_device(name);
    }

    /// Restores the saved volume before anything has played.
    pub fn restore_volume(&self, volume: u8) {
        self.set_own_volume(volume);
        self.snapshot_tx
            .send_modify(|cur| cur.volume = volume.min(100));
    }

    pub fn own_volume(&self) -> u8 {
        self.own_volume.load(Ordering::Relaxed)
    }

    pub(crate) fn set_own_volume(&self, volume: u8) {
        let volume = volume.min(100);
        self.own_volume.store(volume, Ordering::Relaxed);
        self.soloist.set_initial_volume(volume);
    }

    /// True while a local file is loaded, whether playing or paused. Spotify state
    /// must not overwrite the snapshot during that time.
    pub fn is_local_session(&self) -> bool {
        let snap = self.snapshot_tx.borrow();
        matches!(snap.target, PlaybackTarget::Local) && snap.status != PlaybackStatus::Idle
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
        if self.is_local_session() {
            return;
        }
        self.virtual_queue.lock().yield_to_remote();
        *self.soloist_base_queue.lock() = Vec::new();
        *self.remote_base_queue.lock() = upcoming;
        *self.extended_connect_tail.lock() = Vec::new();
        self.queue_tx.send_modify(|q| {
            q.autoplay_uris = autoplay_uris;
        });
        self.refresh_context_lookahead_from_store();
    }

    pub(super) fn invalidate_gapless_queued(&self) {
        if self.gapless_queued.lock().take().is_some() {
            self.local_backend.clear_queued_next();
        }
    }

    pub fn play_next(&self, track: TrackRef) {
        self.virtual_queue.lock().play_next(track);
        self.invalidate_gapless_queued();
        self.refresh_virtual_queue_view();
    }

    pub fn queue_virtual_append(&self, track: TrackRef) {
        self.virtual_queue.lock().append(track);
        self.invalidate_gapless_queued();
        self.refresh_virtual_queue_view();
    }

    pub fn queue_reorder(&self, from: usize, to: usize) -> bool {
        let changed = self.virtual_queue.lock().reorder(from, to);
        if changed {
            self.invalidate_gapless_queued();
            self.refresh_virtual_queue_view();
        }
        changed
    }

    /// Drops the Up Next items before `index`, so that `next()` plays that one. Returns false
    /// when `index` is not the Up Next item with this URI.
    pub fn queue_skip_to(&self, index: usize, uri: &str) -> bool {
        let mut queue = self.virtual_queue.lock();
        if queue.items().get(index).is_none_or(|t| t.uri != uri) {
            return false;
        }
        for _ in 0..index {
            queue.remove(0);
        }
        drop(queue);
        *self.handed_to_soloist.lock() = false;
        self.invalidate_gapless_queued();
        true
    }

    pub fn queue_remove(&self, index: usize) -> bool {
        let removed = self.virtual_queue.lock().remove(index).is_some();
        if removed {
            self.invalidate_gapless_queued();
            self.refresh_virtual_queue_view();
        }
        removed
    }

    pub fn queue_clear_up_next(&self) {
        self.virtual_queue.lock().clear();
        self.invalidate_gapless_queued();
        self.refresh_virtual_queue_view();
    }

    fn refresh_virtual_queue_view(&self) {
        if matches!(self.snapshot_tx.borrow().target, PlaybackTarget::Local) {
            self.rebuild_local_queue_snapshot();
        } else {
            self.rebuild_upcoming_queue();
        }
    }
}
