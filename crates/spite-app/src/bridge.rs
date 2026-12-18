use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use spite_api::{
    Album, ConnectDevice, ConnectQueue, Paging, PlayOffset, Playlist, PlaylistTrackItem,
    SearchType, TimeRange,
};
use spite_core::{
    AlbumSummary, AppCommand, AppEngine, AppEvent, AppState, ArtistDetail, ArtistSummary,
    DiscoverFeed, HistoryEntry, HomeDashboard, HomeDiscoveryMix, LibraryOverview, PagedList,
    PersonalMix, PlaylistSummary, SearchBundle, TrackRef,
};
use spite_discovery::{
    CreatedForPlaylist, DiscoveryPopularity, RadioMixResult, RadioSeed, ResolvedLbPlaylist,
};
use spite_lyrics::Lyrics;
use spite_lyrics::providers::{TrackQuery, fetch_lyrics};
use spite_soloist::RepeatMode;
use spite_store::{AppPaths, BlocklistEntry, PlaylistFolder};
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
    SaveLastFmApiKey(String),
    SetAutoplayEnabled(bool),
    SetAutoplaySuppressed(bool),
    SetDiscoveryPopularity(DiscoveryPopularity),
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
    PlayUriForce(String),
    PlayContext {
        context_uri: String,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<String>,
    },
    PlayContextWithFallback {
        context_uri: String,
        offset: Option<PlayOffset>,
        fallback_uris: Vec<String>,
        start_index: usize,
    },
    PlayTrackList {
        uris: Vec<String>,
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
    SetJamCompanion(bool),
    SetJamSafeQueue(bool),
    DeactivateSoloist,
    OpenJamInviteUrl(String),
    TransferDevice { device_id: String, play: bool },
    RefreshDevices,
    RefreshConnectState,

    LoadHome(TimeRange),
    LoadTopTracks(TimeRange),
    RefreshHomeMix,
    LoadMadeForYou { force_refresh: bool },
    LoadDiscover { fresh_days: u16 },
    BuildRadio {
        generation: u64,
        seed: RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
    },
    SaveRadioAsPlaylist {
        name: String,
        description: Option<String>,
        uris: Vec<String>,
    },
    LoadListenBrainzPlaylist(CreatedForPlaylist),
    LoadBlocklist,
    BlockTrack {
        uri_or_id: String,
        name: String,
    },
    BlockArtist(String),
    UnblockEntry {
        kind: String,
        target_key: String,
    },
    ClearBlocklist,
    Search(String),
    SearchMore {
        query: String,
        kind: SearchType,
        offset: u32,
    },
    LoadLibrary,
    LoadPlaylist(String),
    LoadPlaylistMore { id: String, offset: u32 },
    LoadSavedTracksMore { offset: u32 },
    LoadSavedAlbumsMore { offset: u32 },
    LoadPlaylistsMore { offset: u32 },
    LoadFollowedArtistsMore { after: String },
    LoadAlbum(String),
    LoadArtist(String),
    LoadQueue,
    LoadHistory,

    LoadPlaylistFolders,
    CreatePlaylistFolder(String),
    RenamePlaylistFolder { id: String, name: String },
    SetPlaylistFolderCollapsed { id: String, collapsed: bool },
    DeletePlaylistFolder(String),
    MovePlaylistToFolder { playlist_id: String, folder_id: Option<String> },
    ExportPlaylistFolders,
    ImportPlaylistFolders(String),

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
    ToggleFollowPlaylist(String),
    OpenExternalUrl(String),

    FetchLyrics(TrackQuery),
    SaveLyricsOffset {
        track_key: String,
        offset_ms: i32,
    },

    // Phase 6: Local Files, Tray/SMTC, Discord RPC & Scrobbling
    ScanLocalFiles,
    AddLocalMusicDir(String),
    RemoveLocalMusicDir(String),
    PlayLocalTracks {
        tracks: Vec<TrackRef>,
        start_index: usize,
    },
    SetCloseToTray(bool),
    SetSmtcEnabled(bool),
    SetDiscordRpc {
        enabled: bool,
        client_id: String,
    },
    SetListenBrainzScrobble(bool),
    SaveListenBrainzToken(String),
    ClearListenBrainzToken,
    SetLastFmScrobble(bool),
    SaveLastFmCredentials {
        api_key: String,
        api_secret: String,
    },
    StartLastFmAuth,
    CompleteLastFmAuth,
    DisconnectLastFm,
}

pub enum UiResponse {
    StateChanged(Box<AppState>),
    Event(Box<AppEvent>),
    AuthUrlOpened,
    HomeLoaded {
        top_range: TimeRange,
        dash: HomeDashboard,
    },
    TopTracksLoaded {
        range: TimeRange,
        tracks: Vec<TrackRef>,
    },
    HomeMixLoaded(Option<HomeDiscoveryMix>),
    MadeForYouLoaded(Vec<PersonalMix>),
    PlaylistFoldersLoaded(Vec<PlaylistFolder>),
    PlaylistFoldersExported(String),
    DiscoverLoaded(DiscoverFeed),
    RadioMixLoaded {
        generation: u64,
        mix: RadioMixResult,
    },
    ListenBrainzPlaylistLoaded(ResolvedLbPlaylist),
    BlocklistLoaded(Vec<BlocklistEntry>),
    SearchLoaded {
        query: String,
        bundle: SearchBundle,
    },
    SearchMoreLoaded {
        query: String,
        kind: SearchType,
        bundle: SearchBundle,
    },
    LibraryLoaded(LibraryOverview),
    PlaylistLoaded {
        playlist: Box<Playlist>,
        following: bool,
    },
    PlaylistMoreLoaded {
        id: String,
        page: Paging<PlaylistTrackItem>,
    },
    SavedTracksMoreLoaded(PagedList<TrackRef>),
    SavedAlbumsMoreLoaded(PagedList<AlbumSummary>),
    PlaylistsMoreLoaded(PagedList<PlaylistSummary>),
    FollowedArtistsMoreLoaded {
        items: Vec<ArtistSummary>,
        next_after: Option<String>,
    },
    AlbumLoaded { album: Box<Album>, saved: bool },
    ArtistLoaded(Box<ArtistDetail>),
    QueueLoaded(Box<ConnectQueue>),
    HistoryLoaded(Vec<HistoryEntry>),
    DevicesLoaded(Vec<ConnectDevice>),
    SavedTrackIdsChecked { ids: Vec<String>, saved: Vec<bool> },
    PlaylistMutated { playlist_id: String, msg: String },
    PlaylistFollowToggled { id: String, following: bool },
    TrackSaveToggled { id: String, saved: bool },
    AlbumSaveToggled { id: String, saved: bool },
    ArtistFollowToggled { id: String, following: bool },
    LyricsLoaded {
        track_key: String,
        result: Result<Option<Lyrics>, String>,
    },
    LocalFilesLoaded(Vec<TrackRef>),
    LastFmAuthStarted,
    LastFmAuthCompleted,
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
            .user_agent("spitefy/0.2.0")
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

        // Dispatch UI requests asynchronously (with strict FIFO serialization for playlist mutations)
        {
            let engine = Arc::clone(&engine);
            let handle = rt.handle().clone();
            let res_tx = res_tx.clone();
            let ctx = ctx.clone();
            let cache_dir = cache_dir.clone();
            let lyrics_http = lyrics_http.clone();
            let mutation_lock = Arc::new(TokioMutex::new(()));
            let playlist_mut_lock = Arc::new(TokioMutex::new(()));
            let (pl_tx, mut pl_rx) = tokio_mpsc::unbounded_channel::<UiRequest>();
            {
                let eng = Arc::clone(&engine);
                let tx = res_tx.clone();
                let ui_ctx = ctx.clone();
                let cd = cache_dir.clone();
                let lhttp = lyrics_http.clone();
                let pmlock = Arc::clone(&playlist_mut_lock);
                rt.spawn(async move {
                    while let Some(req) = pl_rx.recv().await {
                        handle_request(&eng, &lhttp, &cd, &pmlock, req, &tx).await;
                        ui_ctx.request_repaint();
                    }
                });
            }
            rt.spawn(async move {
                while let Some(req) = req_rx.recv().await {
                    if matches!(
                        req,
                        UiRequest::CreatePlaylist { .. }
                            | UiRequest::UpdatePlaylistDetails { .. }
                            | UiRequest::AddToPlaylist { .. }
                            | UiRequest::RemoveFromPlaylist { .. }
                            | UiRequest::ReorderPlaylistItems { .. }
                    ) {
                        let _ = pl_tx.send(req);
                        continue;
                    }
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
        UiRequest::SaveLastFmApiKey(key) => {
            let _guard = mutation_lock.lock().await;
            let cleared = key.trim().is_empty();
            match engine.save_lastfm_api_key(&key).await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast(if cleared {
                        "Last.fm API key cleared.".to_owned()
                    } else {
                        "Last.fm API key saved.".to_owned()
                    }));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetAutoplayEnabled(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_autoplay_enabled(enabled).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetAutoplaySuppressed(suppressed) => {
            engine.set_autoplay_suppressed(suppressed);
        }
        UiRequest::SetDiscoveryPopularity(popularity) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_discovery_popularity(popularity).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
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
        UiRequest::PlayUriForce(uri) => engine.dispatch(AppCommand::PlayUri(uri)).await,
        UiRequest::PlayContext {
            context_uri,
            offset,
            fallback_track_uri,
        } => {
            engine
                .dispatch(AppCommand::PlayContext {
                    context_uri,
                    offset,
                    fallback_track_uri,
                })
                .await;
        }
        UiRequest::PlayContextWithFallback {
            context_uri,
            offset,
            fallback_uris,
            start_index,
        } => {
            if let Err(err) = engine
                .play_context_with_fallback_uris(&context_uri, offset, &fallback_uris, start_index)
                .await
            {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::PlayTrackList { uris, start_index } => {
            engine
                .dispatch(AppCommand::PlayTrackList { uris, start_index })
                .await;
        }
        UiRequest::Pause => engine.dispatch(AppCommand::Pause).await,
        UiRequest::Next => engine.dispatch(AppCommand::Next).await,
        UiRequest::Prev => engine.dispatch(AppCommand::Prev).await,
        UiRequest::Seek(ms) => engine.dispatch(AppCommand::Seek(ms)).await,
        UiRequest::SetVolume(vol) => engine.dispatch(AppCommand::SetVolume(vol)).await,
        UiRequest::SetShuffle(s) => engine.dispatch(AppCommand::SetShuffle(s)).await,
        UiRequest::SetRepeat(r) => engine.dispatch(AppCommand::SetRepeat(r)).await,
        UiRequest::AddToQueue(uri) => match engine.add_to_queue(&uri).await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast("Added to queue.".to_owned()));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SetJamCompanion(on) => {
            engine.set_jam_companion(on);
            let _ = tx.send(UiResponse::Toast(if on {
                "Jam Companion enabled — Autoplay paused.".to_owned()
            } else {
                "Jam Companion ended.".to_owned()
            }));
            if on && engine.auth().status().connected {
                let _ = engine.playback().refresh_connect_state().await;
                let _ = engine.devices().await;
            }
        }
        UiRequest::SetJamSafeQueue(on) => {
            engine.set_jam_safe_queue(on);
        }
        UiRequest::DeactivateSoloist => match engine.deactivate_soloist().await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast(
                    "Released local spitefy speaker.".to_owned(),
                ));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::OpenJamInviteUrl(raw) => match spite_core::validate_jam_invite_url(&raw) {
            Ok(url) => {
                open_browser(&url);
                if !engine.state().jam.companion_enabled {
                    engine.set_jam_companion(true);
                }
                let _ = tx.send(UiResponse::Toast(
                    "Opened Spotify Jam link — pick 'spitefy' in Spotify Connect to play audio here."
                        .to_owned(),
                ));
            }
            Err(msg) => {
                let _ = tx.send(UiResponse::Error(msg));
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
        UiRequest::LoadHome(top_range) => match engine.load_home(top_range).await {
            Ok(dash) => {
                let combined: Vec<TrackRef> = dash
                    .recently_played
                    .iter()
                    .chain(dash.top_tracks.iter())
                    .chain(dash.home_mix.iter().flat_map(|m| m.tracks.iter()))
                    .cloned()
                    .collect();
                check_saved_batch(engine, &combined, tx).await;
                let _ = tx.send(UiResponse::HomeLoaded { top_range, dash });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadTopTracks(range) => match engine.load_top_tracks(range, 24).await {
            Ok(tracks) => {
                check_saved_batch(engine, &tracks, tx).await;
                let _ = tx.send(UiResponse::TopTracksLoaded { range, tracks });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RefreshHomeMix => match engine.load_home_discovery_mix(true).await {
            Ok(mix) => {
                if let Some(ref m) = mix {
                    check_saved_batch(engine, &m.tracks, tx).await;
                }
                let _ = tx.send(UiResponse::HomeMixLoaded(mix));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadMadeForYou { force_refresh } => {
            match engine.load_made_for_you_mixes(force_refresh).await {
                Ok(mixes) => {
                    let combined: Vec<TrackRef> =
                        mixes.iter().flat_map(|m| m.tracks.iter().cloned()).collect();
                    check_saved_batch(engine, &combined, tx).await;
                    let _ = tx.send(UiResponse::MadeForYouLoaded(mixes));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadDiscover { fresh_days } => match engine.load_discover(fresh_days).await {
            Ok(feed) => {
                let _ = tx.send(UiResponse::DiscoverLoaded(feed));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::BuildRadio {
            generation,
            seed,
            popularity,
            limit,
        } => match engine.build_radio(seed, popularity, limit).await {
            Ok(mix) => {
                let refs: Vec<TrackRef> = mix.tracks.iter().map(TrackRef::from_api_track).collect();
                check_saved_batch(engine, &refs, tx).await;
                let _ = tx.send(UiResponse::RadioMixLoaded { generation, mix });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SaveRadioAsPlaylist {
            name,
            description,
            uris,
        } => match engine
            .save_radio_as_playlist(&name, description.as_deref(), &uris)
            .await
        {
            Ok(pl) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id: pl.id,
                    msg: format!("Saved radio mix as \"{}\".", pl.name),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadListenBrainzPlaylist(pl) => {
            match engine.load_listenbrainz_playlist_tracks(&pl.identifier, 20).await {
                Ok(resolved) => {
                    let refs: Vec<TrackRef> = resolved
                        .tracks
                        .iter()
                        .map(TrackRef::from_api_track)
                        .collect();
                    check_saved_batch(engine, &refs, tx).await;
                    let _ = tx.send(UiResponse::ListenBrainzPlaylistLoaded(resolved));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadBlocklist => match engine.list_blocklist() {
            Ok(entries) => {
                let _ = tx.send(UiResponse::BlocklistLoaded(entries));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::BlockTrack { uri_or_id, name } => {
            match engine.block_track(&uri_or_id, &name).and_then(|()| engine.list_blocklist()) {
                Ok(entries) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                    let _ = tx.send(UiResponse::Toast(format!("Won't recommend \"{name}\".")));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::BlockArtist(name) => {
            match engine.block_artist(&name).and_then(|()| engine.list_blocklist()) {
                Ok(entries) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                    let _ = tx.send(UiResponse::Toast(format!("Won't recommend {name}.")));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::UnblockEntry { kind, target_key } => {
            match engine
                .unblock_entry(&kind, &target_key)
                .and_then(|()| engine.list_blocklist())
            {
                Ok(entries) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ClearBlocklist => match engine.clear_blocklist() {
            Ok(()) => {
                let _ = tx.send(UiResponse::BlocklistLoaded(Vec::new()));
                let _ = tx.send(UiResponse::Toast("Cleared discovery blocklist.".to_owned()));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::Search(query) => match engine.search(&query, 10).await {
            Ok(bundle) => {
                check_saved_batch(engine, &bundle.tracks, tx).await;
                let _ = tx.send(UiResponse::SearchLoaded { query, bundle });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SearchMore {
            query,
            kind,
            offset,
        } => match engine.search_page(&query, kind, 10, offset).await {
            Ok(bundle) => {
                if !bundle.tracks.is_empty() {
                    check_saved_batch(engine, &bundle.tracks, tx).await;
                }
                let _ = tx.send(UiResponse::SearchMoreLoaded {
                    query,
                    kind,
                    bundle,
                });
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
                let following = engine.check_following_playlist(&id).await.unwrap_or(false);
                let _ = tx.send(UiResponse::PlaylistLoaded {
                    playlist: Box::new(pl),
                    following,
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadPlaylistMore { id, offset } => {
            match engine.load_playlist_page(&id, 50, offset).await {
                Ok(page) => {
                    let refs: Vec<TrackRef> = page
                        .items
                        .iter()
                        .filter_map(|i| i.track())
                        .map(TrackRef::from_api_track)
                        .collect();
                    check_saved_batch(engine, &refs, tx).await;
                    let _ = tx.send(UiResponse::PlaylistMoreLoaded { id, page });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadSavedTracksMore { offset } => {
            match engine.load_saved_tracks_page(30, offset).await {
                Ok(page) => {
                    check_saved_batch(engine, &page.items, tx).await;
                    let _ = tx.send(UiResponse::SavedTracksMoreLoaded(page));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadSavedAlbumsMore { offset } => {
            match engine.load_saved_albums_page(30, offset).await {
                Ok(page) => {
                    let _ = tx.send(UiResponse::SavedAlbumsMoreLoaded(page));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadPlaylistsMore { offset } => {
            match engine.load_playlists_page(30, offset).await {
                Ok(page) => {
                    let _ = tx.send(UiResponse::PlaylistsMoreLoaded(page));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadFollowedArtistsMore { after } => {
            match engine.load_followed_artists_page(Some(&after), 30).await {
                Ok((items, next_after)) => {
                    let _ = tx.send(UiResponse::FollowedArtistsMoreLoaded { items, next_after });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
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
        UiRequest::LoadHistory => match engine.load_listening_history(50).await {
            Ok(entries) => {
                let refs: Vec<TrackRef> = entries.iter().map(|e| e.track.clone()).collect();
                check_saved_batch(engine, &refs, tx).await;
                let _ = tx.send(UiResponse::HistoryLoaded(entries));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadPlaylistFolders => match engine.list_playlist_folders() {
            Ok(folders) => {
                let _ = tx.send(UiResponse::PlaylistFoldersLoaded(folders));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::CreatePlaylistFolder(name) => {
            match engine
                .create_playlist_folder(&name)
                .and_then(|created| engine.list_playlist_folders().map(|all| (created, all)))
            {
                Ok((created, all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Created folder \"{}\".",
                        created.name
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::RenamePlaylistFolder { id, name } => {
            match engine
                .rename_playlist_folder(&id, &name)
                .and_then(|_| engine.list_playlist_folders())
            {
                Ok(all) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast("Renamed playlist folder.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetPlaylistFolderCollapsed { id, collapsed } => {
            match engine
                .set_playlist_folder_collapsed(&id, collapsed)
                .and_then(|_| engine.list_playlist_folders())
            {
                Ok(all) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::DeletePlaylistFolder(id) => {
            match engine
                .delete_playlist_folder(&id)
                .and_then(|_| engine.list_playlist_folders())
            {
                Ok(all) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast("Deleted playlist folder.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::MovePlaylistToFolder {
            playlist_id,
            folder_id,
        } => {
            let unassign = folder_id.is_none();
            match engine
                .move_playlist_to_folder(&playlist_id, folder_id.as_deref())
                .and_then(|()| engine.list_playlist_folders())
            {
                Ok(all) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(if unassign {
                        "Removed playlist from folder.".to_owned()
                    } else {
                        "Moved playlist into folder.".to_owned()
                    }));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ExportPlaylistFolders => match engine.export_playlist_folders_json() {
            Ok(json) => {
                let _ = tx.send(UiResponse::PlaylistFoldersExported(json));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ImportPlaylistFolders(json) => {
            match engine
                .import_playlist_folders_json(&json)
                .and_then(|count| engine.list_playlist_folders().map(|all| (count, all)))
            {
                Ok((count, all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Imported {count} playlist folder(s)."
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::CreatePlaylist {
            name,
            description,
            public,
        } => {
            let _guard = mutation_lock.lock().await;
            match engine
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
            }
        }
        UiRequest::UpdatePlaylistDetails {
            id,
            name,
            description,
            public,
        } => {
            let _guard = mutation_lock.lock().await;
            match engine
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
            }
        }
        UiRequest::AddToPlaylist {
            playlist_id,
            track_uri,
        } => {
            let _guard = mutation_lock.lock().await;
            match engine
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
            }
        }
        UiRequest::RemoveFromPlaylist {
            playlist_id,
            track_uri,
            snapshot_id,
        } => {
            let _guard = mutation_lock.lock().await;
            match engine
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
            }
        }
        UiRequest::ReorderPlaylistItems {
            playlist_id,
            range_start,
            insert_before,
            range_length,
            snapshot_id,
        } => {
            let _guard = mutation_lock.lock().await;
            match engine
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
                        let following = engine
                            .check_following_playlist(&playlist_id)
                            .await
                            .unwrap_or(false);
                        let _ = tx.send(UiResponse::PlaylistLoaded {
                            playlist: Box::new(pl),
                            following,
                        });
                    }
                }
            }
        }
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
        UiRequest::ToggleFollowPlaylist(id) => match engine.toggle_follow_playlist(&id).await {
            Ok(following) => {
                let _ = tx.send(UiResponse::PlaylistFollowToggled { id, following });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::OpenExternalUrl(url) => {
            if url.starts_with("https://open.spotify.com/") {
                open_browser(&url);
            } else {
                let _ = tx.send(UiResponse::Error(
                    "Refused to open non-Spotify external URL.".to_owned(),
                ));
            }
        }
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
        UiRequest::ScanLocalFiles => match engine.scan_local_files(None).await {
            Ok(tracks) => {
                let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::AddLocalMusicDir(dir) => match engine.add_local_music_dir(&dir) {
            Ok(_) => match engine.scan_local_files(None).await {
                Ok(tracks) => {
                    let count = tracks.len();
                    let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Added folder and scanned {count} local track(s)."
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            },
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RemoveLocalMusicDir(dir) => match engine.remove_local_music_dir(&dir) {
            Ok(_) => match engine.scan_local_files(None).await {
                Ok(tracks) => {
                    let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            },
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::PlayLocalTracks { tracks, start_index } => {
            if let Err(err) = engine.play_local_tracks(tracks, start_index).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetCloseToTray(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_close_to_tray(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetSmtcEnabled(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_smtc_enabled(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetDiscordRpc { enabled, client_id } => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_discord_client_id(&client_id) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return;
            }
            if let Err(err) = engine.set_discord_rpc_enabled(enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            } else {
                let _ = tx.send(UiResponse::Toast(if enabled {
                    "Discord Rich Presence settings saved.".to_owned()
                } else {
                    "Discord Rich Presence disabled.".to_owned()
                }));
            }
        }
        UiRequest::SetListenBrainzScrobble(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_scrobble_listenbrainz(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SaveListenBrainzToken(token) => {
            let _guard = mutation_lock.lock().await;
            match engine.save_listenbrainz_token(&token).await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast(
                        "ListenBrainz user token stored in OS credential store.".to_owned(),
                    ));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ClearListenBrainzToken => {
            let _guard = mutation_lock.lock().await;
            match engine.clear_listenbrainz_token().await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast("ListenBrainz token cleared.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetLastFmScrobble(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_scrobble_lastfm(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SaveLastFmCredentials {
            api_key,
            api_secret,
        } => {
            let _guard = mutation_lock.lock().await;
            let trimmed_key = api_key.trim().to_owned();
            if let Err(err) = engine.save_lastfm_api_key(&trimmed_key).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return;
            }
            if !api_secret.trim().is_empty()
                && let Err(err) = engine.save_lastfm_api_secret(&api_secret).await
            {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return;
            }
            let _ = tx.send(UiResponse::Toast(
                "Saved Last.fm API credentials.".to_owned(),
            ));
        }
        UiRequest::StartLastFmAuth => match engine.start_lastfm_auth().await {
            Ok(url) => {
                if url.starts_with("https://www.last.fm/") {
                    open_browser(&url);
                    let _ = tx.send(UiResponse::LastFmAuthStarted);
                    let _ = tx.send(UiResponse::Toast(
                        "Opened Last.fm authorization page in your browser — click Complete Authorization after approving."
                            .to_owned(),
                    ));
                } else {
                    let _ = tx.send(UiResponse::Error(
                        "Unexpected Last.fm authorization URL scheme.".to_owned(),
                    ));
                }
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::CompleteLastFmAuth => match engine.complete_lastfm_auth().await {
            Ok(user) => {
                let _ = tx.send(UiResponse::LastFmAuthCompleted);
                let _ = tx.send(UiResponse::Toast(format!(
                    "Connected Last.fm scrobbling as {user}."
                )));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::DisconnectLastFm => match engine.disconnect_lastfm().await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast("Disconnected Last.fm session.".to_owned()));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
    }
}

async fn check_saved_batch(
    engine: &AppEngine,
    tracks: &[TrackRef],
    tx: &mpsc::Sender<UiResponse>,
) {
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<String> = tracks
        .iter()
        .map(|t| t.id.trim().to_owned())
        .filter(|id| !id.is_empty() && seen.insert(id.clone()))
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
