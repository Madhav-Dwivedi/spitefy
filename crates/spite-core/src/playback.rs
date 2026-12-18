use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use spite_api::{ApiError, PlayOffset, SpotifyApiClient, Track as ApiTrack};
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

/// Extension seam for Phase 4 Local Files audio engine (`spite-audio`).
pub trait LocalPlaybackBackend: Send + Sync {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>>;
    fn pause(&self) -> BoxFuture<'_, Result<(), String>>;
    fn resume(&self) -> BoxFuture<'_, Result<(), String>>;
    fn seek(&self, position_ms: u32) -> BoxFuture<'_, Result<(), String>>;
    fn set_volume(&self, volume: u8) -> BoxFuture<'_, Result<(), String>>;
    fn stop(&self) -> BoxFuture<'_, Result<(), String>>;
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
        if explicit_remote_selected && let Some(id) = preferred_remote_device_id {
            return RouteTarget::RemoteConnect {
                device_id: Some(id.to_owned()),
            };
        }
        return RouteTarget::Soloist {
            needs_activate: false,
        };
    }

    if soloist.logged_in && soloist.state == SoloistState::Ready {
        if explicit_remote_selected {
            let dev = match current_target {
                PlaybackTarget::RemoteConnect { device_id, .. } => Some(device_id.clone()),
                _ => preferred_remote_device_id.map(str::to_owned),
            };
            if dev.is_some() {
                return RouteTarget::RemoteConnect { device_id: dev };
            }
        }
        if !prefer_soloist_takeover && matches!(current_target, PlaybackTarget::RemoteConnect { .. }) {
            let dev = match current_target {
                PlaybackTarget::RemoteConnect { device_id, .. } => Some(device_id.clone()),
                _ => preferred_remote_device_id.map(str::to_owned),
            };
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
            local_backend: local_backend.unwrap_or_else(|| Arc::new(NoopLocalBackend)),
            snapshot_tx,
            queue_tx,
            preferred_remote_device_id: Mutex::new(None),
            explicit_remote_device: Mutex::new(false),
            connect_meta: Mutex::new(ConnectSessionMeta::default()),
            local_queued_uris: Mutex::new(Vec::new()),
            cmd_lock: AsyncMutex::new(()),
        })
    }

    pub fn connect_meta(&self) -> ConnectSessionMeta {
        self.connect_meta.lock().clone()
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
        let current_uri = self
            .snapshot_tx
            .borrow()
            .current_track
            .as_ref()
            .map(|t| t.uri.clone());
        let local_uris = self.prune_local_queued_uris(current_uri.as_deref(), &upcoming);
        self.queue_tx.send_modify(|q| {
            q.upcoming = upcoming;
            q.autoplay_uris = autoplay_uris;
            q.local_queued_uris = local_uris;
        });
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
    /// full Spotify Web API metadata without altering Soloist's queue order or `autoplay_uris`.
    pub fn hydrate_from_connect_queue(
        &self,
        currently_playing: Option<&ApiTrack>,
        queue: &[ApiTrack],
    ) {
        let cur_api = currently_playing.map(TrackRef::from_api_track);
        let queue_refs: Vec<TrackRef> = queue.iter().map(TrackRef::from_api_track).collect();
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

        self.snapshot_tx.send_if_modified(|cur| {
            let Some(ref existing) = cur.current_track else {
                return false;
            };
            if !existing.name.trim().is_empty() {
                return false;
            }
            let Some(hydrated) = find_hydrated(&existing.uri) else {
                return false;
            };
            let merged = merge_track_metadata(existing.clone(), Some(hydrated));
            if merged != *existing {
                cur.current_track = Some(merged);
                true
            } else {
                false
            }
        });

        self.queue_tx.send_if_modified(|q| {
            let mut changed = false;
            for tr in &mut q.upcoming {
                if !tr.name.trim().is_empty() {
                    continue;
                }
                if let Some(hydrated) = find_hydrated(&tr.uri) {
                    let merged = merge_track_metadata(tr.clone(), Some(hydrated));
                    if merged != *tr {
                        *tr = merged;
                        changed = true;
                    }
                }
            }
            changed
        });
    }

    /// Updates internal playback and queue snapshots from one inbound Soloist
    /// WebSocket event, returning `Some(TrackRef)` when a new track starts.
    pub fn apply_soloist_event(&self, event: &SoloistEvent) -> Option<TrackRef> {
        let mut new_track: Option<TrackRef> = None;

        match event {
            SoloistEvent::PlaybackState(snap) => {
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
                let existing_cur = self.snapshot_tx.borrow().current_track.clone();
                let maybe_track = TrackRef::from_soloist_entity(item)
                    .map(|t| merge_track_metadata(t, existing_cur.as_ref()));
                new_track = maybe_track.clone();
                self.snapshot_tx.send_modify(|cur| {
                    cur.current_track = maybe_track;
                    cur.position = SoloistPosition {
                        position_ms: 0,
                        timestamp_ms: 0,
                        speed: 1.0,
                    };
                });
            }
            SoloistEvent::PlaybackChanged { status } => {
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
                self.snapshot_tx.send_modify(|cur| {
                    cur.position = *position;
                });
            }
            SoloistEvent::VolumeChanged { volume } => {
                self.snapshot_tx.send_modify(|cur| {
                    cur.volume = *volume;
                });
            }
            SoloistEvent::DeviceChanged { is_active, .. } => {
                if *is_active {
                    *self.explicit_remote_device.lock() = false;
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
                self.snapshot_tx.send_modify(|cur| {
                    cur.context_uri = (!context.uri.is_empty()).then(|| context.uri.clone());
                    cur.context_name = (!context.name.is_empty()).then(|| context.name.clone());
                });
            }
            SoloistEvent::OptionsChanged { shuffle, repeat } => {
                self.snapshot_tx.send_modify(|cur| {
                    cur.shuffle = *shuffle;
                    cur.repeat = *repeat;
                });
            }
            SoloistEvent::QueueChanged { upcoming } => {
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
                let merged_items: Vec<TrackRef> = raw_items
                    .into_iter()
                    .map(|t| {
                        let existing = prev_items.iter().find(|prev| prev.uri == t.uri);
                        merge_track_metadata(t, existing)
                    })
                    .collect();
                let local_uris =
                    self.prune_local_queued_uris(current_uri.as_deref(), &merged_items);
                self.queue_tx.send_modify(|q| {
                    q.upcoming = merged_items;
                    q.autoplay_uris.retain(|uri| {
                        Some(uri.as_str()) != current_uri.as_deref()
                            && q.upcoming.iter().any(|t| t.uri == *uri)
                    });
                    q.local_queued_uris = local_uris;
                });
            }
            SoloistEvent::Disconnected => {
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
                    self.snapshot_tx.send_modify(|cur| {
                        cur.target = PlaybackTarget::Soloist;
                    });
                }
            }
            SoloistEvent::CommandResult { .. } | SoloistEvent::Error { .. } => {}
        }

        if let Some(ref track) = new_track
            && !track.name.trim().is_empty()
            && matches!(track.source, TrackSource::Spotify)
            && let Ok(json) = serde_json::to_string(track)
        {
            let ctx = self.snapshot_tx.borrow().context_uri.clone();
            if let Err(err) = self.store.record_play(&track.uri, &json, ctx.as_deref()) {
                log::debug!("failed to record play history: {err}");
            }
        }
        new_track
    }

    pub async fn refresh_connect_state(&self) -> Result<(), PlaybackError> {
        let Some(state) = self.api.player_state().await? else {
            *self.connect_meta.lock() = ConnectSessionMeta::default();
            return Ok(());
        };
        if let Some(dev_id) = state.device.id.clone() {
            *self.preferred_remote_device_id.lock() = Some(dev_id);
        }
        let context_uri = state
            .context
            .as_ref()
            .map(|c| c.uri.clone())
            .filter(|s| !s.is_empty());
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
        // Only overwrite snapshot when Soloist itself isn't actively driving local playback.
        let soloist_active = self.soloist.status().is_active;
        if !soloist_active {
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
                cur.current_track = track;
                cur.context_uri = context_uri;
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
        } else if let Some(ref item) = state.item
            && !item.name.trim().is_empty()
        {
            let hydrated = TrackRef::from_api_track(item);
            self.snapshot_tx.send_if_modified(|cur| {
                let Some(ref existing) = cur.current_track else {
                    return false;
                };
                if !existing.name.trim().is_empty() || existing.uri != hydrated.uri {
                    return false;
                }
                cur.current_track = Some(merge_track_metadata(existing.clone(), Some(&hydrated)));
                true
            });
        }
        Ok(())
    }

    fn resolve_route(&self, explicit_uri: Option<&str>, prefer_soloist_takeover: bool) -> RouteTarget {
        let cur = self.snapshot();
        let soloist = self.soloist.status();
        let preferred = self.preferred_remote_device_id.lock().clone();
        let explicit_remote = *self.explicit_remote_device.lock();
        let is_local = explicit_uri.is_some_and(|u| u.starts_with("local:") || u.contains("://") && !u.starts_with("spotify:"));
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

    async fn resolve_soloist_device_id(&self) -> Option<String> {
        if let Some(id) = self.soloist.device_id() {
            return Some(id);
        }
        let target_name = self.soloist.status().device_name;
        self.api.devices().await.ok().and_then(|devices| {
            devices
                .into_iter()
                .find(|d| d.name.eq_ignore_ascii_case(&target_name))
                .and_then(|d| d.id)
        })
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

    pub async fn play(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist.send_command(SoloistCommand::Play).await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
                self.api
                    .remote_play(device_id.as_deref(), None, None, None)
                    .await?;
                Ok(())
            }
            RouteTarget::Local => self
                .local_backend
                .resume()
                .await
                .map_err(PlaybackError::Unavailable),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_uri(&self, uri: &str) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                self.soloist
                    .send_command(SoloistCommand::PlayUri(uri.to_owned()))
                    .await?;
                Ok(())
            }
            RouteTarget::RemoteConnect { device_id } => {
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
            RouteTarget::Local => self
                .local_backend
                .play_local(uri)
                .await
                .map_err(PlaybackError::Unavailable),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn play_context(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<&str>,
    ) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(context_uri), true) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                let dev_id = self.resolve_soloist_device_id().await;
                match self
                    .api
                    .remote_play_with_offset(
                        dev_id.as_deref(),
                        Some(context_uri),
                        None,
                        offset.as_ref(),
                        None,
                    )
                    .await
                {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        log::warn!(
                            "Web API play_context failed ({err}); falling back to Soloist PlayUri"
                        );
                        let target = fallback_track_uri.unwrap_or(context_uri);
                        self.soloist
                            .send_command(SoloistCommand::PlayUri(target.to_owned()))
                            .await?;
                        Ok(())
                    }
                }
            }
            RouteTarget::RemoteConnect { device_id } => {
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
                if let Some(fb) = fallback_track_uri {
                    self.local_backend
                        .play_local(fb)
                        .await
                        .map_err(PlaybackError::Unavailable)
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
        let window_start = if idx >= 50 { idx } else { 0 };
        let window_refs: Vec<&str> = uris[window_start..]
            .iter()
            .take(50)
            .map(String::as_str)
            .collect();
        let rel_pos = PlayOffset::Position((idx - window_start) as u32);

        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(&uris[idx]), true) {
            RouteTarget::Soloist { needs_activate } => {
                if needs_activate {
                    self.ensure_soloist_active().await?;
                }
                let dev_id = self.resolve_soloist_device_id().await;
                match self
                    .api
                    .remote_play_with_offset(
                        dev_id.as_deref(),
                        None,
                        Some(&window_refs),
                        Some(&rel_pos),
                        None,
                    )
                    .await
                {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        log::warn!(
                            "Web API play_track_list failed ({err}); falling back to Soloist PlayUri"
                        );
                        self.soloist
                            .send_command(SoloistCommand::PlayUri(uris[idx].clone()))
                            .await?;
                        Ok(())
                    }
                }
            }
            RouteTarget::RemoteConnect { device_id } => {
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
            RouteTarget::Local => self
                .local_backend
                .play_local(&uris[idx])
                .await
                .map_err(PlaybackError::Unavailable),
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
            RouteTarget::Local => self
                .local_backend
                .pause()
                .await
                .map_err(PlaybackError::Unavailable),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn next(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => Err(PlaybackError::Unavailable(
                "Local queue advancement not wired yet.".to_owned(),
            )),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn prev(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => Err(PlaybackError::Unavailable(
                "Local queue previous track not wired yet.".to_owned(),
            )),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn seek(&self, position_ms: u32) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => self
                .local_backend
                .seek(position_ms)
                .await
                .map_err(PlaybackError::Unavailable),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_volume(&self, volume: u8) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        let vol = volume.min(100);
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => self
                .local_backend
                .set_volume(vol)
                .await
                .map_err(PlaybackError::Unavailable),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_shuffle(&self, enabled: bool) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => Ok(()),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn set_repeat(&self, mode: RepeatMode) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None, true) {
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
            RouteTarget::Local => Ok(()),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        }
    }

    pub async fn deactivate_soloist(&self) -> Result<(), PlaybackError> {
        let _cmd = self.cmd_lock.lock().await;
        self.wait_if_soloist_starting().await;
        if self.soloist.status().is_active {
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
            RouteTarget::Local => Err(PlaybackError::Unavailable(
                "Local queue insertion not wired yet.".to_owned(),
            )),
            RouteTarget::Unavailable(msg) => Err(PlaybackError::Unavailable(msg.to_owned())),
        };
        if res.is_ok() && !is_autoplay {
            self.record_local_queued_uri(uri);
        }
        res
    }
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

        let _ = std::fs::remove_dir_all(&dir);
    }
}
