use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use spite_api::{
    ApiError, AuthStart, ConnectDevice, Playlist, SearchType, SpotifyApiClient, SpotifyAuth,
    TimeRange,
};
use spite_discovery::{DiscoveryEngine, DiscoveryError};
use spite_soloist::{
    RepeatMode, SoloistCommand, SoloistConfig, SoloistError, SoloistEvent, SoloistManager,
    SoloistState,
};
use spite_store::{AppPaths, AppSettings, Store, StoreError};
use thiserror::Error;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

use crate::model::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, DiscoverFeed, HomeDashboard,
    PlaybackSnapshot, PlaybackStatus, PlaylistSummary, SearchBundle, TrackRef,
};
use crate::playback::{LocalPlaybackBackend, PlaybackController, PlaybackError};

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOverview {
    pub playlists: Vec<PlaylistSummary>,
    pub saved_albums: Vec<AlbumSummary>,
    pub saved_tracks: Vec<TrackRef>,
    pub followed_artists: Vec<ArtistSummary>,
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
    Pause,
    Next,
    Prev,
    Seek(u32),
    SetVolume(u8),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    AddToQueue(String),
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
/// store, discovery engine, and unified playback controller.
pub struct AppEngine {
    paths: AppPaths,
    store: Arc<Store>,
    settings: Mutex<AppSettings>,
    auth: Arc<SpotifyAuth>,
    api: Arc<SpotifyApiClient>,
    soloist: Arc<SoloistManager>,
    discovery: Arc<DiscoveryEngine>,
    playback: Arc<PlaybackController>,
    state_tx: watch::Sender<AppState>,
    events_tx: broadcast::Sender<AppEvent>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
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
        let settings = AppSettings::load_or_default(&paths.settings_path);
        let auth = SpotifyAuth::new(settings.spotify_client_id.clone());
        let api = SpotifyApiClient::new(Arc::clone(&auth));

        let mut soloist_cfg = SoloistConfig::new(paths.soloist_root.clone());
        soloist_cfg.cache_limit_mb = settings.soloist_cache_limit_mb;
        soloist_cfg.initial_volume = settings.volume;
        soloist_cfg.audio_device_id = settings.audio_output_device_id.clone();
        let soloist = SoloistManager::new(soloist_cfg);

        let discovery = DiscoveryEngine::new(Arc::clone(&api), Arc::clone(&store));
        let playback = PlaybackController::new(
            Arc::clone(&soloist),
            Arc::clone(&api),
            Arc::clone(&store),
            local_backend,
        );

        let initial_state = AppState {
            auth: auth.status(),
            soloist: soloist.status(),
            playback: playback.snapshot(),
            queue: playback.queue(),
            devices: Vec::new(),
            settings: settings.clone(),
            store_stats: store.stats().unwrap_or_default(),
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
            state_tx,
            events_tx,
            tasks: Mutex::new(Vec::new()),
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

    /// Restores keyring tokens & probes the Soloist binary/key asynchronously.
    pub async fn restore(&self) -> AppState {
        let _ = self.auth.restore_session().await;
        let _ = self.soloist.refresh_probe().await;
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

    pub async fn cancel_auth(&self) {
        let _ = self.auth.cancel_authorization().await;
    }

    pub async fn disconnect_auth(&self) -> Result<(), AppError> {
        self.auth.disconnect().await.map_err(AppError::Message)?;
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
            AppCommand::SaveSoloistKey(key) => {
                self.soloist.save_api_key(&key).await.map(|_| ()).map_err(AppError::from)
            }
            AppCommand::ClearSoloistKey => {
                self.soloist.clear_api_key().await.map(|_| ()).map_err(AppError::from)
            }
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
            AppCommand::PlayUri(uri) => self.playback.play_uri(&uri).await.map_err(AppError::from),
            AppCommand::Pause => self.playback.pause().await.map_err(AppError::from),
            AppCommand::Next => self.playback.next().await.map_err(AppError::from),
            AppCommand::Prev => self.playback.prev().await.map_err(AppError::from),
            AppCommand::Seek(ms) => self.playback.seek(ms).await.map_err(AppError::from),
            AppCommand::SetVolume(vol) => self.playback.set_volume(vol).await.map_err(AppError::from),
            AppCommand::SetShuffle(enabled) => {
                self.playback.set_shuffle(enabled).await.map_err(AppError::from)
            }
            AppCommand::SetRepeat(mode) => self.playback.set_repeat(mode).await.map_err(AppError::from),
            AppCommand::AddToQueue(uri) => self.playback.add_to_queue(&uri).await.map_err(AppError::from),
            AppCommand::TransferDevice { device_id, play } => {
                self.transfer_device(&device_id, play).await
            }
        };
        if let Err(err) = res {
            let _ = self.events_tx.send(AppEvent::Error(err.to_string()));
        }
    }

    // -----------------------------------------------------------------------
    // High-Level Queries & Mutations
    // -----------------------------------------------------------------------

    pub async fn search(&self, query: &str, limit_per_type: u32) -> Result<SearchBundle, AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchBundle::default());
        }
        let res = self
            .api
            .search(
                trimmed,
                &[
                    SearchType::Track,
                    SearchType::Album,
                    SearchType::Artist,
                    SearchType::Playlist,
                ],
                limit_per_type,
                0,
            )
            .await?;
        Ok(SearchBundle {
            query: trimmed.to_owned(),
            tracks: res
                .tracks
                .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
                .unwrap_or_default(),
            albums: res
                .albums
                .map(|p| p.items.iter().map(AlbumSummary::from).collect())
                .unwrap_or_default(),
            artists: res
                .artists
                .map(|p| {
                    p.items
                        .into_iter()
                        .map(|a| ArtistSummary {
                            id: a.id,
                            uri: a.uri,
                            name: a.name,
                            image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                            genres: a.genres,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            playlists: res
                .playlists
                .map(|p| {
                    p.items
                        .into_iter()
                        .flatten()
                        .map(|pl| PlaylistSummary::from(&pl))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub async fn load_home(&self) -> Result<HomeDashboard, AppError> {
        let (recent_res, top_tracks_res, top_artists_res, playlists_res, albums_res) = tokio::join!(
            self.api.recently_played(12),
            self.api.top_tracks(TimeRange::ShortTerm, 12, 0),
            self.api.top_artists(TimeRange::ShortTerm, 10, 0),
            self.api.my_playlists(10, 0),
            self.api.saved_albums(10, 0),
        );

        let recently_played = match recent_res {
            Ok(cursor) => cursor
                .items
                .iter()
                .map(|item| TrackRef::from_api_track(&item.track))
                .collect(),
            Err(_) => self
                .store
                .recent_history(12)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|row| serde_json::from_str::<TrackRef>(&row.track_json).ok())
                .collect(),
        };

        Ok(HomeDashboard {
            recently_played,
            top_tracks: top_tracks_res
                .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
                .unwrap_or_default(),
            top_artists: top_artists_res
                .map(|p| {
                    p.items
                        .into_iter()
                        .map(|a| ArtistSummary {
                            id: a.id,
                            uri: a.uri,
                            name: a.name,
                            image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                            genres: a.genres,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            quick_playlists: playlists_res
                .map(|p| p.items.iter().map(PlaylistSummary::from).collect())
                .unwrap_or_default(),
            saved_albums: albums_res
                .map(|p| {
                    p.items
                        .iter()
                        .map(|saved| AlbumSummary {
                            id: saved.album.id.clone(),
                            uri: saved.album.uri.clone(),
                            name: saved.album.name.clone(),
                            artists: saved.album.artists.iter().map(|a| a.name.clone()).collect(),
                            release_date: saved.album.release_date.clone(),
                            cover_url: saved
                                .album
                                .images
                                .first()
                                .map(|i| i.url.clone())
                                .unwrap_or_default(),
                            total_tracks: saved.album.total_tracks,
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub async fn load_discover(&self, fresh_days: u16) -> Result<DiscoverFeed, AppError> {
        let radar = if self.auth.status().connected {
            self.discovery.release_radar(20, 8).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let fresh = self
            .discovery
            .fresh_releases(fresh_days, 12)
            .await
            .unwrap_or_default();
        Ok(DiscoverFeed {
            release_radar: radar.iter().map(AlbumSummary::from).collect(),
            fresh_releases: fresh,
            genre_shelves: DiscoveryEngine::curated_genres(),
        })
    }

    pub async fn load_library(&self) -> Result<LibraryOverview, AppError> {
        let (playlists, albums, tracks, artists) = tokio::try_join!(
            self.api.my_playlists(30, 0),
            self.api.saved_albums(30, 0),
            self.api.saved_tracks(30, 0),
            self.api.followed_artists(None, 30),
        )?;
        Ok(LibraryOverview {
            playlists: playlists.items.iter().map(PlaylistSummary::from).collect(),
            saved_albums: albums
                .items
                .iter()
                .map(|s| AlbumSummary {
                    id: s.album.id.clone(),
                    uri: s.album.uri.clone(),
                    name: s.album.name.clone(),
                    artists: s.album.artists.iter().map(|a| a.name.clone()).collect(),
                    release_date: s.album.release_date.clone(),
                    cover_url: s
                        .album
                        .images
                        .first()
                        .map(|i| i.url.clone())
                        .unwrap_or_default(),
                    total_tracks: s.album.total_tracks,
                })
                .collect(),
            saved_tracks: tracks
                .items
                .iter()
                .map(|s| TrackRef::from_api_track(&s.track))
                .collect(),
            followed_artists: artists
                .items
                .into_iter()
                .map(|a| ArtistSummary {
                    id: a.id,
                    uri: a.uri,
                    name: a.name,
                    image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                    genres: a.genres,
                })
                .collect(),
        })
    }

    pub async fn load_playlist(&self, playlist_id: &str) -> Result<Playlist, AppError> {
        let playlist = self.api.playlist(playlist_id).await?;
        let track_jsons: Vec<String> = playlist
            .item_list()
            .iter()
            .filter_map(|item| item.track())
            .filter_map(|t| serde_json::to_string(&TrackRef::from_api_track(t)).ok())
            .collect();
        if let Ok(meta) = serde_json::to_string(&playlist.name) {
            let _ = self.store.replace_playlist_snapshot(
                &playlist.id,
                &playlist.snapshot_id,
                &meta,
                &track_jsons,
            );
        }
        Ok(playlist)
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, AppError> {
        let created = self.api.create_playlist(name, description, public).await?;
        let track_count = created.total_items();
        Ok(PlaylistSummary {
            id: created.id,
            uri: created.uri,
            name: created.name,
            description: created.description.unwrap_or_default(),
            owner_name: created
                .owner
                .display_name
                .unwrap_or(created.owner.id),
            snapshot_id: created.snapshot_id,
            track_count,
            cover_url: created
                .images
                .as_ref()
                .and_then(|v| v.first())
                .map(|i| i.url.clone())
                .unwrap_or_default(),
            public: created.public.unwrap_or(false),
        })
    }

    pub async fn load_queue(&self) -> Result<spite_api::ConnectQueue, AppError> {
        Ok(self.api.queue().await?)
    }

    pub async fn load_top_tracks(
        &self,
        range: TimeRange,
        limit: u32,
    ) -> Result<Vec<TrackRef>, AppError> {
        let paging = self.api.top_tracks(range, limit, 0).await?;
        Ok(paging
            .items
            .iter()
            .map(TrackRef::from_api_track)
            .collect())
    }

    pub async fn load_album(&self, album_id: &str) -> Result<spite_api::Album, AppError> {
        Ok(self.api.album(album_id).await?)
    }

    pub async fn load_artist_detail(&self, artist_id: &str) -> Result<ArtistDetail, AppError> {
        let artist_ids = [artist_id];
        let (artist_res, albums_res, follow_res) = tokio::join!(
            self.api.artist(artist_id),
            self.api.artist_albums(artist_id, "album,single", 10, 0),
            self.api.check_following_artists(&artist_ids),
        );
        let artist = artist_res?;
        let albums = albums_res
            .map(|p| p.items.iter().map(AlbumSummary::from).collect())
            .unwrap_or_default();
        let following = follow_res
            .ok()
            .and_then(|v| v.into_iter().next())
            .unwrap_or(false);
        let top_tracks = self
            .discovery
            .artist_top_tracks(&artist.name, 10)
            .await
            .unwrap_or_default()
            .iter()
            .map(TrackRef::from_api_track)
            .collect();
        Ok(ArtistDetail {
            artist: ArtistSummary {
                id: artist.id,
                uri: artist.uri,
                name: artist.name,
                image_url: artist
                    .images
                    .first()
                    .map(|i| i.url.clone())
                    .unwrap_or_default(),
                genres: artist.genres,
            },
            following,
            top_tracks,
            albums,
        })
    }

    pub async fn toggle_follow_artist(&self, artist_id: &str) -> Result<bool, AppError> {
        let following = self
            .api
            .check_following_artists(&[artist_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false);
        if following {
            self.api.unfollow_artists(&[artist_id]).await?;
            Ok(false)
        } else {
            self.api.follow_artists(&[artist_id]).await?;
            Ok(true)
        }
    }

    pub async fn toggle_save_album(&self, album_id: &str) -> Result<bool, AppError> {
        let saved = self
            .api
            .check_saved_albums(&[album_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false);
        if saved {
            self.api.remove_albums(&[album_id]).await?;
            Ok(false)
        } else {
            self.api.save_albums(&[album_id]).await?;
            Ok(true)
        }
    }

    pub async fn update_playlist_details(
        &self,
        playlist_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<(), AppError> {
        self.api
            .update_playlist_details(playlist_id, name, description, public)
            .await?;
        Ok(())
    }

    pub async fn check_saved_tracks(&self, ids: &[&str]) -> Result<Vec<bool>, AppError> {
        Ok(self.api.check_saved_tracks(ids).await?)
    }

    pub async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_uris: &[&str],
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .add_playlist_items(playlist_id, track_uris, None)
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        track_uris: &[&str],
        snapshot_id: Option<&str>,
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .remove_playlist_items(playlist_id, track_uris, snapshot_id)
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn reorder_playlist_items(
        &self,
        playlist_id: &str,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<&str>,
    ) -> Result<String, AppError> {
        let resp = self
            .api
            .reorder_playlist_items(
                playlist_id,
                range_start,
                insert_before,
                range_length,
                snapshot_id,
            )
            .await?;
        Ok(resp.snapshot_id)
    }

    pub async fn toggle_save_track(&self, track_id: &str) -> Result<bool, AppError> {
        let saved = self
            .api
            .check_saved_tracks(&[track_id])
            .await?
            .into_iter()
            .next()
            .unwrap_or(false);
        if saved {
            self.api.remove_tracks(&[track_id]).await?;
            Ok(false)
        } else {
            self.api.save_tracks(&[track_id]).await?;
            Ok(true)
        }
    }

    pub async fn devices(&self) -> Result<Vec<ConnectDevice>, AppError> {
        let list = self.api.devices().await?;
        self.state_tx.send_modify(|s| {
            s.devices = list.clone();
        });
        Ok(list)
    }

    pub async fn transfer_device(&self, device_id: &str, play: bool) -> Result<(), AppError> {
        self.api.transfer_playback(device_id, play).await?;
        let is_soloist = self.soloist.device_id().as_deref() == Some(device_id);
        self.playback.set_explicit_remote_device(!is_soloist);
        self.playback
            .set_preferred_remote_device((!is_soloist).then(|| device_id.to_owned()));
        let _ = self.playback.refresh_connect_state().await;
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.soloist.shutdown().await;
        for handle in self.tasks.lock().drain(..) {
            handle.abort();
        }
    }

    fn spawn_watchers(self: &Arc<Self>) {
        let mut handles = Vec::new();

        // Watch Soloist events
        {
            let engine = Arc::clone(self);
            let mut rx = self.soloist.subscribe_events();
            handles.push(tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(session_ev) => {
                            if let Some(track) = engine.playback.apply_soloist_event(&session_ev.event) {
                                let _ = engine.events_tx.send(AppEvent::TrackChanged(track));
                            }
                            if let SoloistEvent::Error { message } = session_ev.event {
                                let _ = engine.events_tx.send(AppEvent::Error(message));
                            }
                            engine.sync_state();
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }));
        }

        // Watch Soloist status
        {
            let engine = Arc::clone(self);
            let mut rx = self.soloist.subscribe_status();
            handles.push(tokio::spawn(async move {
                let mut auto_activated_session: Option<u64> = None;
                while rx.changed().await.is_ok() {
                    let status = rx.borrow().clone();
                    if status.state == SoloistState::Ready && status.logged_in && !status.is_active {
                        let sid = engine.soloist.session_id();
                        if Some(sid) != auto_activated_session
                            && !engine.playback.is_explicit_remote()
                            && engine.playback.snapshot().status != PlaybackStatus::Playing
                        {
                            auto_activated_session = Some(sid);
                            let soloist = Arc::clone(&engine.soloist);
                            tokio::spawn(async move {
                                let _ = soloist.send_command(SoloistCommand::Activate).await;
                            });
                        }
                    }
                    let _ = engine.events_tx.send(AppEvent::SoloistUpdated(status));
                    engine.sync_state();
                }
            }));
        }

        // Watch Auth status
        {
            let engine = Arc::clone(self);
            let mut rx = self.auth.subscribe_status();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let status = rx.borrow().clone();
                    let _ = engine.events_tx.send(AppEvent::AuthUpdated(status));
                    engine.sync_state();
                }
            }));
        }

        // Watch Playback snapshot
        {
            let engine = Arc::clone(self);
            let mut rx = self.playback.subscribe_snapshot();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let snap = rx.borrow().clone();
                    let _ = engine.events_tx.send(AppEvent::PlaybackUpdated(snap));
                    engine.sync_state();
                }
            }));
        }

        // Watch Queue snapshot
        {
            let engine = Arc::clone(self);
            let mut rx = self.playback.subscribe_queue();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }

        *self.tasks.lock() = handles;
    }

    fn sync_state(&self) {
        let auth = self.auth.status();
        let soloist = self.soloist.status();
        let playback = self.playback.snapshot();
        let queue = self.playback.queue();
        let settings = self.settings.lock().clone();
        let store_stats = self.store.stats().unwrap_or_default();

        self.state_tx.send_modify(|s| {
            s.auth = auth;
            s.soloist = soloist;
            s.playback = playback;
            s.queue = queue;
            s.settings = settings;
            s.store_stats = store_stats;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spite_soloist::{SoloistEntity, SoloistSnapshot};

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
}
