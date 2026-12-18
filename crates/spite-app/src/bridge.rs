use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use spite_api::{Album, ConnectDevice, ConnectQueue, Playlist, TimeRange};
use spite_core::{
    AppCommand, AppEngine, AppEvent, AppState, ArtistDetail, DiscoverFeed, HomeDashboard,
    LibraryOverview, SearchBundle, TrackRef,
};
use spite_discovery::ArtistRadioResult;
use spite_lyrics::Lyrics;
use spite_lyrics::providers::{TrackQuery, fetch_lyrics};
use spite_soloist::RepeatMode;
use spite_store::AppPaths;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{Mutex as TokioMutex, mpsc::{self as tokio_mpsc, UnboundedSender}};

#[allow(dead_code)]
pub enum UiRequest {
    ConfigureClientId(String),
    StartAuth,
    CancelAuth,
    DisconnectAuth,
    CompleteSetup,
    SaveSoloistKey(String),
    ClearSoloistKey,
    SetSoloistEnabled(bool),
    RestartSoloist,
    ActivateSoloist,
    InstallOrUpdateSoloist,
    SaveCacheLimit(u64),
    SaveListenBrainzUser(String),
    SetTheme(String),
    SetFloatingPlayerBar(bool),
    SetDynamicAccent(bool),
    SetSidebarCollapsed(bool),
    SetAppearanceMode(String),
    SetReactToCover(bool),
    SetAccentSource(String),
    SetWindowBackdrop(String),
    SetRenderer(String),
    SetPlayerBarMode(String),
    SetSidebarWidth(f32),
    SetPinnedPlaylists(Vec<String>),
    SetCenteredSearch(bool),
    SetClassicTitlebar(bool),
    SetBgSpeed(f32),
    SetBgBrightness(f32),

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
    RefreshDevices,
    RefreshConnectState,

    LoadHome,
    LoadTopTracks(TimeRange),
    LoadDiscover { fresh_days: u16 },
    LoadArtistRadio(String),
    Search(String),
    LoadLibrary,
    LoadPlaylist(String),
    LoadAlbum(String),
    LoadArtist(String),
    LoadQueue,

    CreatePlaylist {
        name: String,
        description: Option<String>,
        public: bool,
    },
    UpdatePlaylistDetails {
        id: String,
        name: Option<String>,
        description: Option<String>,
        public: Option<bool>,
    },
    AddToPlaylist {
        playlist_id: String,
        track_uri: String,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        track_uri: String,
        snapshot_id: Option<String>,
    },
    ReorderPlaylistItems {
        playlist_id: String,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<String>,
    },
    ToggleSaveTrack(String),
    ToggleSaveAlbum(String),
    ToggleFollowArtist(String),

    FetchLyrics(TrackQuery),
    SaveLyricsOffset {
        track_key: String,
        offset_ms: i32,
    },
}

pub enum UiResponse {
    StateChanged(Box<AppState>),
    Event(Box<AppEvent>),
    AuthUrlOpened,
    HomeLoaded(HomeDashboard),
    TopTracksLoaded(Vec<TrackRef>),
    DiscoverLoaded(DiscoverFeed),
    ArtistRadioLoaded(ArtistRadioResult),
    SearchLoaded(SearchBundle),
    LibraryLoaded(LibraryOverview),
    PlaylistLoaded(Box<Playlist>),
    AlbumLoaded { album: Box<Album>, saved: bool },
    ArtistLoaded(Box<ArtistDetail>),
    QueueLoaded(Box<ConnectQueue>),
    DevicesLoaded(Vec<ConnectDevice>),
    SavedTrackIdsChecked { ids: Vec<String>, saved: Vec<bool> },
    PlaylistMutated { playlist_id: String, msg: String },
    TrackSaveToggled { id: String, saved: bool },
    AlbumSaveToggled { id: String, saved: bool },
    ArtistFollowToggled { id: String, following: bool },
    LyricsLoaded {
        track_key: String,
        result: Result<Option<Lyrics>, String>,
    },
    Toast(String),
    Error(String),
}

pub struct Bridge {
    rt: Runtime,
    engine: Arc<AppEngine>,
    #[allow(dead_code)]
    data_dir: PathBuf,
    themes_dir: PathBuf,
    req_tx: UnboundedSender<UiRequest>,
    res_rx: Receiver<UiResponse>,
}

impl Bridge {
    pub fn new(ctx: egui::Context) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("spite-runtime")
            .build()
            .map_err(|e| format!("failed to build async runtime: {e}"))?;

        let paths = AppPaths::discover().map_err(|e| format!("failed to resolve paths: {e}"))?;
        let data_dir = paths.data_dir.clone();
        let cache_dir = paths.cache_dir.clone();
        let themes_dir = paths.themes_dir.clone();
        let lyrics_http = reqwest::Client::builder()
            .user_agent("spite-fy/0.2.0")
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let engine = {
            let _guard = rt.enter();
            AppEngine::boot(paths, None).map_err(|e| format!("failed to boot engine: {e}"))?
        };

        let restored = rt.block_on(engine.restore());
        if restored.settings.soloist_enabled && restored.soloist.has_api_key {
            let soloist = Arc::clone(engine.soloist());
            rt.spawn(async move {
                let _ = soloist.start().await;
            });
        }

        let (req_tx, mut req_rx) = tokio_mpsc::unbounded_channel::<UiRequest>();
        let (res_tx, res_rx) = mpsc::channel::<UiResponse>();

        // Watch reactive state snapshots
        {
            let mut state_rx = engine.subscribe_state();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                while state_rx.changed().await.is_ok() {
                    let next = state_rx.borrow().clone();
                    if res_tx.send(UiResponse::StateChanged(Box::new(next))).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }

        // Watch reactive AppEvents
        {
            let mut ev_rx = engine.subscribe_events();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                while let Ok(ev) = ev_rx.recv().await {
                    if res_tx.send(UiResponse::Event(Box::new(ev))).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }

        // Dispatch UI requests asynchronously
        {
            let engine = Arc::clone(&engine);
            let handle = rt.handle().clone();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            let cache_dir = cache_dir.clone();
            let lyrics_http = lyrics_http.clone();
            let mutation_lock = Arc::new(TokioMutex::new(()));
            rt.spawn(async move {
                while let Some(req) = req_rx.recv().await {
                    let eng = Arc::clone(&engine);
                    let tx = res_tx.clone();
                    let ui_ctx = ctx.clone();
                    let cd = cache_dir.clone();
                    let lhttp = lyrics_http.clone();
                    let mlock = Arc::clone(&mutation_lock);
                    handle.spawn(async move {
                        handle_request(&eng, &lhttp, &cd, &mlock, req, &tx).await;
                        ui_ctx.request_repaint();
                    });
                }
            });
        }

        Ok(Self {
            rt,
            engine,
            data_dir,
            themes_dir,
            req_tx,
            res_rx,
        })
    }

    #[allow(dead_code)]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn themes_dir(&self) -> &Path {
        &self.themes_dir
    }

    pub fn runtime_handle(&self) -> Handle {
        self.rt.handle().clone()
    }

    pub fn initial_state(&self) -> AppState {
        self.engine.state()
    }

    pub fn send(&self, req: UiRequest) {
        let _ = self.req_tx.send(req);
    }

    pub fn try_recv(&self) -> Option<UiResponse> {
        self.res_rx.try_recv().ok()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.rt.block_on(self.engine.shutdown());
    }
}

async fn handle_request(
    engine: &Arc<AppEngine>,
    lyrics_http: &reqwest::Client,
    cache_dir: &Path,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) {
    match req {
        UiRequest::ConfigureClientId(id) => {
            let _guard = mutation_lock.lock().await;
            engine.dispatch(AppCommand::ConfigureClientId(id)).await;
        }
        UiRequest::StartAuth => {
            let _guard = mutation_lock.lock().await;
            match engine.start_auth().await {
                Ok(started) => {
                    open_browser(&started.url);
                    let _ = tx.send(UiResponse::AuthUrlOpened);
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::CancelAuth => {
            let _guard = mutation_lock.lock().await;
            engine.cancel_auth().await;
        }
        UiRequest::DisconnectAuth => {
            let _guard = mutation_lock.lock().await;
            engine.dispatch(AppCommand::DisconnectAuth).await;
        }
        UiRequest::CompleteSetup => {
            let _guard = mutation_lock.lock().await;
            match engine.save_settings(|s| s.setup_completed = true) {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("Setup complete.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SaveSoloistKey(key) => {
            let _guard = mutation_lock.lock().await;
            match engine.soloist().save_api_key(&key).await {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("Soloist API key saved.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ClearSoloistKey => {
            let _guard = mutation_lock.lock().await;
            engine.dispatch(AppCommand::ClearSoloistKey).await;
        }
        UiRequest::SetSoloistEnabled(enabled) => {
            let _guard = mutation_lock.lock().await;
            engine.dispatch(AppCommand::SetSoloistEnabled(enabled)).await;
        }
        UiRequest::RestartSoloist => engine.dispatch(AppCommand::RestartSoloist).await,
        UiRequest::ActivateSoloist => {
            let _ = engine
                .soloist()
                .send_command(spite_soloist::SoloistCommand::Activate)
                .await
                .map_err(|e| {
                    let _ = tx.send(UiResponse::Error(e.to_string()));
                });
        }
        UiRequest::InstallOrUpdateSoloist => match engine.soloist().check_for_update().await {
            Ok(out) => {
                let _ = tx.send(UiResponse::Toast(out.message));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SaveCacheLimit(mb) => {
            let _guard = mutation_lock.lock().await;
            engine.soloist().set_cache_limit_mb(mb);
            match engine.save_settings(|s| s.soloist_cache_limit_mb = mb) {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("Cache limit updated.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SaveListenBrainzUser(user) => {
            let _guard = mutation_lock.lock().await;
            match engine.save_settings(|s| s.listenbrainz_username = user.trim().to_owned()) {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("ListenBrainz username saved.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetTheme(theme_id) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.theme_id = theme_id) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetFloatingPlayerBar(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.floating_player_bar = enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetDynamicAccent(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.dynamic_accent = enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetSidebarCollapsed(collapsed) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.sidebar_collapsed = collapsed) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetAppearanceMode(mode) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.appearance_mode = mode) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetReactToCover(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| {
                s.react_to_cover = enabled;
                s.dynamic_accent = enabled;
            }) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetAccentSource(src) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.accent_source = src) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetWindowBackdrop(backdrop) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.window_backdrop = backdrop) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetRenderer(renderer) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.renderer = renderer) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetPlayerBarMode(mode) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| {
                s.player_bar_mode = mode.clone();
                s.floating_player_bar = mode == "floating";
            }) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetSidebarWidth(width) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.sidebar_width = width) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetPinnedPlaylists(pinned) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.pinned_playlists = pinned) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetCenteredSearch(centered) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.centered_search = centered) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetClassicTitlebar(classic) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.classic_titlebar = classic) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetBgSpeed(speed) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.bg_speed = speed) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetBgBrightness(brightness) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.save_settings(|s| s.bg_brightness = brightness) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::Play => engine.dispatch(AppCommand::Play).await,
        UiRequest::PlayUri(uri) => engine.dispatch(AppCommand::PlayUri(uri)).await,
        UiRequest::Pause => engine.dispatch(AppCommand::Pause).await,
        UiRequest::Next => engine.dispatch(AppCommand::Next).await,
        UiRequest::Prev => engine.dispatch(AppCommand::Prev).await,
        UiRequest::Seek(ms) => engine.dispatch(AppCommand::Seek(ms)).await,
        UiRequest::SetVolume(vol) => engine.dispatch(AppCommand::SetVolume(vol)).await,
        UiRequest::SetShuffle(s) => engine.dispatch(AppCommand::SetShuffle(s)).await,
        UiRequest::SetRepeat(r) => engine.dispatch(AppCommand::SetRepeat(r)).await,
        UiRequest::AddToQueue(uri) => match engine.playback().add_to_queue(&uri).await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast("Added to queue.".to_owned()));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::TransferDevice { device_id, play } => {
            engine
                .dispatch(AppCommand::TransferDevice { device_id, play })
                .await;
        }
        UiRequest::RefreshDevices => match engine.devices().await {
            Ok(list) => {
                let _ = tx.send(UiResponse::DevicesLoaded(list));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RefreshConnectState => {
            if let Err(err) = engine.playback().refresh_connect_state().await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::LoadHome => match engine.load_home().await {
            Ok(dash) => {
                check_saved_batch(engine, &dash.top_tracks, tx).await;
                let _ = tx.send(UiResponse::HomeLoaded(dash));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadTopTracks(range) => match engine.load_top_tracks(range, 12).await {
            Ok(tracks) => {
                check_saved_batch(engine, &tracks, tx).await;
                let _ = tx.send(UiResponse::TopTracksLoaded(tracks));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadDiscover { fresh_days } => match engine.load_discover(fresh_days).await {
            Ok(feed) => {
                let _ = tx.send(UiResponse::DiscoverLoaded(feed));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadArtistRadio(artist) => {
            match engine.discovery().artist_radio(&artist, 12).await {
                Ok(radio) => {
                    let _ = tx.send(UiResponse::ArtistRadioLoaded(radio));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::Search(query) => match engine.search(&query, 10).await {
            Ok(bundle) => {
                check_saved_batch(engine, &bundle.tracks, tx).await;
                let _ = tx.send(UiResponse::SearchLoaded(bundle));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadLibrary => match engine.load_library().await {
            Ok(lib) => {
                let _ = tx.send(UiResponse::LibraryLoaded(lib));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadPlaylist(id) => match engine.load_playlist(&id).await {
            Ok(pl) => {
                let refs: Vec<TrackRef> = pl
                    .item_list()
                    .iter()
                    .filter_map(|i| i.track())
                    .map(TrackRef::from_api_track)
                    .collect();
                check_saved_batch(engine, &refs, tx).await;
                let _ = tx.send(UiResponse::PlaylistLoaded(Box::new(pl)));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadAlbum(id) => match engine.load_album(&id).await {
            Ok(album) => {
                let saved = engine
                    .api()
                    .check_saved_albums(&[&id])
                    .await
                    .ok()
                    .and_then(|v| v.into_iter().next())
                    .unwrap_or(false);
                let _ = tx.send(UiResponse::AlbumLoaded {
                    album: Box::new(album),
                    saved,
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadArtist(id) => match engine.load_artist_detail(&id).await {
            Ok(detail) => {
                check_saved_batch(engine, &detail.top_tracks, tx).await;
                let _ = tx.send(UiResponse::ArtistLoaded(Box::new(detail)));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadQueue => match engine.load_queue().await {
            Ok(q) => {
                let _ = tx.send(UiResponse::QueueLoaded(Box::new(q)));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::CreatePlaylist {
            name,
            description,
            public,
        } => match engine
            .create_playlist(&name, description.as_deref(), public)
            .await
        {
            Ok(created) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id: created.id,
                    msg: format!("Created playlist \"{}\".", created.name),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::UpdatePlaylistDetails {
            id,
            name,
            description,
            public,
        } => match engine
            .update_playlist_details(&id, name.as_deref(), description.as_deref(), public)
            .await
        {
            Ok(()) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id: id,
                    msg: "Updated playlist details.".to_owned(),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::AddToPlaylist {
            playlist_id,
            track_uri,
        } => match engine
            .add_to_playlist(&playlist_id, &[track_uri.as_str()])
            .await
        {
            Ok(_) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id,
                    msg: "Added track to playlist.".to_owned(),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RemoveFromPlaylist {
            playlist_id,
            track_uri,
            snapshot_id,
        } => match engine
            .remove_from_playlist(&playlist_id, &[track_uri.as_str()], snapshot_id.as_deref())
            .await
        {
            Ok(_) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id,
                    msg: "Removed track from playlist.".to_owned(),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ReorderPlaylistItems {
            playlist_id,
            range_start,
            insert_before,
            range_length,
            snapshot_id,
        } => match engine
            .reorder_playlist_items(
                &playlist_id,
                range_start,
                insert_before,
                range_length,
                snapshot_id.as_deref(),
            )
            .await
        {
            Ok(_) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id,
                    msg: "Reordered playlist tracks.".to_owned(),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                if let Ok(pl) = engine.load_playlist(&playlist_id).await {
                    let _ = tx.send(UiResponse::PlaylistLoaded(Box::new(pl)));
                }
            }
        },
        UiRequest::ToggleSaveTrack(id) => match engine.toggle_save_track(&id).await {
            Ok(saved) => {
                let _ = tx.send(UiResponse::TrackSaveToggled { id, saved });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ToggleSaveAlbum(id) => match engine.toggle_save_album(&id).await {
            Ok(saved) => {
                let _ = tx.send(UiResponse::AlbumSaveToggled { id, saved });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ToggleFollowArtist(id) => match engine.toggle_follow_artist(&id).await {
            Ok(following) => {
                let _ = tx.send(UiResponse::ArtistFollowToggled { id, following });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::FetchLyrics(query) => {
            let track_key = query.track_key.clone();
            let result = fetch_lyrics(lyrics_http, cache_dir, &query).await;
            let _ = tx.send(UiResponse::LyricsLoaded { track_key, result });
        }
        UiRequest::SaveLyricsOffset {
            track_key,
            offset_ms,
        } => {
            spite_lyrics::cache::save_offset(cache_dir, &track_key, offset_ms);
        }
    }
}

async fn check_saved_batch(
    engine: &AppEngine,
    tracks: &[TrackRef],
    tx: &mpsc::Sender<UiResponse>,
) {
    let ids: Vec<String> = tracks
        .iter()
        .map(|t| t.id.trim().to_owned())
        .filter(|id| !id.is_empty())
        .take(40)
        .collect();
    if ids.is_empty() {
        return;
    }
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    if let Ok(saved) = engine.check_saved_tracks(&refs).await {
        let _ = tx.send(UiResponse::SavedTrackIdsChecked { ids, saved });
    }
}

pub fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

pub fn read_dotenv_client_id() -> Option<String> {
    if let Ok(val) = std::env::var("SPOTIFY_CLIENT_ID")
        && !val.trim().is_empty()
    {
        return Some(val.trim().to_owned());
    }
    if let Ok(raw) = std::fs::read_to_string(".env") {
        return parse_dotenv_var(&raw, "SPOTIFY_CLIENT_ID");
    }
    None
}

pub fn parse_dotenv_var(contents: &str, key: &str) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() != key {
            continue;
        }
        let val = rhs.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        let trimmed = unquoted.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_dotenv_var;

    #[test]
    fn parses_dotenv_client_id_cleanly() {
        let raw = "# secret\nSPOTIFY_CLIENT_ID = \"0123456789abcdef0123456789abcdef\"\n";
        assert_eq!(
            parse_dotenv_var(raw, "SPOTIFY_CLIENT_ID").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
    }
}
