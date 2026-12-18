use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use spite_api::{
    ApiError, Artist, AuthStart, ConnectDevice, Paging, PlayOffset, Playlist, PlaylistTrackItem,
    SearchType, SpotifyApiClient, SpotifyAuth, TimeRange, Track as ApiTrack,
};
use spite_discovery::{
    DiscoveryEngine, DiscoveryError, DiscoveryPopularity, RadioMixResult, RadioOptions, RadioSeed,
    ResolvedLbPlaylist, TasteProfile,
};
use spite_soloist::{
    RepeatMode, SoloistCommand, SoloistConfig, SoloistError, SoloistEvent, SoloistManager,
    SoloistState,
};
use spite_store::{AppPaths, AppSettings, BlocklistEntry, PlaylistFolder, Store, StoreError};
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, broadcast, watch};
use tokio::task::JoinHandle;

use crate::autoplay::AutoplayCoordinator;
use crate::discord::DiscordRpcManager;
use crate::jam::JamCoordinator;
use crate::model::{
    AlbumSummary, AppState, ArtistDetail, ArtistSummary, DiscoverFeed, HistoryEntry, HomeDashboard,
    HomeDiscoveryMix, JamSessionState, PersonalMix, PlaybackSnapshot, PlaybackStatus,
    PlaylistSummary, SearchBundle, TrackRef, TrackSource,
};
use crate::playback::{LocalPlaybackBackend, PlaybackController, PlaybackError};
use crate::scrobble::ScrobbleManager;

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
    pub followed_artists: Vec<ArtistSummary>,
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
    autoplay: Arc<AutoplayCoordinator>,
    jam: Arc<JamCoordinator>,
    scrobble: Arc<ScrobbleManager>,
    discord: Arc<DiscordRpcManager>,
    home_mix_lock: AsyncMutex<()>,
    state_tx: watch::Sender<AppState>,
    events_tx: broadcast::Sender<AppEvent>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    last_stats_refresh: Mutex<Instant>,
    sync_lock: Mutex<()>,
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
        let _ = store.prune_play_history(5000);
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
            home_mix_lock: AsyncMutex::new(()),
            state_tx,
            events_tx,
            tasks: Mutex::new(Vec::new()),
            last_stats_refresh: Mutex::new(Instant::now()),
            sync_lock: Mutex::new(()),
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
            AppCommand::PlayLocalTracks { tracks, start_index } => {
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
            AppCommand::SetShuffle(enabled) => {
                self.playback.set_shuffle(enabled).await.map_err(AppError::from)
            }
            AppCommand::SetRepeat(mode) => self.playback.set_repeat(mode).await.map_err(AppError::from),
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
        let tracks_total = res.tracks.as_ref().map_or(0, |p| p.total);
        let albums_total = res.albums.as_ref().map_or(0, |p| p.total);
        let artists_total = res.artists.as_ref().map_or(0, |p| p.total);
        let playlists_total = res.playlists.as_ref().map_or(0, |p| p.total);
        let tracks_next_offset = res
            .tracks
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let albums_next_offset = res
            .albums
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let artists_next_offset = res
            .artists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let playlists_next_offset = res
            .playlists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));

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
            tracks_total,
            albums_total,
            artists_total,
            playlists_total,
            tracks_next_offset,
            albums_next_offset,
            artists_next_offset,
            playlists_next_offset,
        })
    }

    pub async fn search_page(
        &self,
        query: &str,
        kind: SearchType,
        limit: u32,
        offset: u32,
    ) -> Result<SearchBundle, AppError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchBundle::default());
        }
        let res = self.api.search(trimmed, &[kind], limit, offset).await?;
        let tracks_total = res.tracks.as_ref().map_or(0, |p| p.total);
        let albums_total = res.albums.as_ref().map_or(0, |p| p.total);
        let artists_total = res.artists.as_ref().map_or(0, |p| p.total);
        let playlists_total = res.playlists.as_ref().map_or(0, |p| p.total);
        let tracks_next_offset = res
            .tracks
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let albums_next_offset = res
            .albums
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let artists_next_offset = res
            .artists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));
        let playlists_next_offset = res
            .playlists
            .as_ref()
            .and_then(|p| paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some()));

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
            tracks_total,
            albums_total,
            artists_total,
            playlists_total,
            tracks_next_offset,
            albums_next_offset,
            artists_next_offset,
            playlists_next_offset,
        })
    }

    pub async fn load_home(&self, top_range: TimeRange) -> Result<HomeDashboard, AppError> {
        let (recent_res, top_tracks_res, top_artists_res, playlists_res, albums_res) = tokio::join!(
            self.api.recently_played(32),
            self.api.top_tracks(top_range, 24, 0),
            self.api.top_artists(top_range, 12, 0),
            self.api.my_playlists(16, 0),
            self.api.saved_albums(16, 0),
        );

        let recently_played_api = propagate_critical_api_err(recent_res)?;
        let recent_playlist_ids = collect_recent_playlist_ids(
            recently_played_api.as_ref(),
            &self.store,
        );

        let raw_recent: Vec<TrackRef> = match recently_played_api {
            Some(cursor) => {
                let api_recent: Vec<ApiTrack> =
                    cursor.items.iter().map(|item| item.track.clone()).collect();
                if let Ok(json) = serde_json::to_string(&api_recent) {
                    let _ = self
                        .store
                        .set_api_cache("spotify:recently_played:30", None, &json, 900);
                }
                cursor
                    .items
                    .iter()
                    .map(|item| TrackRef::from_api_track(&item.track))
                    .collect()
            }
            None => self
                .store
                .recent_history(24)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|row| serde_json::from_str::<TrackRef>(&row.track_json).ok())
                .collect(),
        };
        let mut seen_uris = HashSet::with_capacity(raw_recent.len());
        let mut recently_played = Vec::with_capacity(24);
        for tr in raw_recent {
            if !tr.uri.is_empty() && !seen_uris.insert(tr.uri.clone()) {
                continue;
            }
            recently_played.push(tr);
            if recently_played.len() >= 24 {
                break;
            }
        }

        let top_tracks_page = propagate_critical_api_err(top_tracks_res)?;
        if top_range == TimeRange::ShortTerm
            && let Some(ref p) = top_tracks_page
            && let Ok(json) = serde_json::to_string(&p.items)
        {
            let _ = self
                .store
                .set_api_cache("spotify:top_tracks:short_term", None, &json, 6 * 3600);
        }
        let top_tracks = top_tracks_page
            .map(|p| p.items.iter().map(TrackRef::from_api_track).collect())
            .unwrap_or_default();

        let top_artists_page = propagate_critical_api_err(top_artists_res)?;
        if let Some(ref p) = top_artists_page
            && let Ok(json) = serde_json::to_string(&p.items)
        {
            let _ = self
                .store
                .set_api_cache("spotify:top_artists:short_term", None, &json, 6 * 3600);
        }
        let top_artists: Vec<ArtistSummary> = top_artists_page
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
            .unwrap_or_default();
        let my_playlists: Vec<PlaylistSummary> = propagate_critical_api_err(playlists_res)?
            .map(|p| p.items.iter().map(PlaylistSummary::from).collect())
            .unwrap_or_default();
        let quick_playlists = self
            .resolve_recent_playlists(recent_playlist_ids, &my_playlists, 10)
            .await;
        let saved_albums = propagate_critical_api_err(albums_res)?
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
            .unwrap_or_default();

        let seed_hint = top_artists
            .first()
            .map(|a| a.name.clone())
            .or_else(|| {
                recently_played
                    .first()
                    .and_then(|t| t.artists.first().cloned())
            });
        let (home_mix_res, made_for_you_res) = tokio::join!(
            self.load_home_discovery_mix_internal(false, seed_hint.as_deref()),
            self.load_made_for_you_mixes(false),
        );
        let home_mix = home_mix_res.ok().flatten();
        let made_for_you = made_for_you_res.unwrap_or_default();

        Ok(HomeDashboard {
            recently_played,
            top_tracks,
            top_artists,
            quick_playlists,
            saved_albums,
            home_mix,
            made_for_you,
        })
    }

    pub async fn load_discover(&self, fresh_days: u16) -> Result<DiscoverFeed, AppError> {
        let lb_user = self.settings.lock().listenbrainz_username.trim().to_owned();
        let lb_opt = (!lb_user.is_empty()).then_some(lb_user.as_str());
        let connected = self.auth.status().connected;

        let radar = if connected {
            self.discovery.release_radar(20, 8).await.unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut taste_artists: Vec<String> = Vec::new();
        for a in &radar {
            for art in &a.artists {
                if !art.name.trim().is_empty() {
                    taste_artists.push(art.name.clone());
                }
            }
        }
        if let Some(cached_top) =
            read_cached_json::<Vec<Artist>>(&self.store, "spotify:top_artists:short_term")
        {
            for art in cached_top {
                if !art.name.trim().is_empty() {
                    taste_artists.push(art.name);
                }
            }
        }

        let (fresh, created_for_playlists, made_for_you) = tokio::join!(
            self.discovery
                .personalized_fresh_releases(fresh_days, 16, lb_opt, &taste_artists),
            self.discovery.listenbrainz_personal_playlists(&lb_user),
            self.load_made_for_you_mixes(false),
        );
        Ok(DiscoverFeed {
            release_radar: radar.iter().map(AlbumSummary::from).collect(),
            fresh_releases: fresh.unwrap_or_default(),
            genre_shelves: DiscoveryEngine::curated_genres(),
            created_for_playlists: created_for_playlists.unwrap_or_default(),
            made_for_you: made_for_you.unwrap_or_default(),
        })
    }

    pub async fn load_made_for_you_mixes(
        &self,
        force_refresh: bool,
    ) -> Result<Vec<PersonalMix>, AppError> {
        let connected = self.auth.status().connected;
        let (local_hour, utc_offset_secs) = local_hour_and_utc_offset();

        let short_term_tracks = match read_cached_json::<Vec<ApiTrack>>(
            &self.store,
            "spotify:top_tracks:short_term",
        ) {
            Some(v) => v,
            None if connected => match self.api.top_tracks(TimeRange::ShortTerm, 30, 0).await {
                Ok(p) => {
                    if let Ok(json) = serde_json::to_string(&p.items) {
                        let _ = self.store.set_api_cache(
                            "spotify:top_tracks:short_term",
                            None,
                            &json,
                            6 * 3600,
                        );
                    }
                    p.items
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let long_term_tracks = match read_cached_json::<Vec<ApiTrack>>(
            &self.store,
            "spotify:top_tracks:long_term",
        ) {
            Some(v) => v,
            None if connected => match self.api.top_tracks(TimeRange::LongTerm, 30, 0).await {
                Ok(p) => {
                    if let Ok(json) = serde_json::to_string(&p.items) {
                        let _ = self.store.set_api_cache(
                            "spotify:top_tracks:long_term",
                            None,
                            &json,
                            24 * 3600,
                        );
                    }
                    p.items
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let top_artists = match read_cached_json::<Vec<Artist>>(
            &self.store,
            "spotify:top_artists:short_term",
        ) {
            Some(v) => v,
            None if connected => match self.api.top_artists(TimeRange::ShortTerm, 15, 0).await {
                Ok(p) => {
                    if let Ok(json) = serde_json::to_string(&p.items) {
                        let _ = self.store.set_api_cache(
                            "spotify:top_artists:short_term",
                            None,
                            &json,
                            6 * 3600,
                        );
                    }
                    p.items
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let saved_tracks = match read_cached_json::<Vec<ApiTrack>>(
            &self.store,
            "spotify:saved_tracks:30",
        ) {
            Some(v) => v,
            None if connected => match self.api.saved_tracks(30, 0).await {
                Ok(p) => {
                    let tracks: Vec<ApiTrack> = p.items.into_iter().map(|s| s.track).collect();
                    if let Ok(json) = serde_json::to_string(&tracks) {
                        let _ = self.store.set_api_cache(
                            "spotify:saved_tracks:30",
                            None,
                            &json,
                            6 * 3600,
                        );
                    }
                    tracks
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let recently_played = match read_cached_json::<Vec<ApiTrack>>(
            &self.store,
            "spotify:recently_played:30",
        ) {
            Some(v) => v,
            None if connected => match self.api.recently_played(30).await {
                Ok(p) => {
                    let tracks: Vec<ApiTrack> = p.items.into_iter().map(|i| i.track).collect();
                    if let Ok(json) = serde_json::to_string(&tracks) {
                        let _ = self.store.set_api_cache(
                            "spotify:recently_played:30",
                            None,
                            &json,
                            900,
                        );
                    }
                    tracks
                }
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let profile = TasteProfile {
            short_term_tracks,
            long_term_tracks,
            top_artists,
            recently_played,
            saved_tracks,
            local_hour,
            utc_offset_secs,
        };

        let (lb_user, lastfm_key) = {
            let s = self.settings.lock();
            let lb = s.listenbrainz_username.trim().to_owned();
            let lfm = s.lastfm_api_key.trim().to_owned();
            (
                (!lb.is_empty()).then_some(lb),
                (!lfm.is_empty()).then_some(lfm),
            )
        };

        let raw = self
            .discovery
            .build_made_for_you_mixes(
                &profile,
                lb_user.as_deref(),
                lastfm_key.as_deref(),
                connected,
                force_refresh,
            )
            .await?;
        Ok(raw.iter().map(PersonalMix::from).collect())
    }

    pub async fn load_library(&self) -> Result<LibraryOverview, AppError> {
        let (playlists, albums, tracks, artists) = tokio::try_join!(
            self.api.my_playlists(30, 0),
            self.api.saved_albums(30, 0),
            self.api.saved_tracks(30, 0),
            self.api.followed_artists(None, 30),
        )?;
        let playlists_total = playlists.total;
        let saved_albums_total = albums.total;
        let saved_tracks_total = tracks.total;
        let artists_next_after = artists
            .cursors
            .as_ref()
            .and_then(|c| c.after.clone())
            .filter(|s| !s.is_empty());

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
            playlists_total,
            saved_albums_total,
            saved_tracks_total,
            artists_next_after,
        })
    }

    pub async fn load_playlist_page(
        &self,
        playlist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging<PlaylistTrackItem>, AppError> {
        Ok(self.api.playlist_items(playlist_id, limit, offset).await?)
    }

    pub async fn load_saved_tracks_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<TrackRef>, AppError> {
        let p = self.api.saved_tracks(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p
                .items
                .iter()
                .map(|s| TrackRef::from_api_track(&s.track))
                .collect(),
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_saved_albums_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<AlbumSummary>, AppError> {
        let p = self.api.saved_albums(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p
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
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_playlists_page(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<PagedList<PlaylistSummary>, AppError> {
        let p = self.api.my_playlists(limit, offset).await?;
        let next_offset = paging_next_offset(p.offset, p.items.len(), p.total, p.next.is_some());
        Ok(PagedList {
            items: p.items.iter().map(PlaylistSummary::from).collect(),
            total: p.total,
            next_offset,
        })
    }

    pub async fn load_followed_artists_page(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<ArtistSummary>, Option<String>), AppError> {
        let cursor = self.api.followed_artists(after, limit).await?;
        let next_after = cursor
            .cursors
            .as_ref()
            .and_then(|c| c.after.clone())
            .filter(|s| !s.is_empty());
        let items = cursor
            .items
            .into_iter()
            .map(|a| ArtistSummary {
                id: a.id,
                uri: a.uri,
                name: a.name,
                image_url: a.images.first().map(|i| i.url.clone()).unwrap_or_default(),
                genres: a.genres,
            })
            .collect();
        Ok((items, next_after))
    }

    pub async fn load_listening_history(&self, limit: usize) -> Result<Vec<HistoryEntry>, AppError> {
        let rows = self.store.recent_history(limit)?;
        let entries: Vec<HistoryEntry> = rows
            .into_iter()
            .filter_map(|row| {
                serde_json::from_str::<TrackRef>(&row.track_json)
                    .ok()
                    .map(|track| HistoryEntry {
                        track,
                        context_uri: row.context_uri,
                        played_at: row.played_at,
                    })
            })
            .collect();
        Ok(entries)
    }

    pub async fn check_following_playlist(&self, playlist_id: &str) -> Result<bool, AppError> {
        Ok(self.api.check_following_playlist(playlist_id).await?)
    }

    pub async fn toggle_follow_playlist(&self, playlist_id: &str) -> Result<bool, AppError> {
        let following = self.api.check_following_playlist(playlist_id).await?;
        if following {
            self.api.unfollow_playlist(playlist_id).await?;
            Ok(false)
        } else {
            self.api.follow_playlist(playlist_id).await?;
            Ok(true)
        }
    }

    pub async fn play_context(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<&str>,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_context(context_uri, offset, fallback_track_uri)
            .await
            .map_err(AppError::from)
    }

    pub async fn play_context_with_fallback_uris(
        &self,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_uris: &[String],
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_context_with_fallback_uris(context_uri, offset, fallback_uris, start_index)
            .await
            .map_err(AppError::from)
    }

    pub async fn play_track_list(
        &self,
        uris: &[String],
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_track_list(uris, start_index)
            .await
            .map_err(AppError::from)
    }

    // -----------------------------------------------------------------------
    // Playlist Folders (SQLite v4)
    // -----------------------------------------------------------------------

    pub fn list_playlist_folders(&self) -> Result<Vec<PlaylistFolder>, AppError> {
        Ok(self.store.list_playlist_folders()?)
    }

    pub fn create_playlist_folder(&self, name: &str) -> Result<PlaylistFolder, AppError> {
        Ok(self.store.create_playlist_folder(name)?)
    }

    pub fn rename_playlist_folder(&self, folder_id: &str, name: &str) -> Result<bool, AppError> {
        Ok(self.store.rename_playlist_folder(folder_id, name)?)
    }

    pub fn set_playlist_folder_collapsed(
        &self,
        folder_id: &str,
        collapsed: bool,
    ) -> Result<bool, AppError> {
        Ok(self
            .store
            .set_playlist_folder_collapsed(folder_id, collapsed)?)
    }

    pub fn delete_playlist_folder(&self, folder_id: &str) -> Result<bool, AppError> {
        Ok(self.store.delete_playlist_folder(folder_id)?)
    }

    pub fn move_playlist_to_folder(
        &self,
        playlist_id: &str,
        folder_id: Option<&str>,
    ) -> Result<(), AppError> {
        self.store.move_playlist_to_folder(playlist_id, folder_id)?;
        Ok(())
    }

    pub fn export_playlist_folders_json(&self) -> Result<String, AppError> {
        Ok(self.store.export_playlist_folders_json()?)
    }

    pub fn import_playlist_folders_json(&self, raw: &str) -> Result<usize, AppError> {
        Ok(self.store.import_playlist_folders_json(raw)?)
    }

    // -----------------------------------------------------------------------
    // Discovery, Radio, Autoplay & Blocklist
    // -----------------------------------------------------------------------

    pub async fn set_autoplay_enabled(self: &Arc<Self>, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.autoplay_enabled = enabled)?;
        self.autoplay.set_enabled(enabled);
        if !enabled {
            self.playback.set_autoplay_uris(Vec::new());
        }
        self.sync_state();
        if enabled {
            self.spawn_autoplay_check();
        }
        Ok(())
    }

    pub fn set_autoplay_suppressed(self: &Arc<Self>, suppressed: bool) {
        self.autoplay.set_suppressed(suppressed);
        self.sync_state();
        if !suppressed {
            self.spawn_autoplay_check();
        }
    }

    pub async fn set_discovery_popularity(
        &self,
        popularity: DiscoveryPopularity,
    ) -> Result<(), AppError> {
        self.save_settings(|s| s.discovery_popularity = popularity.key().to_owned())?;
        Ok(())
    }

    pub async fn save_lastfm_api_key(&self, key: &str) -> Result<(), AppError> {
        let trimmed = key.trim().to_owned();
        let updated = self.save_settings(|s| s.lastfm_api_key = trimmed)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Phase 6: Local Files, Scrobbling, Discord RPC, Tray & SMTC
    // -----------------------------------------------------------------------

    pub fn local_music_dirs(&self) -> Vec<String> {
        self.settings.lock().local_music_dirs.clone()
    }

    pub fn add_local_music_dir(&self, dir: &str) -> Result<Vec<String>, AppError> {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            return Err(AppError::Message("Folder path cannot be empty.".to_owned()));
        }
        let path = std::path::PathBuf::from(trimmed);
        if !path.is_dir() {
            return Err(AppError::Message(format!(
                "Directory does not exist: {}",
                path.display()
            )));
        }
        let canonical = path.to_string_lossy().to_string();
        let updated = self.save_settings(|s| {
            let exists = s
                .local_music_dirs
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&canonical));
            if !exists {
                s.local_music_dirs.push(canonical.clone());
            }
        })?;
        Ok(updated.local_music_dirs)
    }

    pub fn remove_local_music_dir(&self, dir: &str) -> Result<Vec<String>, AppError> {
        let target = dir.trim().to_owned();
        let updated = self.save_settings(|s| {
            s.local_music_dirs
                .retain(|d| !d.eq_ignore_ascii_case(&target));
        })?;
        Ok(updated.local_music_dirs)
    }

    pub async fn scan_local_files(
        &self,
        override_dirs: Option<Vec<String>>,
    ) -> Result<Vec<TrackRef>, AppError> {
        let dirs: Vec<std::path::PathBuf> = override_dirs
            .unwrap_or_else(|| self.settings.lock().local_music_dirs.clone())
            .into_iter()
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        if dirs.is_empty() {
            return Ok(Vec::new());
        }
        let cover_dir = self.paths.cache_dir.join("local_covers");
        let metas = tokio::task::spawn_blocking(move || {
            spite_audio::scan_directories(&dirs, Some(&cover_dir))
        })
        .await
        .map_err(|e| AppError::Message(format!("local scan task failed: {e}")))?;

        Ok(metas.iter().map(TrackRef::from_local_meta).collect())
    }

    pub async fn play_local_tracks(
        &self,
        tracks: Vec<TrackRef>,
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_local_track_list(tracks, start_index)
            .await
            .map_err(AppError::from)
    }

    pub async fn save_listenbrainz_token(&self, token: &str) -> Result<(), AppError> {
        self.scrobble
            .save_listenbrainz_token(token)
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn clear_listenbrainz_token(&self) -> Result<(), AppError> {
        self.scrobble
            .clear_listenbrainz_token()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub fn set_scrobble_listenbrainz(&self, enabled: bool) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.scrobble_listenbrainz = enabled)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    pub async fn save_lastfm_api_secret(&self, secret: &str) -> Result<(), AppError> {
        self.scrobble
            .save_lastfm_api_secret(secret)
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn clear_lastfm_api_secret(&self) -> Result<(), AppError> {
        self.scrobble
            .clear_lastfm_api_secret()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn start_lastfm_auth(&self) -> Result<String, AppError> {
        let url = self
            .scrobble
            .start_lastfm_auth()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(url)
    }

    pub async fn complete_lastfm_auth(&self) -> Result<String, AppError> {
        let username = self
            .scrobble
            .complete_lastfm_auth()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(username)
    }

    pub async fn disconnect_lastfm(&self) -> Result<(), AppError> {
        self.scrobble
            .disconnect_lastfm()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub fn set_scrobble_lastfm(&self, enabled: bool) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.scrobble_lastfm = enabled)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    pub fn set_discord_rpc_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.discord_rpc_enabled = enabled)?;
        self.discord.set_enabled(enabled);
        self.sync_state();
        Ok(())
    }

    pub fn set_discord_client_id(&self, client_id: &str) -> Result<(), AppError> {
        let trimmed = client_id.trim().to_owned();
        if !trimmed.is_empty() && !crate::discord::is_valid_discord_client_id(&trimmed) {
            return Err(AppError::Message(
                "Discord Application ID must be a 17–22 digit numeric snowflake.".to_owned(),
            ));
        }
        self.save_settings(|s| s.discord_client_id = trimmed.clone())?;
        self.discord.set_client_id(&trimmed);
        self.sync_state();
        Ok(())
    }

    pub fn set_close_to_tray(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.close_to_tray = enabled)?;
        Ok(())
    }

    pub fn set_smtc_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.smtc_enabled = enabled)?;
        Ok(())
    }

    pub async fn build_radio(
        &self,
        seed: RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
    ) -> Result<RadioMixResult, AppError> {
        let key = {
            let s = self.settings.lock();
            let trimmed = s.lastfm_api_key.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        Ok(self
            .discovery
            .build_radio(RadioOptions {
                seed,
                popularity,
                limit,
                exclude_uris: Vec::new(),
                lastfm_api_key: key,
                max_spotify_searches: 15,
                allow_network_resolve: true,
                include_seed_track: true,
            })
            .await?)
    }

    pub async fn save_radio_as_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        track_uris: &[String],
    ) -> Result<PlaylistSummary, AppError> {
        let mut created = self.create_playlist(name, description, false).await?;
        let valid_uris: Vec<&str> = track_uris
            .iter()
            .map(|u| u.trim())
            .filter(|u| u.starts_with("spotify:track:"))
            .collect();
        let mut added = 0u32;
        for chunk in valid_uris.chunks(100) {
            let resp = self
                .api
                .add_playlist_items(&created.id, chunk, None)
                .await?;
            created.snapshot_id = resp.snapshot_id;
            added = added.saturating_add(chunk.len() as u32);
        }
        created.track_count = created.track_count.max(added);
        Ok(created)
    }

    pub async fn load_listenbrainz_playlist_tracks(
        &self,
        identifier_or_mbid: &str,
        limit: usize,
    ) -> Result<ResolvedLbPlaylist, AppError> {
        Ok(self
            .discovery
            .resolve_listenbrainz_playlist(identifier_or_mbid, limit, 15)
            .await?)
    }

    pub async fn load_home_discovery_mix(
        &self,
        allow_network: bool,
    ) -> Result<Option<HomeDiscoveryMix>, AppError> {
        self.load_home_discovery_mix_internal(allow_network, None)
            .await
    }

    async fn load_home_discovery_mix_internal(
        &self,
        allow_network: bool,
        seed_hint: Option<&str>,
    ) -> Result<Option<HomeDiscoveryMix>, AppError> {
        let _guard = self.home_mix_lock.lock().await;

        let mut seed_artist = self
            .playback
            .snapshot()
            .current_track
            .filter(|t| matches!(t.source, TrackSource::Spotify))
            .and_then(|t| t.artists.into_iter().next())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        if seed_artist.is_none()
            && let Ok(history) = self.store.recent_history(10)
        {
            for row in history {
                if let Ok(tr) = serde_json::from_str::<TrackRef>(&row.track_json)
                    && matches!(tr.source, TrackSource::Spotify)
                    && let Some(art) = tr.artists.into_iter().next()
                    && !art.trim().is_empty()
                {
                    seed_artist = Some(art.trim().to_owned());
                    break;
                }
            }
        }

        if seed_artist.is_none()
            && let Ok(cached_tracks) = self.store.cached_playlist_tracks_sample(10)
        {
            for json in cached_tracks {
                if let Ok(tr) = serde_json::from_str::<TrackRef>(&json)
                    && matches!(tr.source, TrackSource::Spotify)
                    && let Some(art) = tr.artists.into_iter().next()
                    && !art.trim().is_empty()
                {
                    seed_artist = Some(art.trim().to_owned());
                    break;
                }
            }
        }

        if seed_artist.is_none()
            && let Some(hint) = seed_hint.map(str::trim).filter(|s| !s.is_empty())
        {
            seed_artist = Some(hint.to_owned());
        }

        if seed_artist.is_none()
            && allow_network
            && self.auth.status().connected
            && let Ok(top) = self.api.top_artists(TimeRange::ShortTerm, 5, 0).await
            && let Some(first) = top.items.into_iter().next()
            && !first.name.trim().is_empty()
        {
            seed_artist = Some(first.name.trim().to_owned());
        }

        let Some(seed) = seed_artist else {
            return Ok(None);
        };

        let (popularity, lastfm_key) = {
            let s = self.settings.lock();
            let pop = DiscoveryPopularity::from_key(&s.discovery_popularity);
            let k = s.lastfm_api_key.trim();
            (pop, (!k.is_empty()).then(|| k.to_owned()))
        };

        let mix = if allow_network {
            self.discovery
                .build_radio(RadioOptions {
                    seed: RadioSeed::Artist { name: seed.clone() },
                    popularity,
                    limit: 12,
                    exclude_uris: Vec::new(),
                    lastfm_api_key: lastfm_key,
                    max_spotify_searches: 8,
                    allow_network_resolve: true,
                    include_seed_track: false,
                })
                .await?
        } else {
            self.discovery
                .cached_home_mix(&seed, popularity, 12, lastfm_key)
                .await?
        };

        Ok(Some(HomeDiscoveryMix {
            seed_artist: seed,
            source: mix.source,
            tracks: mix.tracks.iter().map(TrackRef::from_api_track).collect(),
            cached_only: !allow_network,
            quota_limited: mix.quota_limited,
        }))
    }

    pub fn list_blocklist(&self) -> Result<Vec<BlocklistEntry>, AppError> {
        Ok(self.store.list_blocklist()?)
    }

    pub fn block_track(&self, uri_or_id: &str, display_name: &str) -> Result<(), AppError> {
        self.store
            .add_blocklist_entry("track", uri_or_id, display_name)?;
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn block_artist(&self, artist_name: &str) -> Result<(), AppError> {
        self.store
            .add_blocklist_entry("artist", artist_name, artist_name)?;
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn unblock_entry(&self, kind: &str, target_key: &str) -> Result<(), AppError> {
        let _ = self.store.remove_blocklist_entry(kind, target_key)?;
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn clear_blocklist(&self) -> Result<(), AppError> {
        self.store.clear_blocklist()?;
        self.refresh_stats_now();
        self.sync_state();
        Ok(())
    }

    pub fn set_jam_companion(&self, enabled: bool) -> JamSessionState {
        let upcoming = self.playback.queue().upcoming;
        self.jam.set_companion_enabled(enabled, &upcoming);
        let snap = self.jam.snapshot(
            &self.playback.snapshot(),
            &self.soloist.status(),
            &self.playback.connect_meta(),
        );
        self.autoplay.set_jam_suppressed(snap.is_active());
        self.sync_state();
        self.state().jam
    }

    pub fn set_jam_safe_queue(&self, enabled: bool) -> JamSessionState {
        self.jam.set_safe_queue_mode(enabled);
        self.sync_state();
        self.state().jam
    }

    pub async fn deactivate_soloist(&self) -> Result<(), AppError> {
        self.playback.deactivate_soloist().await?;
        self.sync_state();
        Ok(())
    }

    pub async fn activate_soloist(&self) -> Result<(), AppError> {
        if !self.soloist.status().logged_in {
            return Err(AppError::Message(self.soloist.not_ready_message()));
        }
        self.playback.set_explicit_remote_device(false);
        self.playback.set_preferred_remote_device(None);
        self.playback.clear_connect_meta();
        let activated = self
            .soloist
            .activate_and_wait(Duration::from_secs(4))
            .await?;
        if !activated {
            let soloist_name = self.soloist.status().device_name;
            let mut dev_id = self.soloist.device_id();
            if dev_id.is_none()
                && let Ok(devices) = self.api.devices().await
            {
                dev_id = devices
                    .into_iter()
                    .find(|d| d.name.eq_ignore_ascii_case(&soloist_name))
                    .and_then(|d| d.id);
            }
            if let Some(id) = dev_id {
                self.api.transfer_playback(&id, false).await?;
            }
        }
        self.playback.set_optimistic_soloist_target();
        self.sync_state();
        Ok(())
    }

    pub async fn add_to_queue(&self, uri: &str) -> Result<(), AppError> {
        self.playback.add_to_queue(uri).await?;
        self.jam.record_local_queue();
        self.sync_state();
        Ok(())
    }

    fn refresh_stats_now(&self) {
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

    fn on_manual_play_reset(&self) {
        self.autoplay.on_manual_playback_start();
        self.playback.set_autoplay_uris(Vec::new());
        self.sync_state();
    }

    fn reconcile_autoplay_queue(&self, upcoming_authoritative: bool) {
        let cur_uri = self
            .playback
            .snapshot()
            .current_track
            .map(|t| t.uri);
        let q = self.playback.queue();
        let active = self.autoplay.prune_with_upcoming(
            cur_uri.as_deref(),
            &q.upcoming,
            upcoming_authoritative,
        );
        self.playback.set_autoplay_uris(active.clone());
        self.jam.reconcile_queue(
            cur_uri.as_deref(),
            &q.upcoming,
            &q.local_queued_uris,
            &active,
        );
    }

    fn spawn_autoplay_check(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            engine.trigger_autoplay_check().await;
        });
    }

    pub async fn trigger_autoplay_check(self: &Arc<Self>) -> bool {
        let snapshot = self.playback.snapshot();
        let queue = self.playback.queue();
        let connected = self.auth.status().connected;
        let (popularity, lastfm_key) = {
            let s = self.settings.lock();
            let pop = DiscoveryPopularity::from_key(&s.discovery_popularity);
            let k = s.lastfm_api_key.trim();
            (pop, (!k.is_empty()).then(|| k.to_owned()))
        };
        let added = self
            .autoplay
            .maybe_refill(
                &self.discovery,
                &self.playback,
                &snapshot,
                &queue.upcoming,
                connected,
                popularity,
                lastfm_key,
                || self.sync_state(),
            )
            .await;
        self.sync_state();
        added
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
            self.playback.refresh_context_lookahead_from_store();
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
        let album = self.api.album(album_id).await?;
        if let Some(ref tracks) = album.tracks {
            let refs: Vec<TrackRef> = tracks
                .items
                .iter()
                .map(|t| TrackRef::from_simple_track(t, &album))
                .collect();
            if let Ok(json) = serde_json::to_string(&refs) {
                let _ = self.store.set_api_cache(
                    &format!("album_tracks:{album_id}"),
                    None,
                    &json,
                    24 * 3600,
                );
                self.playback.refresh_context_lookahead_from_store();
            }
        }
        Ok(album)
    }

    pub async fn load_artist_detail(&self, artist_id: &str) -> Result<ArtistDetail, AppError> {
        let artist_ids = [artist_id];
        let (artist_res, albums_res, follow_res) = tokio::join!(
            self.api.artist(artist_id),
            self.api.artist_albums(artist_id, "album,single", 10, 0),
            self.api.check_following_artists(&artist_ids),
        );
        let artist = artist_res?;
        let albums = propagate_critical_api_err(albums_res)?
            .map(|p| p.items.iter().map(AlbumSummary::from).collect())
            .unwrap_or_default();
        let following = propagate_critical_api_err(follow_res)?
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
        let soloist_name = self.soloist.status().device_name;
        let matching_dev = self
            .state_tx
            .borrow()
            .devices
            .iter()
            .find(|d| d.id.as_deref() == Some(device_id))
            .cloned();
        let is_soloist = self.soloist.device_id().as_deref() == Some(device_id)
            || matching_dev
                .as_ref()
                .is_some_and(|d| d.name.eq_ignore_ascii_case(&soloist_name));

        if !is_soloist {
            // Stop & yield local Soloist BEFORE transferring so both devices never play at once.
            let _ = self.playback.deactivate_soloist().await;
        }

        self.api.transfer_playback(device_id, play).await?;
        self.playback.set_explicit_remote_device(!is_soloist);
        self.playback
            .set_preferred_remote_device((!is_soloist).then(|| device_id.to_owned()));

        if is_soloist {
            self.playback.clear_connect_meta();
            self.playback.set_optimistic_soloist_target();
            if !self.soloist.status().is_active && self.soloist.status().logged_in {
                let _ = self.soloist.send_command(SoloistCommand::Activate).await;
            }
        } else {
            let dev_name = matching_dev
                .as_ref()
                .map(|d| d.name.as_str())
                .unwrap_or("Connect Device");
            self.playback
                .set_optimistic_remote_target(device_id, dev_name);
        }

        self.state_tx.send_modify(|s| {
            for dev in &mut s.devices {
                dev.is_active = dev.id.as_deref() == Some(device_id);
            }
        });
        let _ = self.playback.refresh_connect_state().await;
        self.sync_state();
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.discord.trigger_shutdown();
        self.playback.stop_local_playback().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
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
                            if let SoloistEvent::Error { message } = &session_ev.event {
                                let _ = engine.events_tx.send(AppEvent::Error(message.clone()));
                            }
                            let is_relevant = matches!(
                                session_ev.event,
                                SoloistEvent::PlaybackState(_)
                                    | SoloistEvent::TrackChanged { .. }
                                    | SoloistEvent::PlaybackChanged { .. }
                                    | SoloistEvent::OptionsChanged { .. }
                                    | SoloistEvent::QueueChanged { .. }
                            );
                            if is_relevant {
                                let authoritative = matches!(
                                    session_ev.event,
                                    SoloistEvent::QueueChanged { .. }
                                );
                                engine.reconcile_autoplay_queue(authoritative);
                                engine.spawn_autoplay_check();
                            }
                            engine.sync_state();
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            engine.reconcile_autoplay_queue(false);
                            engine.sync_state();
                            continue;
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }));
        }

        // Watch Soloist status (probe Connect before auto-activating to avoid stealing MADDY_PC)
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
                            let eng = Arc::clone(&engine);
                            tokio::spawn(async move {
                                if eng.auth.status().connected {
                                    let _ = eng.playback.refresh_connect_state().await;
                                }
                                let snap = eng.playback.snapshot();
                                let cur_status = eng.soloist.status();
                                if cur_status.state == SoloistState::Ready
                                    && cur_status.logged_in
                                    && !cur_status.is_active
                                    && !eng.playback.is_explicit_remote()
                                    && snap.status != PlaybackStatus::Playing
                                {
                                    let _ = eng.soloist.send_command(SoloistCommand::Activate).await;
                                }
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
                    engine.discord.update_snapshot(snap.clone());
                    engine.scrobble.on_playback_snapshot(&snap).await;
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

        // Watch LocalAudioEngine state & auto-advance local queue
        if let Some(mut rx) = self.playback.local_audio_subscribe() {
            let engine = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let st = rx.borrow().clone();
                    engine.playback.handle_local_audio_state(&st).await;
                    engine.sync_state();
                }
            }));
        }

        // Watch Scrobble & Discord RPC status
        {
            let engine = Arc::clone(self);
            let mut rx = self.scrobble.subscribe_status();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }
        {
            let engine = Arc::clone(self);
            let mut rx = self.discord.subscribe_status();
            handles.push(tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    engine.sync_state();
                }
            }));
        }

        // Discord Rich Presence background IPC loop
        {
            let discord = Arc::clone(&self.discord);
            handles.push(tokio::spawn(async move {
                discord.run_loop().await;
            }));
        }

        // Scrobble accumulation & retry flush ticker (every 5s while playing)
        {
            let engine = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                let start = tokio::time::Instant::now() + Duration::from_secs(5);
                let mut ticker = tokio::time::interval_at(start, Duration::from_secs(5));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut tick_count: u64 = 0;
                loop {
                    ticker.tick().await;
                    tick_count = tick_count.wrapping_add(1);
                    let snap = engine.playback.snapshot();
                    if snap.status == PlaybackStatus::Playing {
                        engine.scrobble.on_playback_snapshot(&snap).await;
                    }
                    if tick_count.is_multiple_of(6) {
                        engine.scrobble.flush_retries().await;
                    }
                }
            }));
        }

        // Poll Remote Connect playback, deep queue tail & split-brain guard cleanly
        {
            let engine = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                let start = tokio::time::Instant::now() + Duration::from_secs(10);
                let mut ticker = tokio::time::interval_at(start, Duration::from_secs(10));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut quota_paused_until: Option<Instant> = None;
                let mut last_split_brain_check = Instant::now();
                let mut last_paused_connect_poll: Option<Instant> = None;
                let mut last_deep_queue_anchor: Option<String> = None;
                let mut hydration_attempted: HashMap<String, Instant> = HashMap::new();
                loop {
                    ticker.tick().await;
                    if !engine.auth.status().connected {
                        continue;
                    }
                    if quota_paused_until.is_some_and(|until| Instant::now() < until) {
                        continue;
                    }
                    if hydration_attempted.len() > 200 {
                        let cutoff = Instant::now() - Duration::from_secs(300);
                        hydration_attempted.retain(|_, ts| *ts >= cutoff);
                    }

                    if engine.soloist.status().is_active {
                        let jam_enabled = engine.jam.is_companion_enabled();
                        let pb = engine.playback.snapshot();
                        let q_snap = engine.playback.queue();
                        let cur_uri = pb.current_track.as_ref().map(|t| t.uri.clone());
                        let cur_missing_name = pb
                            .current_track
                            .as_ref()
                            .is_some_and(|t| {
                                t.name.trim().is_empty()
                                    && !hydration_attempted
                                        .get(&t.uri)
                                        .is_some_and(|ts| ts.elapsed() < Duration::from_secs(300))
                            });
                        let q_missing_name = q_snap.upcoming.iter().any(|t| {
                            t.name.trim().is_empty()
                                && !hydration_attempted
                                    .get(&t.uri)
                                    .is_some_and(|ts| ts.elapsed() < Duration::from_secs(300))
                        });
                        let anchor = format!(
                            "{}|{}",
                            cur_uri.as_deref().unwrap_or(""),
                            q_snap.upcoming.first().map(|t| t.uri.as_str()).unwrap_or("")
                        );
                        let need_deep_queue = pb.status == PlaybackStatus::Playing
                            && !anchor.is_empty()
                            && last_deep_queue_anchor.as_deref() != Some(anchor.as_str())
                            && q_snap.upcoming.len() <= 10;
                        let need_split_brain_probe =
                            last_split_brain_check.elapsed() >= Duration::from_secs(45);

                        if !cur_missing_name
                            && !q_missing_name
                            && !jam_enabled
                            && !need_deep_queue
                            && !need_split_brain_probe
                        {
                            continue;
                        }

                        if cur_missing_name || jam_enabled || need_split_brain_probe {
                            last_split_brain_check = Instant::now();
                            match engine.playback.refresh_connect_state().await {
                                Ok(()) => {}
                                Err(PlaybackError::SpotifyApi(ApiError::QuotaExceeded { .. })) => {
                                    quota_paused_until =
                                        Some(Instant::now() + Duration::from_secs(600));
                                    continue;
                                }
                                Err(_) => {}
                            }
                            if !engine.soloist.status().is_active {
                                engine.sync_state();
                                continue;
                            }
                        }

                        if cur_missing_name || q_missing_name || jam_enabled || need_deep_queue {
                            if let Some(ref uri) = cur_uri
                                && cur_missing_name
                            {
                                hydration_attempted.insert(uri.clone(), Instant::now());
                            }
                            for tr in &q_snap.upcoming {
                                if tr.name.trim().is_empty() {
                                    hydration_attempted.insert(tr.uri.clone(), Instant::now());
                                }
                            }
                            last_deep_queue_anchor = Some(anchor);
                            match engine.api.queue().await {
                                Ok(q) => {
                                    engine.playback.hydrate_from_connect_queue(
                                        q.currently_playing.as_ref(),
                                        &q.queue,
                                    );
                                    if jam_enabled {
                                        let q_tracks: Vec<TrackRef> =
                                            q.queue.iter().map(TrackRef::from_api_track).collect();
                                        let snap_cur = engine
                                            .playback
                                            .snapshot()
                                            .current_track
                                            .map(|t| t.uri);
                                        let q_state = engine.playback.queue();
                                        let upcoming_for_jam = if q_tracks.is_empty() {
                                            q_state.upcoming.as_slice()
                                        } else {
                                            q_tracks.as_slice()
                                        };
                                        engine.jam.reconcile_queue(
                                            snap_cur.as_deref(),
                                            upcoming_for_jam,
                                            &q_state.local_queued_uris,
                                            &q_state.autoplay_uris,
                                        );
                                    }
                                    engine.sync_state();
                                }
                                Err(ApiError::QuotaExceeded { .. }) => {
                                    quota_paused_until =
                                        Some(Instant::now() + Duration::from_secs(600));
                                }
                                Err(_) => {}
                            }
                        }
                        continue;
                    }

                    // RemoteConnect / idle mode: back off paused/idle Connect polling to 30s.
                    let prev_snap = engine.playback.snapshot();
                    if prev_snap.status != PlaybackStatus::Playing
                        && last_paused_connect_poll
                            .is_some_and(|ts| ts.elapsed() < Duration::from_secs(30))
                    {
                        continue;
                    }
                    last_paused_connect_poll = Some(Instant::now());

                    match engine.playback.refresh_connect_state().await {
                        Ok(()) => {}
                        Err(PlaybackError::SpotifyApi(ApiError::QuotaExceeded { .. })) => {
                            quota_paused_until = Some(Instant::now() + Duration::from_secs(600));
                            continue;
                        }
                        Err(_) => {}
                    }
                    if engine.soloist.status().is_active {
                        continue;
                    }
                    let snap_after = engine.playback.snapshot();
                    if snap_after.status != PlaybackStatus::Playing {
                        continue;
                    }
                    last_paused_connect_poll = None;

                    match engine.api.queue().await {
                        Ok(q) => {
                            let upcoming: Vec<TrackRef> =
                                q.queue.iter().map(TrackRef::from_api_track).collect();
                            let cur_uri = snap_after.current_track.map(|t| t.uri);
                            let active_auto = engine.autoplay.prune_with_upcoming(
                                cur_uri.as_deref(),
                                &upcoming,
                                true,
                            );
                            engine
                                .playback
                                .set_remote_upcoming(upcoming.clone(), active_auto.clone());
                            let local_uris = engine.playback.queue().local_queued_uris;
                            engine.jam.reconcile_queue(
                                cur_uri.as_deref(),
                                &upcoming,
                                &local_uris,
                                &active_auto,
                            );
                            engine.sync_state();
                        }
                        Err(ApiError::QuotaExceeded { .. }) => {
                            quota_paused_until = Some(Instant::now() + Duration::from_secs(600));
                        }
                        Err(_) => {}
                    }
                }
            }));
        }

        *self.tasks.lock() = handles;
    }

    async fn resolve_recent_playlists(
        &self,
        recent_ids: Vec<String>,
        my_playlists: &[PlaylistSummary],
        cap: usize,
    ) -> Vec<PlaylistSummary> {
        let by_id: HashMap<&str, &PlaylistSummary> = my_playlists
            .iter()
            .map(|p| (p.id.as_str(), p))
            .collect();
        let mut out = Vec::with_capacity(cap);
        let mut seen = HashSet::with_capacity(cap);
        let mut remote_fetches = 0_u8;

        for pid in recent_ids {
            if !seen.insert(pid.clone()) {
                continue;
            }
            if let Some(local) = by_id.get(pid.as_str()) {
                out.push((*local).clone());
            } else if remote_fetches < 4 {
                remote_fetches += 1;
                if let Ok(pl) = self.api.playlist(&pid).await {
                    let summary = PlaylistSummary {
                        id: pl.id,
                        uri: pl.uri,
                        name: pl.name,
                        description: pl.description.unwrap_or_default(),
                        owner_name: pl.owner.display_name.unwrap_or(pl.owner.id),
                        snapshot_id: pl.snapshot_id,
                        track_count: pl
                            .items
                            .as_ref()
                            .map(|p| p.total)
                            .unwrap_or(0),
                        cover_url: pl
                            .images
                            .as_ref()
                            .and_then(|imgs| imgs.first())
                            .map(|i| i.url.clone())
                            .unwrap_or_default(),
                        public: pl.public.unwrap_or(false),
                    };
                    out.push(summary);
                }
            }
            if out.len() >= cap {
                return out;
            }
        }

        for pl in my_playlists {
            if seen.insert(pl.id.clone()) {
                out.push(pl.clone());
                if out.len() >= cap {
                    break;
                }
            }
        }
        out
    }

    fn sync_state(&self) {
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

fn read_cached_json<T: for<'de> Deserialize<'de>>(store: &Store, key: &str) -> Option<T> {
    let cached = store.get_api_cache(key).ok().flatten()?;
    if !cached.is_fresh {
        return None;
    }
    serde_json::from_str::<T>(&cached.payload_json).ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(windows)]
fn local_hour_and_utc_offset() -> (u8, i64) {
    #[repr(C)]
    struct SystemTimeWin {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
    }
    let mut local = SystemTimeWin {
        w_year: 0,
        w_month: 0,
        w_day_of_week: 0,
        w_day: 0,
        w_hour: 0,
        w_minute: 0,
        w_second: 0,
        w_milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut local) };
    let local_hour = (local.w_hour % 24) as u8;
    let now_utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let local_days = days_from_civil(
        i64::from(local.w_year),
        i64::from(local.w_month.clamp(1, 12)),
        i64::from(local.w_day.clamp(1, 31)),
    );
    let local_secs = local_days * 86_400
        + i64::from(local.w_hour) * 3600
        + i64::from(local.w_minute) * 60
        + i64::from(local.w_second);
    let raw_diff = local_secs - now_utc;
    let rounded = ((raw_diff + if raw_diff >= 0 { 450 } else { -450 }) / 900) * 900;
    (local_hour, rounded.clamp(-12 * 3600, 14 * 3600))
}

#[cfg(not(windows))]
fn local_hour_and_utc_offset() -> (u8, i64) {
    let now_utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (((now_utc.rem_euclid(86_400)) / 3600) as u8, 0)
}

fn collect_recent_playlist_ids(
    recent_api: Option<&spite_api::CursorPaging<spite_api::PlayHistoryItem>>,
    store: &Store,
) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut push_ctx = |uri: &str| {
        if let Some(id) = uri.strip_prefix("spotify:playlist:")
            && !id.trim().is_empty()
            && seen.insert(id.to_owned())
        {
            ids.push(id.to_owned());
        }
    };
    if let Some(cursor) = recent_api {
        for item in &cursor.items {
            if let Some(ctx) = item.context.as_ref() {
                push_ctx(&ctx.uri);
            }
        }
    }
    if let Ok(local_rows) = store.recent_history(40) {
        for row in local_rows {
            if let Some(uri) = row.context_uri.as_deref() {
                push_ctx(uri);
            }
        }
    }
    ids
}

fn propagate_critical_api_err<T>(res: Result<T, ApiError>) -> Result<Option<T>, AppError> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(
            err @ (ApiError::QuotaExceeded { .. }
            | ApiError::Forbidden { .. }
            | ApiError::NotAuthenticated),
        ) => Err(AppError::Api(err)),
        Err(_) => Ok(None),
    }
}

fn paging_next_offset(offset: u32, items_len: usize, total: u32, has_next: bool) -> Option<u32> {
    if items_len == 0 {
        return None;
    }
    let next = offset.saturating_add(items_len as u32);
    if has_next || next < total {
        Some(next)
    } else {
        None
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
