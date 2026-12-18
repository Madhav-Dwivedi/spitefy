use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use spite_api::{ApiError, SpotifyApiClient};
use spite_soloist::{
    RepeatMode, SoloistCommand, SoloistError, SoloistEvent, SoloistManager, SoloistPosition,
    SoloistState, SoloistStatus,
};
use spite_store::Store;
use thiserror::Error;
use tokio::sync::watch;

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
) -> RouteTarget {
    if is_local_uri || matches!(current_target, PlaybackTarget::Local) {
        return RouteTarget::Local;
    }

    if soloist.logged_in && soloist.is_active {
        return RouteTarget::Soloist {
            needs_activate: false,
        };
    }

    if soloist.logged_in && soloist.state == SoloistState::Ready {
        if !explicit_spotify_uri
            && explicit_remote_selected
            && matches!(current_target, PlaybackTarget::RemoteConnect { .. })
        {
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

    if matches!(current_target, PlaybackTarget::RemoteConnect { .. }) && !explicit_spotify_uri {
        let dev = match current_target {
            PlaybackTarget::RemoteConnect { device_id, .. } => Some(device_id.clone()),
            _ => preferred_remote_device_id.map(str::to_owned),
        };
        return RouteTarget::RemoteConnect { device_id: dev };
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
        })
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

    /// Updates internal playback and queue snapshots from one inbound Soloist
    /// WebSocket event, returning `Some(TrackRef)` when a new track starts.
    pub fn apply_soloist_event(&self, event: &SoloistEvent) -> Option<TrackRef> {
        let mut new_track: Option<TrackRef> = None;

        match event {
            SoloistEvent::PlaybackState(snap) => {
                let maybe_track = TrackRef::from_soloist_entity(&snap.item);
                let prev_uri = self
                    .snapshot_tx
                    .borrow()
                    .current_track
                    .as_ref()
                    .map(|t| t.uri.clone());
                if let Some(ref t) = maybe_track
                    && prev_uri.as_deref() != Some(t.uri.as_str())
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
                let maybe_track = TrackRef::from_soloist_entity(item);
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
                    cur.status = PlaybackStatus::from_soloist(status);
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
                let items = upcoming
                    .iter()
                    .filter_map(TrackRef::from_soloist_entity)
                    .collect();
                self.queue_tx.send_replace(QueueSnapshot { upcoming: items });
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
            return Ok(());
        };
        if let Some(dev_id) = state.device.id.clone() {
            *self.preferred_remote_device_id.lock() = Some(dev_id);
        }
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
                cur.position = SoloistPosition {
                    position_ms: state.progress_ms.unwrap_or(0),
                    timestamp_ms: 0,
                    speed: 1.0,
                };
                cur.volume = state.device.volume_percent.unwrap_or(cur.volume);
                cur.shuffle = state.shuffle_state;
                cur.repeat = RepeatMode::from_wire(Some(state.repeat_state.as_str()));
            });
        }
        Ok(())
    }

    fn resolve_route(&self, explicit_uri: Option<&str>) -> RouteTarget {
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
        )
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(uri)) {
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

    pub async fn pause(&self) -> Result<(), PlaybackError> {
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        let vol = volume.min(100);
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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
        self.wait_if_soloist_starting().await;
        match self.resolve_route(None) {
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

    pub async fn add_to_queue(&self, uri: &str) -> Result<(), PlaybackError> {
        self.wait_if_soloist_starting().await;
        match self.resolve_route(Some(uri)) {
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
        }
    }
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
            device_name: "spite-fy".into(),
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
                false
            ),
            RouteTarget::Soloist {
                needs_activate: false
            }
        );

        let ready_inactive = soloist_status(true, false, SoloistState::Ready);
        assert_eq!(
            choose_route(&PlaybackTarget::None, &ready_inactive, true, false, None, false),
            RouteTarget::Soloist {
                needs_activate: true
            }
        );

        let remote_target = PlaybackTarget::RemoteConnect {
            device_id: "speaker-1".into(),
            device_name: "Kitchen".into(),
        };
        // Passive RemoteConnect (not explicitly selected) prefers ready Soloist.
        assert_eq!(
            choose_route(&remote_target, &ready_inactive, false, false, None, false),
            RouteTarget::Soloist {
                needs_activate: true
            }
        );
        // Explicitly selected RemoteConnect stays on the remote speaker until explicit URI or user switch.
        assert_eq!(
            choose_route(&remote_target, &ready_inactive, false, false, None, true),
            RouteTarget::RemoteConnect {
                device_id: Some("speaker-1".into())
            }
        );

        let unpaired = soloist_status(false, false, SoloistState::NeedsPairing);
        assert!(matches!(
            choose_route(&PlaybackTarget::None, &unpaired, true, false, None, false),
            RouteTarget::Unavailable(_)
        ));
    }
}
