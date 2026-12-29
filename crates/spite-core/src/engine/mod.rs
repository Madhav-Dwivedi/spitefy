mod catalog;
mod discovery;
mod integrations;
mod watchers;

pub use integrations::StorageUsageSummary;

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use spite_api::{ApiError, AuthStart, PlayOffset, SpotifyApiClient, SpotifyAuth};
use spite_discovery::{DiscoveryEngine, DiscoveryError};
use spite_soloist::{RepeatMode, SoloistConfig, SoloistError, SoloistManager};
use spite_store::{AppPaths, AppSettings, Store, StoreError};
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, broadcast, watch};
use tokio::task::JoinHandle;

use crate::autoplay::AutoplayCoordinator;
use crate::discord::DiscordRpcManager;
use crate::jam::JamCoordinator;
use crate::model::{
    AlbumSummary, AppState, PlaybackSnapshot, PlaylistSummary, TrackRef,
};
use crate::playback::{LocalPlaybackBackend, PlaybackController, PlaybackError};
use crate::scrobble::ScrobbleManager;

/// Enough raw plays for a full year of listening stats (about 10 MB).
const PLAY_HISTORY_LIMIT: usize = 100_000;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Soloist(#[from] SoloistError),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    #[error(transparent)]
    Playback(#[from] PlaybackError),
    #[error("{0}")]
    Message(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagedList<T> {
    pub items: Vec<T>,
    pub total: u32,
    pub next_offset: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOverview {
    pub playlists: Vec<PlaylistSummary>,
    pub saved_albums: Vec<AlbumSummary>,
    pub saved_tracks: Vec<TrackRef>,
    pub followed_artists: Vec<crate::model::ArtistSummary>,
    #[serde(default)]
    pub playlists_total: u32,
    #[serde(default)]
    pub saved_albums_total: u32,
    #[serde(default)]
    pub saved_tracks_total: u32,
    #[serde(default)]
    pub artists_next_after: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AppCommand {
    ConfigureClientId(String),
    StartAuth,
    CancelAuth,
    DisconnectAuth,
    SaveSoloistKey(String),
    ClearSoloistKey,
    SetSoloistEnabled(bool),
    RestartSoloist,
    Play,
    PlayUri(String),
    PlayContext {
        context_uri: String,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<String>,
    },
    PlayTrackList {
        uris: Vec<String>,
        start_index: usize,
    },
    PlayLocalTracks {
        tracks: Vec<TrackRef>,
        start_index: usize,
    },
    Pause,
    Next,
    Prev,
    Seek(u32),
    SetVolume(u8),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    AddToQueue(String),
    DeactivateSoloist,
    TransferDevice { device_id: String, play: bool },
}

#[derive(Clone, Debug)]
pub enum AppEvent {
    TrackChanged(TrackRef),
    PlaybackUpdated(PlaybackSnapshot),
    AuthUpdated(spite_api::AuthStatus),
    SoloistUpdated(spite_soloist::SoloistStatus),
    Toast(String),
    Error(String),
}

/// Top-level application engine owning auth, Soloist, Spotify API, SQLite
/// store, discovery engine, lyrics HTTP client, and unified playback controller.
pub struct AppEngine {
    paths: AppPaths,
    store: Arc<Store>,
    settings: Mutex<AppSettings>,
    auth: Arc<SpotifyAuth>,
    api: Arc<SpotifyApiClient>,
    soloist: Arc<SoloistManager>,
    discovery: Arc<DiscoveryEngine>,
    playback: Arc<PlaybackController>,
    autoplay: Arc<AutoplayCoordinator>,
    jam: Arc<JamCoordinator>,
    scrobble: Arc<ScrobbleManager>,
    discord: Arc<DiscordRpcManager>,
    lyrics_http: reqwest::Client,
    home_mix_lock: AsyncMutex<()>,
    state_tx: watch::Sender<AppState>,
    events_tx: broadcast::Sender<AppEvent>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    last_stats_refresh: Mutex<Instant>,
    sync_lock: Mutex<()>,
    local_watcher: Mutex<Option<spite_audio::LocalFolderWatcher>>,
}

impl AppEngine {
    /// Boots the full backend runtime for `paths`, restoring settings and
    /// wiring reactive background subscriptions without blocking on network calls.
    pub fn boot(
        paths: AppPaths,
        local_backend: Option<Arc<dyn LocalPlaybackBackend>>,
    ) -> Result<Arc<Self>, AppError> {
        if let Err(err) = paths.ensure_dirs() {
            return Err(AppError::Store(StoreError::Io(err)));
        }
        let store = Store::open(&paths.db_path)?;
        let _ = store.purge_expired_cache();
        let _ = store.prune_play_history(PLAY_HISTORY_LIMIT);
        let settings = AppSettings::load_or_default(&paths.settings_path);
        apply_proxy_env(&settings);
        let auth = SpotifyAuth::new(settings.spotify_client_id.clone());
        let api = SpotifyApiClient::new(Arc::clone(&auth));
        let lyrics_http = reqwest::Client::builder()
            .user_agent("spitefy/0.2.0")
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let mut soloist_cfg = SoloistConfig::new(paths.soloist_root.clone());
        soloist_cfg.cache_limit_mb = settings.soloist_cache_limit_mb;
        soloist_cfg.initial_volume = settings.volume;
        let soloist = SoloistManager::new(soloist_cfg);

        let discovery = DiscoveryEngine::new(Arc::clone(&api), Arc::clone(&store));
        let playback = PlaybackController::new(
            Arc::clone(&soloist),
            Arc::clone(&api),
            Arc::clone(&store),
            local_backend,
        );
        playback.set_local_eq(spite_audio::EqConfig {
            enabled: settings.local_eq.enabled,
            bands_db: settings.local_eq.bands_db,
            preamp_db: settings.local_eq.preamp_db,
            replaygain_enabled: settings.local_eq.replaygain_enabled,
            normalization_level: spite_audio::NormalizationLevel::from_key(
                &settings.normalization_level,
            ),
            mono_downmix: settings.mono_audio,
        });
        playback.set_local_gapless(settings.gapless_playback);
        playback.set_local_crossfade_secs(settings.crossfade_secs);
        playback.set_local_output_device(settings.audio_output_device_id.clone());
        playback.restore_volume(settings.volume);
        let initial_watch_dirs: Vec<std::path::PathBuf> = settings
            .local_music_dirs
            .iter()
            .filter(|d| !d.trim().is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        let initial_watcher = if initial_watch_dirs.is_empty() {
            None
        } else {
            Some(spite_audio::LocalFolderWatcher::start(&initial_watch_dirs))
        };
        let autoplay = Arc::new(AutoplayCoordinator::new(settings.autoplay_enabled));
        let jam = Arc::new(JamCoordinator::new());
        let scrobble = ScrobbleManager::new(
            settings.scrobble_listenbrainz,
            settings.scrobble_lastfm,
            settings.lastfm_api_key.clone(),
        );
        let discord = DiscordRpcManager::new(
            settings.discord_rpc_enabled,
            settings.discord_client_id.clone(),
        );

        let pb_snap = playback.snapshot();
        let sol_snap = soloist.status();
        let initial_jam = jam.snapshot(&pb_snap, &sol_snap, &playback.connect_meta());
        let initial_state = AppState {
            auth: auth.status(),
            soloist: sol_snap,
            playback: pb_snap,
            queue: playback.queue(),
            devices: Vec::new(),
            settings: settings.clone(),
            store_stats: store.stats().unwrap_or_default(),
            autoplay: autoplay.state(),
            jam: initial_jam,
            scrobble: scrobble.status(),
            discord: discord.status(),
        };
        let (state_tx, _) = watch::channel(initial_state);
        let (events_tx, _) = broadcast::channel(128);

        let engine = Arc::new(Self {
            paths,
            store,
            settings: Mutex::new(settings),
            auth,
            api,
            soloist,
            discovery,
            playback,
            autoplay,
            jam,
            scrobble,
            discord,
            lyrics_http,
            home_mix_lock: AsyncMutex::new(()),
            state_tx,
            events_tx,
            tasks: Mutex::new(Vec::new()),
            last_stats_refresh: Mutex::new(Instant::now()),
            sync_lock: Mutex::new(()),
            local_watcher: Mutex::new(initial_watcher),
        });
        engine.spawn_watchers();
        Ok(engine)
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn auth(&self) -> &Arc<SpotifyAuth> {
        &self.auth
    }

    pub fn api(&self) -> &Arc<SpotifyApiClient> {
        &self.api
    }

    pub fn soloist(&self) -> &Arc<SoloistManager> {
        &self.soloist
    }

    pub fn discovery(&self) -> &Arc<DiscoveryEngine> {
        &self.discovery
    }

    pub fn playback(&self) -> &Arc<PlaybackController> {
        &self.playback
    }

    pub fn state(&self) -> AppState {
        self.state_tx.borrow().clone()
    }

    pub fn subscribe_state(&self) -> watch::Receiver<AppState> {
        self.state_tx.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<AppEvent> {
        self.events_tx.subscribe()
    }

    pub fn settings(&self) -> AppSettings {
        self.settings.lock().clone()
    }

    pub fn save_settings(
        &self,
        mutate: impl FnOnce(&mut AppSettings),
    ) -> Result<AppSettings, AppError> {
        let updated = {
            let mut settings = self.settings.lock();
            mutate(&mut settings);
            settings.save_atomic(&self.paths.settings_path)?;
            settings.clone()
        };
        self.sync_state();
        Ok(updated)
    }

    /// Remembers the volume for the next launch. Called periodically rather than per change,
    /// because dragging the slider would rewrite the settings file many times a second.
    pub(super) fn persist_volume(&self) {
        let volume = self.playback.own_volume();
        if self.settings.lock().volume != volume
            && let Err(err) = self.save_settings(|s| s.volume = volume)
        {
            log::debug!("could not save volume: {err}");
        }
    }

    /// Restores keyring tokens & probes the Soloist binary/key asynchronously.
    pub async fn restore(&self) -> AppState {
        let _ = self.auth.restore_session().await;
        let _ = self.soloist.refresh_probe().await;
        self.scrobble.restore_secrets().await;
        self.sync_state();
        self.state()
    }

    pub async fn configure_client_id(&self, client_id: &str) -> Result<(), AppError> {
        let status = self
            .auth
            .configure_client_id(client_id)
            .await
            .map_err(AppError::Message)?;
        {
            let mut settings = self.settings.lock();
            settings.spotify_client_id = status.client_id;
            settings.save_atomic(&self.paths.settings_path)?;
        }
        self.sync_state();
        Ok(())
    }

    pub async fn start_auth(&self) -> Result<AuthStart, AppError> {
        self.auth
            .start_authorization()
            .await
            .map_err(AppError::Message)
    }

    pub async fn start_auth_with_client_id(
        self: &Arc<Self>,
        client_id: Option<&str>,
    ) -> Result<AuthStart, AppError> {
        if let Some(raw) = client_id {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                self.configure_client_id(trimmed).await?;
            }
        }
        self.start_auth().await
    }

    pub async fn cancel_auth(&self) {
        let _ = self.auth.cancel_authorization().await;
    }

    pub async fn disconnect_auth(&self) -> Result<(), AppError> {
        self.auth.disconnect().await.map_err(AppError::Message)?;
        self.store.clear_account_cache()?;
        Ok(())
    }

    pub async fn dispatch(self: &Arc<Self>, command: AppCommand) {
        let res: Result<(), AppError> = match command {
            AppCommand::ConfigureClientId(id) => self.configure_client_id(&id).await,
            AppCommand::StartAuth => self.start_auth().await.map(|_| ()),
            AppCommand::CancelAuth => {
                self.cancel_auth().await;
                Ok(())
            }
            AppCommand::DisconnectAuth => self.disconnect_auth().await,
            AppCommand::SaveSoloistKey(key) => self
                .soloist
                .save_api_key(&key)
                .await
                .map(|_| ())
                .map_err(AppError::from),
            AppCommand::ClearSoloistKey => self
                .soloist
                .clear_api_key()
                .await
                .map(|_| ())
                .map_err(AppError::from),
            AppCommand::SetSoloistEnabled(enabled) => {
                {
                    let mut settings = self.settings.lock();
                    settings.soloist_enabled = enabled;
                    if let Err(err) = settings.save_atomic(&self.paths.settings_path) {
                        let _ = self.events_tx.send(AppEvent::Error(err.to_string()));
                    }
                }
                let _ = self.soloist.set_enabled(enabled).await;
                Ok(())
            }
            AppCommand::RestartSoloist => {
                let _ = self.soloist.restart().await;
                Ok(())
            }
            AppCommand::Play => self.playback.play().await.map_err(AppError::from),
            AppCommand::PlayUri(uri) => {
                self.on_manual_play_reset();
                self.playback.play_uri(&uri).await.map_err(AppError::from)
            }
            AppCommand::PlayContext {
                context_uri,
                offset,
                fallback_track_uri,
            } => {
                self.on_manual_play_reset();
                self.playback
                    .play_context(&context_uri, offset, fallback_track_uri.as_deref())
                    .await
                    .map_err(AppError::from)
            }
            AppCommand::PlayTrackList { uris, start_index } => {
                self.on_manual_play_reset();
                self.playback
                    .play_track_list(&uris, start_index)
                    .await
                    .map_err(AppError::from)
            }
            AppCommand::PlayLocalTracks {
                tracks,
                start_index,
            } => {
                self.on_manual_play_reset();
                self.playback
                    .play_local_track_list(tracks, start_index)
                    .await
                    .map_err(AppError::from)
            }
            AppCommand::Pause => self.playback.pause().await.map_err(AppError::from),
            AppCommand::Next => self.playback.next().await.map_err(AppError::from),
            AppCommand::Prev => self.playback.prev().await.map_err(AppError::from),
            AppCommand::Seek(ms) => self.playback.seek(ms).await.map_err(AppError::from),
            AppCommand::SetVolume(vol) => self.playback.set_volume(vol).await.map_err(AppError::from),
            AppCommand::SetShuffle(enabled) => self
                .playback
                .set_shuffle(enabled)
                .await
                .map_err(AppError::from),
            AppCommand::SetRepeat(mode) => {
                self.playback.set_repeat(mode).await.map_err(AppError::from)
            }
            AppCommand::AddToQueue(uri) => self.add_to_queue(&uri).await,
            AppCommand::DeactivateSoloist => self.deactivate_soloist().await,
            AppCommand::TransferDevice { device_id, play } => {
                self.transfer_device(&device_id, play).await
            }
        };
        if let Err(err) = res {
            let _ = self.events_tx.send(AppEvent::Error(err.to_string()));
        }
    }

    pub async fn shutdown(&self) {
        self.auth.cancel_authorization().await;
        self.persist_volume();
        self.discord.trigger_shutdown();
        self.playback.stop_local_playback().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        self.soloist.shutdown().await;
        for handle in self.tasks.lock().drain(..) {
            handle.abort();
        }
    }

    pub(super) fn refresh_stats_now(&self) {
        if let Ok(stats) = self.store.stats() {
            *self.last_stats_refresh.lock() = Instant::now();
            self.state_tx.send_if_modified(|s| {
                if s.store_stats != stats {
                    s.store_stats = stats;
                    true
                } else {
                    false
                }
            });
        }
    }

    pub(super) fn sync_state(&self) {
        let _sync = self.sync_lock.lock();
        let auth = self.auth.status();
        let soloist = self.soloist.status();
        let playback = self.playback.snapshot();
        let queue = self.playback.queue();
        let settings = self.settings.lock().clone();
        let jam = self
            .jam
            .snapshot(&playback, &soloist, &self.playback.connect_meta());
        let autoplay = self.autoplay.set_jam_suppressed(jam.is_active());
        let scrobble = self.scrobble.status();
        let discord = self.discord.status();
        let maybe_stats = {
            let mut last = self.last_stats_refresh.lock();
            if last.elapsed() >= Duration::from_secs(30) {
                *last = Instant::now();
                self.store.stats().ok()
            } else {
                None
            }
        };

        self.state_tx.send_if_modified(|s| {
            let mut changed = false;
            if s.auth != auth {
                s.auth = auth;
                changed = true;
            }
            if s.soloist != soloist {
                s.soloist = soloist;
                changed = true;
            }
            if s.playback != playback {
                s.playback = playback;
                changed = true;
            }
            if s.queue != queue {
                s.queue = queue;
                changed = true;
            }
            if s.settings != settings {
                s.settings = settings;
                changed = true;
            }
            if s.autoplay != autoplay {
                s.autoplay = autoplay;
                changed = true;
            }
            if s.jam != jam {
                s.jam = jam;
                changed = true;
            }
            if s.scrobble != scrobble {
                s.scrobble = scrobble;
                changed = true;
            }
            if s.discord != discord {
                s.discord = discord;
                changed = true;
            }
            if let Some(stats) = maybe_stats
                && s.store_stats != stats
            {
                s.store_stats = stats;
                changed = true;
            }
            changed
        });
    }
}

/// Applies user-configured HTTP/SOCKS5 proxy settings to process env vars at boot
/// so all `reqwest` clients (`system-proxy` + `socks`) honor the choice uniformly.
fn apply_proxy_env(settings: &AppSettings) {
    match settings.proxy_mode.trim().to_ascii_lowercase().as_str() {
        "manual" => {
            let url = settings.proxy_url.trim();
            if spite_store::validate_proxy_config("manual", url).is_ok() {
                // SAFETY: called once during `AppEngine::boot` before spawning worker threads.
                unsafe {
                    std::env::set_var("HTTP_PROXY", url);
                    std::env::set_var("HTTPS_PROXY", url);
                    std::env::set_var("ALL_PROXY", url);
                }
            }
        }
        "none" => {
            // SAFETY: called once during `AppEngine::boot` before spawning worker threads.
            unsafe {
                std::env::set_var("NO_PROXY", "*");
                std::env::remove_var("HTTP_PROXY");
                std::env::remove_var("HTTPS_PROXY");
                std::env::remove_var("ALL_PROXY");
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spite_soloist::{SoloistEntity, SoloistEvent, SoloistSnapshot};

    #[tokio::test]
    async fn engine_boots_in_temp_dir_and_tracks_playback_events() {
        let dir = std::env::temp_dir().join(format!("spite_core_boot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::in_dir(dir.clone());
        let engine = AppEngine::boot(paths, None).unwrap();

        let snap_event = SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
            status: "playing".into(),
            item: SoloistEntity {
                uri: "spotify:track:t123".into(),
                name: "Test Anthem".into(),
                creator_names: vec!["Artist".into()],
                duration_ms: 195_000,
                ..SoloistEntity::default()
            },
            is_active: true,
            volume: 80,
            repeat: RepeatMode::Context,
            ..SoloistSnapshot::default()
        }));
        let changed = engine.playback().apply_soloist_event(&snap_event);
        assert_eq!(changed.as_ref().unwrap().name, "Test Anthem");
        assert_eq!(engine.playback().snapshot().volume, 80);
        assert_eq!(engine.store().recent_history(5).unwrap().len(), 1);

        engine.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn save_settings_persists_atomically_and_updates_state() {
        let dir = std::env::temp_dir().join(format!("spite_core_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::in_dir(dir.clone());
        let engine = AppEngine::boot(paths.clone(), None).unwrap();

        let updated = engine
            .save_settings(|s| {
                s.setup_completed = true;
                s.listenbrainz_username = "maddy_lb".into();
                s.soloist_cache_limit_mb = 4096;
            })
            .unwrap();
        assert!(updated.setup_completed);
        assert_eq!(engine.state().settings.listenbrainz_username, "maddy_lb");

        let reloaded = AppSettings::load_or_default(&paths.settings_path);
        assert!(reloaded.setup_completed);
        assert_eq!(reloaded.soloist_cache_limit_mb, 4096);

        engine.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn save_lyrics_offset_persists_override_in_cache_dir() {
        let dir = std::env::temp_dir().join(format!("spite_core_lyrics_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::in_dir(dir.clone());
        let engine = AppEngine::boot(paths.clone(), None).unwrap();

        engine.save_lyrics_offset("spotify:track:abc", -350);
        assert_eq!(
            spite_lyrics::cache::load_offset_override(&paths.cache_dir, "spotify:track:abc"),
            Some(-350)
        );

        engine.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_reexports_from_discord_and_scrobble_match_model() {
        let d: crate::discord::DiscordRpcStatus = crate::model::DiscordRpcStatus::Connected;
        let json_d = serde_json::to_string(&d).unwrap();
        assert_eq!(json_d, "\"connected\"");

        let s: crate::scrobble::ScrobbleStatus = crate::model::ScrobbleStatus {
            listenbrainz_enabled: true,
            total_scrobbled: 42,
            ..Default::default()
        };
        let json_s = serde_json::to_string(&s).unwrap();
        let back: crate::scrobble::ScrobbleStatus = serde_json::from_str(&json_s).unwrap();
        assert_eq!(back, s);
    }
}
