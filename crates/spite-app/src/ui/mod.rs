pub mod browse;
pub mod controls;
pub mod dsp;
pub mod fonts;
pub mod home;
pub mod icons;
pub mod karaoke;
pub mod library;
pub mod login;
pub mod mini_player;
pub mod now_playing;
pub mod player_bar;
pub mod queue;
pub mod settings;
pub mod sidebar;
pub mod state;
pub mod titlebar;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, unbounded};
use eframe::glow;
use egui::{
    Align, Align2, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel, Rect,
    Stroke, ViewportCommand, WindowLevel, pos2, vec2,
};
use spite_engine::spectrum;
use spite_engine::types::RepeatMode;
use spite_lyrics::providers::TrackQuery;
use spite_visuals::backdrop;
use spite_visuals::preset::{ThemePreset, find_preset, load_all_presets};
use spite_visuals::shader::{BackdropParams, BackdropRenderer};
use spite_visuals::theme::{ThemeTokens, apply_visuals};

use crate::bridge::{BridgeMsg, EngineBridge, collect_playlists_from_tree};
use crate::desktop::{DesktopCommand, DesktopController};
use crate::discord::DiscordController;
use crate::images::CoverCache;
use crate::media::{MediaCommand, MediaController};
use crate::scrobble::ScrobbleManager;
use crate::settings::{AppSettings, save as save_settings};

use icons::Icon;
use karaoke::KaraokeState;
use state::{AppData, LibraryTab, RightDrawerTab, Route, TrackSort, UiAction};

pub struct SpiteApp {
    data_dir: PathBuf,
    settings: AppSettings,
    bridge: EngineBridge,
    covers: CoverCache,
    media: MediaController,
    media_rx: Receiver<MediaCommand>,
    desktop: DesktopController,
    desktop_rx: Receiver<DesktopCommand>,
    allow_quit: Arc<AtomicBool>,
    discord: DiscordController,
    scrobble: ScrobbleManager,
    scrobble_toast_rx: Receiver<(String, bool)>,
    backdrop_renderer: BackdropRenderer,
    karaoke_state: KaraokeState,
    data: AppData,
    using_wgpu: bool,
    started_at: Instant,
    last_visuals_key: Option<(String, bool, Option<Color32>, bool)>,
    library_loaded_for_user: String,
    last_art_url: String,
    last_lyrics_uri: String,
    pre_mini_size: Option<egui::Vec2>,
    pre_mini_maximized: bool,
    last_saved_queue_key: (u64, Option<usize>, bool),
}

impl SpiteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        hwnd: Option<*mut std::ffi::c_void>,
        data_dir: PathBuf,
        settings: AppSettings,
    ) -> Result<Self, String> {
        fonts::install(&cc.egui_ctx);

        let bridge = EngineBridge::start(
            data_dir.clone(),
            settings.soloist_cache_mb,
            settings.local_folders.clone(),
            settings.volume,
            settings.dsp.clone(),
            (!settings.audio_device_id.is_empty()).then(|| settings.audio_device_id.clone()),
            (!settings.audio_device_name.is_empty()).then(|| settings.audio_device_name.clone()),
            cc.egui_ctx.clone(),
        )?;
        bridge.refresh_output_devices();
        let covers = CoverCache::new(bridge.runtime_handle(), cc.egui_ctx.clone());
        let (media_tx, media_rx) = unbounded();
        let media = MediaController::start(hwnd, media_tx, cc.egui_ctx.clone());
        let allow_quit = Arc::new(AtomicBool::new(false));
        let (desktop_tx, desktop_rx) = unbounded();
        let desktop = DesktopController::start(
            hwnd,
            desktop_tx,
            cc.egui_ctx.clone(),
            settings.minimize_to_tray,
            settings.global_hotkeys,
            Arc::clone(&allow_quit),
        );
        let discord = DiscordController::start(
            settings.discord_rpc_enabled,
            settings.discord_client_id.clone(),
        );
        let (scrobble_toast_tx, scrobble_toast_rx) = unbounded();
        let scrobble = ScrobbleManager::start(
            bridge.runtime_handle(),
            scrobble_toast_tx,
            cc.egui_ctx.clone(),
        );

        let mut data = AppData::default();
        data.volume = settings.volume;
        data.local_scanning = !settings.local_folders.is_empty();
        data.presets = load_all_presets(&data_dir.join("themes"));
        data.saved_queues = crate::persistence::load_resume_queues(&data_dir);
        data.skipped_tracks = crate::persistence::load_skipped_tracks(&data_dir);
        data.discord_client_id_draft = settings.discord_client_id.clone();
        data.discord_status = discord.status();
        data.scrobble_status = scrobble.status();
        let mut backdrop_renderer = BackdropRenderer::new();
        let using_wgpu = cc.wgpu_render_state.is_some();
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            backdrop_renderer.init_wgpu(rs);
        }

        Ok(Self {
            data_dir,
            settings,
            bridge,
            covers,
            media,
            media_rx,
            desktop,
            desktop_rx,
            allow_quit,
            discord,
            scrobble,
            scrobble_toast_rx,
            backdrop_renderer,
            karaoke_state: KaraokeState::default(),
            data,
            using_wgpu,
            started_at: Instant::now(),
            last_visuals_key: None,
            library_loaded_for_user: String::new(),
            last_art_url: String::new(),
            last_lyrics_uri: String::new(),
            pre_mini_size: None,
            pre_mini_maximized: false,
            last_saved_queue_key: (0, None, false),
        })
    }

    fn active_preset(&self) -> ThemePreset {
        find_preset(&self.data.presets, &self.settings.theme_id).clone()
    }

    fn dynamic_accent(&self) -> Option<Color32> {
        if self.settings.use_dynamic_accent {
            self.data.active_art.as_ref().map(|(_, art)| art.accent)
        } else {
            None
        }
    }

    fn sync_theme(&mut self, ctx: &egui::Context, preset: &ThemePreset) {
        let translucent = backdrop::is_translucent_active();
        let dyn_accent = self.dynamic_accent();
        let key = (
            preset.id.clone(),
            self.settings.dark_mode,
            dyn_accent,
            translucent,
        );
        if self.last_visuals_key.as_ref() != Some(&key) {
            let tokens =
                ThemeTokens::from_preset(preset, self.settings.dark_mode, dyn_accent, translucent);
            apply_visuals(ctx, &tokens);
            self.last_visuals_key = Some(key);
        }
        let show_backdrop = preset.supports_mica && self.data.now_playing_progress < 0.05;
        backdrop::sync(show_backdrop, !self.settings.dark_mode);
    }

    fn sync_active_track_assets(&mut self) {
        let Some(track) = self.data.current_track().cloned() else {
            if !self.last_art_url.is_empty() {
                self.last_art_url.clear();
                self.data.active_art = None;
                self.backdrop_renderer.clear_art();
            }
            self.last_lyrics_uri.clear();
            return;
        };

        if track.cover_url.is_empty() {
            if !self.last_art_url.is_empty() {
                self.last_art_url.clear();
                self.data.active_art = None;
                self.backdrop_renderer.clear_art();
            }
        } else {
            let already_set = self
                .data
                .active_art
                .as_ref()
                .is_some_and(|(u, _)| u == &track.cover_url);
            if !already_set
                && let Some(art) = self.covers.get_processed_art(&track.cover_url).cloned()
            {
                self.last_art_url = track.cover_url.clone();
                self.backdrop_renderer.set_art(&art);
                self.data.active_art = Some((track.cover_url.clone(), art));
            }
        }

        if self.last_lyrics_uri != track.uri {
            self.last_lyrics_uri = track.uri.clone();
            if !self.data.lyrics_cache.contains_key(&track.uri)
                && self.data.loading_lyrics.insert(track.uri.clone())
            {
                self.bridge.fetch_lyrics(
                    TrackQuery {
                        track_key: track.uri.clone(),
                        title: track.name.clone(),
                        artist: track.artist_names.first().cloned().unwrap_or_default(),
                        album: track.album_name.clone(),
                        duration_ms: track.duration_ms,
                        local_lyrics: None,
                    },
                    track.local_path.as_deref().map(PathBuf::from),
                );
            }
        }
    }

    fn pump_messages(&mut self, ctx: &egui::Context) {
        while let Some(msg) = self.bridge.try_recv() {
            match msg {
                BridgeMsg::SessionState(snap) => {
                    if snap.auth_state == "authenticating"
                        && !snap.auth_url.is_empty()
                        && self.data.opened_auth_url != snap.auth_url
                    {
                        self.data.opened_auth_url = snap.auth_url.clone();
                        if let Err(err) = open::that(&snap.auth_url) {
                            self.data
                                .push_toast(format!("Could not open browser: {err}"), true);
                        }
                    }
                    if snap.auth_state == "ready" && !snap.username.is_empty() {
                        let first_ready = !self.data.has_authenticated_once;
                        self.data.has_authenticated_once = true;
                        let user_changed = self.library_loaded_for_user != snap.username;

                        // Clear cached transient fetch errors once session is ready again.
                        let had_route_err = matches!(&self.data.route, Route::Playlist(id) if matches!(self.data.playlists.get(id), Some(Err(_))))
                            || matches!(&self.data.route, Route::Album(id) if matches!(self.data.albums.get(id), Some(Err(_))))
                            || matches!(&self.data.route, Route::Artist(id) if matches!(self.data.artists.get(id), Some(Err(_))))
                            || matches!(&self.data.route, Route::Search(q) if matches!(self.data.search_results.get(q), Some(Err(_))))
                            || (self.data.liked_error.is_some()
                                && matches!(
                                    self.data.route,
                                    Route::LikedSongs | Route::Library(LibraryTab::LikedSongs) | Route::Home
                                ));
                        self.data.playlists.retain(|_, v| v.is_ok());
                        self.data.albums.retain(|_, v| v.is_ok());
                        self.data.artists.retain(|_, v| v.is_ok());
                        self.data.search_results.retain(|_, v| v.is_ok());

                        if user_changed {
                            self.library_loaded_for_user = snap.username.clone();
                            self.data.playlist_tree_loading = true;
                            self.data.liked_loading = true;
                            self.data.followed_artists_loading = true;
                            self.data.recent_loading = true;
                            self.bridge.load_playlist_tree();
                            self.bridge.load_liked_songs(None, false);
                            self.bridge.load_followed_artists();
                            self.bridge.load_recent_history();
                        } else if first_ready || had_route_err {
                            let route = self.data.route.clone();
                            self.ensure_route_loaded(&route);
                        }
                    } else if snap.auth_state == "needs_login" {
                        self.data.has_authenticated_once = false;
                        self.library_loaded_for_user.clear();
                    }

                    if !snap.error.is_empty() && self.data.playback.error.is_empty() {
                        if self.data.dismissed_error.as_deref() != Some(snap.error.as_str()) {
                            self.data.dismissed_error = None;
                        }
                        self.data.playback.error = snap.error;
                    }

                    self.data.playback.ready = snap.ready;
                    self.data.playback.auth_state = snap.auth_state;
                    self.data.playback.auth_url = snap.auth_url;
                    self.data.playback.username = snap.username;
                }
                BridgeMsg::SoloistStatus(status) => {
                    self.data.soloist = status;
                }
                BridgeMsg::SoloistPlayback(snap) => {
                    self.data.playback.playing = snap.playing;
                    self.data.playback.buffering = snap.buffering;
                    self.data.playback.position_ms = snap.position_ms;
                    self.data.playback.duration_ms = snap.duration_ms;
                    self.data.playback.volume = snap.volume;
                    self.data.playback.shuffle = snap.shuffle;
                    self.data.playback.repeat = snap.repeat;
                    self.data.playback.audible_playback_speed = snap.audible_playback_speed;
                    self.data.playback.context = snap.context;
                    self.data.playback.queue = snap.queue;
                    self.data.playback.current_index = snap.current_index;
                    self.data.playback.upcoming = snap.upcoming;
                    self.data.playback.current_uri = snap.current_uri;
                    self.data.playback.queue_revision = snap.queue_revision;
                    self.data.playback.error = snap.error;
                    self.data.playback.output_device_name = if self.data.soloist.device_name.is_empty() {
                        "Spotify Soloist".to_owned()
                    } else {
                        self.data.soloist.device_name.clone()
                    };

                    if !self.data.playback.error.is_empty()
                        && self.data.dismissed_error.as_deref()
                            != Some(self.data.playback.error.as_str())
                    {
                        self.data.dismissed_error = None;
                    }

                    if self.data.personal_api.connected
                        && let Some(track) = self.data.current_track().cloned()
                        && !self.data.saved_uris.contains_key(&track.uri)
                        && !self.data.pending_save_checks.contains(&track.uri)
                    {
                        self.data.pending_save_checks.insert(track.uri.clone());
                        self.bridge.check_saved(vec![track.uri]);
                    }

                    self.data.position_ms = snap.position_ms;
                    self.data.position_updated_at = Some(Instant::now());
                    self.data.duration_ms = snap.duration_ms;
                    self.data.volume = snap.volume;
                    self.media.sync_state(&self.data.playback);

                    let save_key = (
                        self.data.playback.queue_revision,
                        self.data.playback.current_index,
                        self.data.playback.playing,
                    );
                    if save_key != self.last_saved_queue_key && self.data.playback.current_index.is_some()
                    {
                        self.last_saved_queue_key = save_key;
                        self.snapshot_resume_queue();
                    }
                }
                BridgeMsg::Position(hb) => {
                    self.data.position_ms = hb.position_ms;
                    self.data.duration_ms = hb.duration_ms;
                    self.data.position_updated_at = Some(Instant::now());
                }
                BridgeMsg::Volume(v) => {
                    self.data.volume = v;
                }
                BridgeMsg::PersonalApiStatus(status) => {
                    if self.data.client_id_draft.is_empty() && !status.client_id.is_empty() {
                        self.data.client_id_draft = status.client_id.clone();
                    }
                    self.data.personal_api = status;
                }
                BridgeMsg::PlaylistTree(res) => {
                    self.data.playlist_tree_loading = false;
                    match res {
                        Ok(nodes) => {
                            self.data.playlist_tree_error = None;
                            collect_playlists_from_tree(&nodes, &mut self.data.playlist_meta);
                            self.data.playlist_tree = nodes;

                            let playlists = self.data.flattened_playlists();
                            if self.data.home_recs_seed.is_empty()
                                && let Some(seed) = playlists.first()
                            {
                                self.data.home_recs_seed = seed.id.clone();
                                self.data.home_recs_loading = true;
                                self.bridge.load_home_recommendations(seed.id.clone());
                            }
                            self.bridge.load_playlist_covers(playlists);
                        }
                        Err(err) => {
                            self.data.playlist_tree_error = Some(err);
                        }
                    }
                }
                BridgeMsg::PlaylistCoversLoaded(updated) => {
                    self.data.update_playlist_covers(updated);
                }
                BridgeMsg::PlaylistLoaded { id, result } => {
                    self.data.loading_playlists.remove(&id);
                    if self
                        .data
                        .pending_play_playlist
                        .as_ref()
                        .is_some_and(|(pid, _)| pid == &id)
                        && let Some((pid, shuffle)) = self.data.pending_play_playlist.take()
                        && let Ok(detail) = &result
                        && !detail.tracks.is_empty()
                    {
                        self.play_playlist_filtered(
                            detail.tracks.to_vec(),
                            0,
                            format!("playlist:{pid}"),
                            shuffle,
                        );
                    }
                    self.data.playlists.insert(id, result);
                }
                BridgeMsg::LikedSongsLoaded { append, result } => {
                    self.data.liked_loading = false;
                    match result {
                        Ok(page) => {
                            self.data.liked_error = None;
                            self.data.liked_next_cursor = page.next_cursor;
                            if append {
                                self.data.liked_tracks.extend(page.tracks);
                            } else {
                                self.data.liked_tracks = page.tracks;
                            }
                        }
                        Err(err) => {
                            self.data.liked_error = Some(err);
                        }
                    }
                }
                BridgeMsg::FollowedArtistsLoaded(res) => {
                    self.data.followed_artists_loading = false;
                    match res {
                        Ok(artists) => {
                            self.data.followed_artists_error = None;
                            self.data.followed_artists = artists;
                        }
                        Err(err) => {
                            self.data.followed_artists_error = Some(err);
                        }
                    }
                }
                BridgeMsg::HomeRecommendationsLoaded(res) => {
                    self.data.home_recs_loading = false;
                    if let Ok(tracks) = res {
                        self.data.home_recommendations = tracks;
                    }
                }
                BridgeMsg::HistoryLoaded(res) => {
                    self.data.recent_loading = false;
                    if let Ok(tracks) = res {
                        self.data.recent_tracks = tracks;
                    }
                }
                BridgeMsg::AlbumLoaded { id, result } => {
                    self.data.loading_albums.remove(&id);
                    self.data.albums.insert(id, result);
                }
                BridgeMsg::ArtistLoaded { id, result } => {
                    self.data.loading_artists.remove(&id);
                    self.data.artists.insert(id, result);
                }
                BridgeMsg::SearchLoaded { query, result } => {
                    self.data.loading_searches.remove(&query);
                    self.data.search_results.insert(query, result);
                }
                BridgeMsg::LyricsLoaded { track_key, result } => {
                    self.data.loading_lyrics.remove(&track_key);
                    self.data.lyrics_cache.insert(track_key, result);
                }
                BridgeMsg::SavedStatus { uris, saved } => {
                    for (uri, is_saved) in uris.into_iter().zip(saved) {
                        self.data.pending_save_checks.remove(&uri);
                        self.data.saved_uris.insert(uri, is_saved);
                    }
                }
                BridgeMsg::SavedChanged { uri, saved, result } => match result {
                    Ok(()) => {
                        self.data.saved_uris.insert(uri, saved);
                    }
                    Err(err) => {
                        self.data.push_toast(err, true);
                    }
                },
                BridgeMsg::Toast { message, is_error } => {
                    self.data.push_toast(message, is_error);
                }
                BridgeMsg::DevicesLoaded(res) => {
                    self.data.connect_devices_loading = false;
                    match res {
                        Ok(devices) => {
                            self.data.connect_devices_error = None;
                            self.data.connect_devices = devices;
                        }
                        Err(err) => {
                            self.data.connect_devices_error = Some(err);
                        }
                    }
                }
                BridgeMsg::OutputDevicesLoaded(devices) => {
                    self.data.output_devices = devices;
                }
                BridgeMsg::LocalLibraryUpdated(tracks) => {
                    self.data.local_scanning = false;
                    self.data.local_tracks = tracks;
                    for res in self.data.playlists.values_mut() {
                        if let Ok(detail) = res {
                            self.bridge.resolve_arc_tracks_now(&mut detail.tracks);
                        }
                    }
                }
                BridgeMsg::FolderPicked(path) => {
                    if !self.settings.local_folders.contains(&path) {
                        self.settings.local_folders.push(path);
                        save_settings(&self.data_dir, &self.settings);
                        self.data.local_scanning = true;
                        self.bridge.set_local_folders(self.settings.local_folders.clone());
                    }
                }
                BridgeMsg::RelinkFilePicked { uri, path } => {
                    self.bridge.relink_local_track(uri, path);
                    self.data.push_toast("Relinked local track".to_owned(), false);
                }
            }
        }

        while let Ok(cmd) = self.media_rx.try_recv() {
            match cmd {
                MediaCommand::Play => self.bridge.play(),
                MediaCommand::Pause => self.bridge.pause(),
                MediaCommand::Toggle => {
                    if self.data.playback.playing {
                        self.bridge.pause();
                    } else {
                        self.bridge.play();
                    }
                }
                MediaCommand::Next => self.bridge.next(),
                MediaCommand::Previous => self.bridge.previous(),
                MediaCommand::SeekMs(ms) => self.bridge.seek(ms),
                MediaCommand::SeekRelativeMs { forward, amount_ms } => {
                    let cur = self.data.display_position_ms();
                    let dur = self.data.display_duration_ms();
                    let next = if forward {
                        cur.saturating_add(amount_ms)
                    } else {
                        cur.saturating_sub(amount_ms)
                    };
                    self.bridge.seek(if dur > 0 { next.min(dur) } else { next });
                }
            }
        }

        while let Ok((message, is_error)) = self.scrobble_toast_rx.try_recv() {
            self.data.push_toast(message, is_error);
        }

        while let Ok(cmd) = self.desktop_rx.try_recv() {
            match cmd {
                DesktopCommand::ShowWindow => self.desktop.show_window(),
                DesktopCommand::TogglePlayPause => {
                    if self.data.playback.playing {
                        self.bridge.pause();
                    } else {
                        self.bridge.play();
                    }
                }
                DesktopCommand::Next => self.bridge.next(),
                DesktopCommand::Previous => self.bridge.previous(),
                DesktopCommand::ToggleMiniPlayer => {
                    self.desktop.show_window();
                    self.set_mini_player(ctx, !self.data.mini_player_mode);
                }
                DesktopCommand::Quit => {
                    self.allow_quit.store(true, Ordering::Release);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        self.covers.poll();
        let now = Instant::now();
        self.data.toasts.retain(|t| t.until > now);
    }

    fn navigate_to(&mut self, route: Route, record_history: bool) {
        if self.data.route == route {
            return;
        }
        self.data.list_filter.clear();
        self.data.list_sort = TrackSort::Default;
        if record_history {
            let prev = std::mem::replace(&mut self.data.route, route.clone());
            self.data.history_back.push(prev);
            self.data.history_forward.clear();
        } else {
            self.data.route = route.clone();
        }
        self.ensure_route_loaded(&route);
    }

    fn ensure_route_loaded(&mut self, route: &Route) {
        match route {
            Route::Home => {
                if self.data.liked_tracks.is_empty() && !self.data.liked_loading {
                    self.data.liked_loading = true;
                    self.bridge.load_liked_songs(None, false);
                }
                if self.data.followed_artists.is_empty() && !self.data.followed_artists_loading {
                    self.data.followed_artists_loading = true;
                    self.bridge.load_followed_artists();
                }
                if self.data.recent_tracks.is_empty() && !self.data.recent_loading {
                    self.data.recent_loading = true;
                    self.bridge.load_recent_history();
                }
            }
            Route::Library(tab) => match tab {
                LibraryTab::Playlists => {
                    if self.data.playlist_tree.is_empty() && !self.data.playlist_tree_loading {
                        self.data.playlist_tree_loading = true;
                        self.bridge.load_playlist_tree();
                    }
                }
                LibraryTab::LikedSongs => {
                    if self.data.liked_tracks.is_empty() && !self.data.liked_loading {
                        self.data.liked_loading = true;
                        self.bridge.load_liked_songs(None, false);
                    }
                }
                LibraryTab::Artists => {
                    if self.data.followed_artists.is_empty() && !self.data.followed_artists_loading
                    {
                        self.data.followed_artists_loading = true;
                        self.bridge.load_followed_artists();
                    }
                }
                LibraryTab::LocalFiles => {
                    if self.data.local_tracks.is_empty()
                        && !self.data.local_scanning
                        && !self.settings.local_folders.is_empty()
                    {
                        self.data.local_scanning = true;
                        self.bridge.rescan_local_files();
                    }
                }
            },
            Route::LikedSongs => {
                if self.data.liked_tracks.is_empty() && !self.data.liked_loading {
                    self.data.liked_loading = true;
                    self.bridge.load_liked_songs(None, false);
                }
            }
            Route::LocalFiles => {
                if self.data.local_tracks.is_empty()
                    && !self.data.local_scanning
                    && !self.settings.local_folders.is_empty()
                {
                    self.data.local_scanning = true;
                    self.bridge.rescan_local_files();
                }
            }
            Route::Playlist(id) => {
                if !matches!(self.data.playlists.get(id), Some(Ok(_)))
                    && self.data.loading_playlists.insert(id.clone())
                {
                    self.bridge.load_playlist(id.clone());
                }
            }
            Route::Album(id) => {
                if !matches!(self.data.albums.get(id), Some(Ok(_)))
                    && self.data.loading_albums.insert(id.clone())
                {
                    self.bridge.load_album(id.clone());
                }
            }
            Route::Artist(id) => {
                if !matches!(self.data.artists.get(id), Some(Ok(_)))
                    && self.data.loading_artists.insert(id.clone())
                {
                    self.bridge.load_artist(id.clone());
                }
            }
            Route::Search(q) => {
                if !q.trim().is_empty()
                    && !matches!(self.data.search_results.get(q), Some(Ok(_)))
                    && self.data.loading_searches.insert(q.clone())
                {
                    self.bridge.search(q.clone());
                }
            }
            Route::Settings => {}
        }
    }

    fn snapshot_resume_queue(&mut self) {
        if self.data.playback.queue.is_empty() {
            return;
        }
        let Some(current_idx) = self.data.playback.current_index else {
            return;
        };
        let (title, cover_url) = self.data.context_display_title(&self.data.playback.context);
        let fallback_cover = self
            .data
            .current_track()
            .map(|t| t.cover_url.clone())
            .unwrap_or_default();
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = crate::persistence::SavedQueueEntry {
            context: self.data.playback.context.clone(),
            title,
            cover_url: if cover_url.is_empty() {
                fallback_cover
            } else {
                cover_url
            },
            tracks: self.data.playback.queue.to_vec(),
            current_index: current_idx,
            position_ms: self.data.display_position_ms(),
            shuffle: self.data.playback.shuffle,
            updated_at,
        };
        crate::persistence::upsert_resume_queue(&mut self.data.saved_queues, entry);
        crate::persistence::save_resume_queues(&self.data_dir, &self.data.saved_queues);
    }

    fn play_playlist_filtered(
        &mut self,
        tracks: Vec<spite_engine::types::Track>,
        index: usize,
        context: String,
        shuffle: bool,
    ) {
        let (filtered, mapped_idx) = if let Some(pid) = context.strip_prefix("playlist:")
            && let Some(skipped) = self.data.skipped_tracks.get(pid)
            && !skipped.is_empty()
        {
            crate::persistence::filter_skipped_playlist_tracks(&tracks, index, skipped)
        } else {
            (tracks, index)
        };
        self.bridge
            .play_playlist_queue(filtered, mapped_idx, context, shuffle);
    }

    fn set_mini_player(&mut self, ctx: &egui::Context, enter: bool) {
        if enter == self.data.mini_player_mode {
            return;
        }
        if enter {
            self.data.devices_popover_open = false;
            self.data.dsp_popover_open = false;
            self.data.now_playing_open = false;
            self.data.theme_picker_open = false;
            let (cur_size, is_max) = ctx.input(|i| {
                (
                    i.viewport().inner_rect.map(|r| r.size()),
                    i.viewport().maximized.unwrap_or(false),
                )
            });
            self.pre_mini_maximized = is_max;
            if !is_max {
                self.pre_mini_size = cur_size;
            }
            if is_max {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(mini_player::MINI_MIN_SIZE));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(mini_player::MINI_SIZE));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            self.data.mini_player_mode = true;
        } else {
            let restore_size = self.pre_mini_size.unwrap_or(vec2(1240.0, 820.0));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(restore_size));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(860.0, 560.0)));
            if self.pre_mini_maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
            self.data.mini_player_mode = false;
        }
    }

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::Navigate(r) => self.navigate_to(r, true),
                UiAction::Back => {
                    if let Some(prev) = self.data.history_back.pop() {
                        let curr = self.data.route.clone();
                        self.data.history_forward.push(curr);
                        self.navigate_to(prev, false);
                    }
                }
                UiAction::Forward => {
                    if let Some(next) = self.data.history_forward.pop() {
                        let curr = self.data.route.clone();
                        self.data.history_back.push(curr);
                        self.navigate_to(next, false);
                    }
                }
                UiAction::Search(q) => {
                    let route = Route::Search(q.clone());
                    self.data.search_results.remove(&q);
                    self.navigate_to(route.clone(), true);
                    self.ensure_route_loaded(&route);
                }
                UiAction::FocusSearch => {
                    self.set_mini_player(ctx, false);
                    self.data.now_playing_open = false;
                    self.data.focus_search = true;
                }
                UiAction::Login => {
                    self.data.opened_auth_url.clear();
                    self.bridge.login();
                }
                UiAction::CancelLogin => {
                    self.data.opened_auth_url.clear();
                    self.bridge.cancel_login();
                }
                UiAction::Logout => {
                    self.data.now_playing_open = false;
                    self.data.has_authenticated_once = false;
                    self.library_loaded_for_user.clear();
                    self.bridge.logout();
                }
                UiAction::TogglePlayPause => {
                    if self.data.playback.playing {
                        self.bridge.pause();
                    } else {
                        self.bridge.play();
                    }
                }
                UiAction::Next => self.bridge.next(),
                UiAction::Previous => self.bridge.previous(),
                UiAction::Seek(ms) => {
                    self.data.position_ms = ms;
                    self.data.position_updated_at = Some(Instant::now());
                    self.bridge.seek(ms);
                }
                UiAction::SetVolume(v) => {
                    self.data.volume = v;
                    self.settings.volume = v;
                    save_settings(&self.data_dir, &self.settings);
                    if v > 0 {
                        self.data.muted_restore_volume = None;
                    }
                    self.bridge.set_volume(v);
                }
                UiAction::ToggleMute => {
                    if self.data.volume > 0 {
                        self.data.muted_restore_volume = Some(self.data.volume);
                        self.data.volume = 0;
                        self.bridge.set_volume(0);
                    } else {
                        let restore = self.data.muted_restore_volume.take().unwrap_or(50).max(5);
                        self.data.volume = restore;
                        self.bridge.set_volume(restore);
                    }
                }
                UiAction::SetShuffle(on) => self.bridge.set_shuffle(on),
                UiAction::CycleRepeat => {
                    let next = match self.data.playback.repeat.as_str() {
                        "off" => RepeatMode::Context,
                        "context" => RepeatMode::Track,
                        _ => RepeatMode::Off,
                    };
                    self.bridge.set_repeat(next);
                }
                UiAction::PlayPlaylistQueue {
                    tracks,
                    index,
                    context,
                    shuffle,
                } => {
                    self.data.dismissed_error = None;
                    self.play_playlist_filtered(tracks, index, context, shuffle);
                }
                UiAction::PlayQueue {
                    tracks,
                    index,
                    context,
                } => {
                    self.data.dismissed_error = None;
                    self.bridge.play_queue(tracks, index, context);
                }
                UiAction::PlayPlaylistById { id, shuffle } => {
                    self.data.dismissed_error = None;
                    if let Some(Ok(detail)) = self.data.playlists.get(&id)
                        && !detail.tracks.is_empty()
                    {
                        self.play_playlist_filtered(
                            detail.tracks.to_vec(),
                            0,
                            format!("playlist:{id}"),
                            shuffle,
                        );
                    } else {
                        self.data.pending_play_playlist = Some((id.clone(), shuffle));
                        if self.data.loading_playlists.insert(id.clone()) {
                            self.bridge.load_playlist(id);
                        }
                    }
                }
                UiAction::PlayExistingQueueRow {
                    expected_revision,
                    index,
                } => {
                    self.data.dismissed_error = None;
                    self.bridge.play_existing_queue_row(expected_revision, index);
                }
                UiAction::PlayNext(track) => {
                    self.bridge.play_next(track);
                }
                UiAction::AddToQueue(track) => {
                    self.bridge.add_to_queue(track);
                }
                UiAction::RemoveQueueItem {
                    expected_revision,
                    index,
                } => {
                    self.bridge.remove_queue_item(expected_revision, index);
                }
                UiAction::ClearUpcoming => {
                    self.bridge.clear_upcoming();
                }
                UiAction::ToggleSkipInPlaylist {
                    playlist_id,
                    track_uri,
                } => {
                    let set = self
                        .data
                        .skipped_tracks
                        .entry(playlist_id.clone())
                        .or_default();
                    let skipped_now = if !set.remove(&track_uri) {
                        set.insert(track_uri);
                        true
                    } else {
                        false
                    };
                    if set.is_empty() {
                        self.data.skipped_tracks.remove(&playlist_id);
                    }
                    crate::persistence::save_skipped_tracks(
                        &self.data_dir,
                        &self.data.skipped_tracks,
                    );
                    self.data.push_toast(
                        if skipped_now {
                            "Track will be skipped in this playlist"
                        } else {
                            "Track restored in this playlist"
                        },
                        false,
                    );
                }
                UiAction::ResumeSavedQueue(idx) => {
                    if let Some(entry) = self.data.saved_queues.get(idx).cloned() {
                        self.data.dismissed_error = None;
                        self.bridge.resume_saved_queue(
                            entry.tracks,
                            entry.current_index,
                            entry.position_ms,
                            entry.context,
                            entry.shuffle,
                        );
                    }
                }
                UiAction::RemoveSavedQueue(idx) => {
                    if idx < self.data.saved_queues.len() {
                        self.data.saved_queues.remove(idx);
                        crate::persistence::save_resume_queues(
                            &self.data_dir,
                            &self.data.saved_queues,
                        );
                    }
                }
                UiAction::ToggleDevicesPopover => {
                    self.data.dsp_popover_open = false;
                    self.data.devices_popover_open = !self.data.devices_popover_open;
                    if self.data.devices_popover_open
                        && self.data.personal_api.connected
                        && self.data.personal_api.devices_authorized
                    {
                        self.data.connect_devices_loading = true;
                        self.data.connect_devices_error = None;
                        self.bridge.load_devices();
                    }
                }
                UiAction::ToggleDspPopover => {
                    self.data.devices_popover_open = false;
                    self.data.dsp_popover_open = !self.data.dsp_popover_open;
                    if self.data.dsp_popover_open {
                        self.bridge.refresh_output_devices();
                    }
                }
                UiAction::RefreshOutputDevices => {
                    self.bridge.refresh_output_devices();
                }
                UiAction::SetOutputDevice { id, name } => {
                    self.settings.audio_device_id = id.clone();
                    self.settings.audio_device_name = name.clone();
                    save_settings(&self.data_dir, &self.settings);
                    self.bridge.set_output_device(
                        (!id.is_empty()).then_some(id),
                        (!name.is_empty()).then_some(name),
                    );
                }
                UiAction::UpdateDsp(dsp) => {
                    let clamped = dsp.clamped();
                    self.settings.dsp = clamped.clone();
                    save_settings(&self.data_dir, &self.settings);
                    self.bridge.update_dsp(clamped);
                }
                UiAction::SelectEqPreset(name) => {
                    let found = spite_engine::dsp::builtin_eq_presets()
                        .into_iter()
                        .chain(self.settings.custom_eq_presets.iter().cloned())
                        .find(|p| p.name == name);
                    if let Some(preset) = found {
                        self.settings.dsp.eq_preset = preset.name;
                        self.settings.dsp.eq_gains_db = preset.gains_db;
                        self.settings.dsp.preamp_db = preset.preamp_db;
                        save_settings(&self.data_dir, &self.settings);
                        self.bridge.update_dsp(self.settings.dsp.clone());
                    }
                }
                UiAction::SaveCustomEqPreset(name) => {
                    let trimmed = name.trim().to_owned();
                    if !trimmed.is_empty() {
                        let preset = spite_engine::dsp::EqPreset {
                            name: trimmed.clone(),
                            gains_db: self.settings.dsp.eq_gains_db,
                            preamp_db: self.settings.dsp.preamp_db,
                        };
                        self.settings
                            .custom_eq_presets
                            .retain(|p| p.name != trimmed);
                        self.settings.custom_eq_presets.push(preset);
                        self.settings.dsp.eq_preset = trimmed.clone();
                        save_settings(&self.data_dir, &self.settings);
                        self.data
                            .push_toast(format!("Saved EQ preset: {trimmed}"), false);
                    }
                }
                UiAction::DeleteCustomEqPreset(name) => {
                    self.settings.custom_eq_presets.retain(|p| p.name != name);
                    if self.settings.dsp.eq_preset == name {
                        self.settings.dsp.eq_preset = "Custom".to_owned();
                    }
                    save_settings(&self.data_dir, &self.settings);
                    self.data
                        .push_toast(format!("Deleted EQ preset: {name}"), false);
                }
                UiAction::RefreshConnectDevices => {
                    self.data.connect_devices_loading = true;
                    self.data.connect_devices_error = None;
                    self.bridge.load_devices();
                }
                UiAction::TransferPlayback {
                    device_id,
                    device_name,
                } => {
                    self.data.devices_popover_open = false;
                    self.bridge.transfer_playback(device_id, device_name, true);
                }
                UiAction::ToggleMiniPlayer => {
                    self.set_mini_player(ctx, !self.data.mini_player_mode);
                }
                UiAction::LoadMoreLikedSongs => {
                    if !self.data.liked_loading
                        && let Some(cursor) = self.data.liked_next_cursor.clone()
                    {
                        self.data.liked_loading = true;
                        self.bridge.load_liked_songs(Some(cursor), true);
                    }
                }
                UiAction::RefreshLibrary => {
                    self.data.playlist_tree_loading = true;
                    self.data.followed_artists_loading = true;
                    self.data.playlists.clear();
                    self.bridge.load_playlist_tree();
                    self.bridge.load_followed_artists();
                }
                UiAction::RefreshHome => {
                    self.data.playlist_tree_loading = true;
                    self.data.liked_loading = true;
                    self.data.followed_artists_loading = true;
                    self.data.recent_loading = true;
                    self.data.home_recs_seed.clear();
                    self.bridge.load_playlist_tree();
                    self.bridge.load_liked_songs(None, false);
                    self.bridge.load_followed_artists();
                    self.bridge.load_recent_history();
                }
                UiAction::RetryCurrentRoute => {
                    match self.data.route.clone() {
                        Route::Playlist(id) => {
                            self.data.playlists.remove(&id);
                        }
                        Route::Album(id) => {
                            self.data.albums.remove(&id);
                        }
                        Route::Artist(id) => {
                            self.data.artists.remove(&id);
                        }
                        Route::Search(q) => {
                            self.data.search_results.remove(&q);
                        }
                        Route::LikedSongs | Route::Library(LibraryTab::LikedSongs) => {
                            self.data.liked_error = None;
                            if !self.data.liked_loading {
                                self.data.liked_loading = true;
                                self.bridge.load_liked_songs(None, false);
                            }
                            continue;
                        }
                        _ => {}
                    }
                    let route = self.data.route.clone();
                    self.ensure_route_loaded(&route);
                }
                UiAction::ToggleSaved { uri, saved } => {
                    self.bridge.set_saved(uri, saved);
                }
                UiAction::ConfigurePersonalApi(id) => {
                    self.bridge.configure_personal_api(id);
                }
                UiAction::AuthorizePersonalApi {
                    client_id_draft,
                    enable_devices,
                } => {
                    self.bridge
                        .authorize_personal_api(client_id_draft, enable_devices);
                }
                UiAction::CancelPersonalApiAuth => {
                    self.bridge.cancel_personal_api_auth();
                }
                UiAction::DisconnectPersonalApi => {
                    self.bridge.disconnect_personal_api();
                }
                UiAction::SaveSoloistApiKey(key) => {
                    self.bridge.set_soloist_api_key(key);
                }
                UiAction::ClearSoloistApiKey => {
                    self.data.soloist_key_draft.clear();
                    self.bridge.clear_soloist_api_key();
                }
                UiAction::InstallOrUpdateSoloist => {
                    self.bridge.install_or_update_soloist();
                }
                UiAction::RestartSoloist => {
                    self.bridge.restart_soloist();
                }
                UiAction::ResetSoloistSession => {
                    self.bridge.reset_soloist_session();
                }
                UiAction::DismissError => {
                    self.data.dismissed_error = Some(self.data.playback.error.clone());
                }
                UiAction::SetSoloistCacheMb(mb) => {
                    self.settings.soloist_cache_mb = mb;
                    save_settings(&self.data_dir, &self.settings);
                    self.bridge.set_soloist_cache_mb(mb);
                }
                UiAction::ClearAudioCache => {
                    self.bridge.clear_audio_cache();
                }
                UiAction::AddLocalFolder => {
                    self.bridge.pick_local_folder();
                }
                UiAction::AddDefaultMusicFolder => {
                    if let Some(music_dir) =
                        directories::UserDirs::new().and_then(|u| u.audio_dir().map(PathBuf::from))
                    {
                        if !self.settings.local_folders.contains(&music_dir) {
                            self.settings.local_folders.push(music_dir);
                            save_settings(&self.data_dir, &self.settings);
                            self.data.local_scanning = true;
                            self.bridge.set_local_folders(self.settings.local_folders.clone());
                        }
                    } else {
                        self.data
                            .push_toast("Could not locate your system Music folder".to_owned(), true);
                    }
                }
                UiAction::RemoveLocalFolder(path) => {
                    self.settings.local_folders.retain(|p| p != &path);
                    save_settings(&self.data_dir, &self.settings);
                    self.data.local_scanning = !self.settings.local_folders.is_empty();
                    self.bridge.set_local_folders(self.settings.local_folders.clone());
                }
                UiAction::RescanLocalFiles => {
                    self.data.local_scanning = true;
                    self.bridge.rescan_local_files();
                }
                UiAction::RelinkLocalTrack(uri) => {
                    self.bridge.pick_relink_file(uri);
                }
                UiAction::SetBackdrop(mode) => {
                    self.settings.backdrop = mode;
                    save_settings(&self.data_dir, &self.settings);
                    backdrop::set_live_mode(mode, self.settings.dark_mode);
                }
                UiAction::SetRenderer(renderer) => {
                    self.settings.renderer = renderer;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::SetDarkMode(dark) => {
                    self.settings.dark_mode = dark;
                    save_settings(&self.data_dir, &self.settings);
                    self.last_visuals_key = None;
                }
                UiAction::SetTheme(id) => {
                    self.settings.theme_id = id;
                    save_settings(&self.data_dir, &self.settings);
                    self.last_visuals_key = None;
                }
                UiAction::SetDynamicAccent(on) => {
                    self.settings.use_dynamic_accent = on;
                    save_settings(&self.data_dir, &self.settings);
                    self.last_visuals_key = None;
                }
                UiAction::SetShowVisualizer(on) => {
                    self.settings.show_visualizer = on;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::SetWasapiLoopback(on) => {
                    self.settings.wasapi_loopback_visualizer = on;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::MinimizeWindow => {
                    if self.settings.minimize_to_tray {
                        self.desktop.hide_to_tray();
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                }
                UiAction::SetCloseToTray(on) => {
                    self.settings.close_to_tray = on;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::SetMinimizeToTray(on) => {
                    self.settings.minimize_to_tray = on;
                    save_settings(&self.data_dir, &self.settings);
                    self.desktop.set_minimize_to_tray(on);
                }
                UiAction::SetGlobalHotkeys(on) => {
                    self.settings.global_hotkeys = on;
                    save_settings(&self.data_dir, &self.settings);
                    self.desktop.set_global_hotkeys(on);
                }
                UiAction::SetDiscordRpcEnabled(on) => {
                    self.settings.discord_rpc_enabled = on;
                    save_settings(&self.data_dir, &self.settings);
                    self.discord
                        .configure(on, self.settings.discord_client_id.clone());
                    self.data.discord_status = self.discord.status();
                }
                UiAction::SaveDiscordClientId(id) => {
                    let trimmed = id.trim().to_owned();
                    self.settings.discord_client_id = trimmed.clone();
                    self.data.discord_client_id_draft = trimmed.clone();
                    save_settings(&self.data_dir, &self.settings);
                    self.discord
                        .configure(self.settings.discord_rpc_enabled, trimmed);
                    self.data.discord_status = self.discord.status();
                    self.data
                        .push_toast("Saved Discord Application ID".to_owned(), false);
                }
                UiAction::SetListenBrainzEnabled(on) => {
                    self.settings.listenbrainz_enabled = on;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::SaveListenBrainzToken(tok) => {
                    self.data.lb_token_draft.clear();
                    self.scrobble.save_listenbrainz_token(tok);
                }
                UiAction::ClearListenBrainzToken => {
                    self.scrobble.clear_listenbrainz_token();
                }
                UiAction::SetLastFmEnabled(on) => {
                    self.settings.lastfm_enabled = on;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::StartLastFmAuth {
                    api_key,
                    api_secret,
                } => {
                    self.scrobble.start_lastfm_auth(api_key, api_secret);
                }
                UiAction::CompleteLastFmAuth => {
                    self.scrobble.complete_lastfm_auth();
                }
                UiAction::DisconnectLastFm => {
                    self.scrobble.disconnect_lastfm();
                }
                UiAction::ToggleSidebar => {
                    self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::ToggleQueueDrawer => {
                    self.settings.right_drawer_open = !self.settings.right_drawer_open;
                    save_settings(&self.data_dir, &self.settings);
                }
                UiAction::SetRightDrawerTab(tab) => {
                    self.data.right_drawer_tab = tab;
                }
                UiAction::OpenNowPlaying => {
                    self.data.now_playing_open = true;
                }
                UiAction::CloseNowPlaying => {
                    self.data.theme_picker_open = false;
                    self.data.now_playing_open = false;
                }
                UiAction::SetNowPlayingTab(tab) => {
                    self.data.now_playing_tab = tab;
                }
                UiAction::AdjustLyricsOffset {
                    track_key,
                    new_offset_ms,
                } => {
                    if let Some(Ok(Some(lyrics))) = self.data.lyrics_cache.get_mut(&track_key) {
                        lyrics.offset_ms = new_offset_ms;
                    }
                    self.bridge.save_lyrics_offset(track_key, new_offset_ms);
                }
                UiAction::Notify { message, is_error } => {
                    self.data.push_toast(message, is_error);
                }
            }
        }
    }

    fn active_playback_banner(&self) -> Option<(String, bool, bool)> {
        if !self.data.playback.error.is_empty()
            && self.data.dismissed_error.as_deref() != Some(self.data.playback.error.as_str())
        {
            let err = &self.data.playback.error;
            let suggest_settings = err.contains("Soloist") || err.contains("key") || err.contains("pairing");
            return Some((err.clone(), suggest_settings, true));
        }

        let s = &self.data.soloist;
        match s.state.as_str() {
            "setup_required" => {
                return Some((
                    "Spotify Soloist requires an API key in Settings".to_owned(),
                    true,
                    false,
                ));
            }
            "needs_pairing" => {
                return Some((
                    format!(
                        "Open the official Spotify app and pick \"{}\" in the device picker to pair",
                        s.device_name
                    ),
                    true,
                    false,
                ));
            }
            "downloading" | "updating" => {
                return Some(("Downloading Spotify Soloist binary".to_owned(), false, false));
            }
            "error" if !s.error.is_empty() => {
                return Some((s.error.clone(), true, false));
            }
            _ => {}
        }
        None
    }
}

impl eframe::App for SpiteApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if backdrop::is_translucent_active() {
            [0.0, 0.0, 0.0, 0.0]
        } else if self.settings.dark_mode {
            Color32::from_rgb(20, 20, 21).to_normalized_gamma_f32()
        } else {
            Color32::from_rgb(250, 250, 250).to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested())
            && self.settings.close_to_tray
            && !self.allow_quit.load(Ordering::Acquire)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.desktop.hide_to_tray();
        }

        self.pump_messages(ctx);
        self.sync_active_track_assets();

        let now = Instant::now();
        let dt = self
            .data
            .last_frame_at
            .map(|prev| now.duration_since(prev).as_secs_f32().min(0.1))
            .unwrap_or(0.0);
        self.data.last_frame_at = Some(now);

        let target = if self.data.now_playing_open { 1.0 } else { 0.0 };
        let animating_overlay = (self.data.now_playing_progress - target).abs() > 0.002;
        if animating_overlay {
            let step = (dt / 0.22).max(0.02);
            if target > self.data.now_playing_progress {
                self.data.now_playing_progress = (self.data.now_playing_progress + step).min(1.0);
            } else {
                self.data.now_playing_progress = (self.data.now_playing_progress - step).max(0.0);
            }
        } else {
            self.data.now_playing_progress = target;
        }

        let preset = self.active_preset();
        self.sync_theme(ctx, &preset);

        if self.data.playback.playing && preset.now_playing.spinning_record {
            self.data.spin_angle = (self.data.spin_angle + dt * 0.65) % std::f32::consts::TAU;
        }

        let lyrics_visible = self.data.mini_player_mode
            || self.data.now_playing_progress > 0.05
            || (self.settings.right_drawer_open && self.data.right_drawer_tab == RightDrawerTab::Lyrics);
        let is_local = self.data.current_track().is_some_and(|t| t.is_local);
        let vis_needed = self.data.playback.playing
            && self.data.now_playing_progress > 0.05
            && (self.settings.show_visualizer || preset.now_playing.bass_reactivity > 0.01)
            && (is_local || self.settings.wasapi_loopback_visualizer);
        spectrum::set_visualizer_active(vis_needed);
        self.bridge.set_loopback_active(vis_needed && !is_local);

        let pos_ms = self.data.display_position_ms();
        let dur_ms = self.data.display_duration_ms();
        let track_label = self.data.current_track().map(|t| {
            let artists = t.artist_names.join(", ");
            if artists.is_empty() {
                t.name.clone()
            } else {
                format!("{} — {artists}", t.name)
            }
        });
        self.desktop
            .sync_playback(self.data.playback.playing, track_label.as_deref());
        self.discord
            .sync_playback(&self.data.playback, pos_ms, dur_ms);
        self.data.discord_status = self.discord.status();
        self.scrobble.tick(
            self.settings.listenbrainz_enabled,
            self.settings.lastfm_enabled,
            self.data.current_track(),
            self.data.playback.playing && !self.data.playback.buffering,
        );
        self.data.scrobble_status = self.scrobble.status();

        let playing = self.data.playback.playing && !self.data.playback.buffering;
        let shader_animating = self.backdrop_renderer.is_crossfading()
            || (playing
                && ((self.data.now_playing_progress > 0.01 && preset.now_playing.speed > 0.0)
                    || (!preset.supports_mica && preset.browse_backdrop.speed > 0.0)));

        if animating_overlay || (playing && (lyrics_visible || vis_needed || shader_animating)) {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if playing {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut actions = Vec::new();

        // Global keyboard shortcuts
        if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::M))
            && self.data.playback.auth_state == "ready"
        {
            actions.push(UiAction::ToggleMiniPlayer);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.data.dsp_popover_open {
                self.data.dsp_popover_open = false;
            } else if self.data.devices_popover_open {
                self.data.devices_popover_open = false;
            } else if self.data.mini_player_mode {
                actions.push(UiAction::ToggleMiniPlayer);
            } else if self.data.now_playing_open {
                if self.data.theme_picker_open {
                    self.data.theme_picker_open = false;
                } else {
                    self.data.now_playing_open = false;
                }
            }
        }
        if self.data.playback.auth_state == "ready" {
            let focus_shortcut = ui.input(|i| {
                i.modifiers.ctrl && (i.key_pressed(egui::Key::K) || i.key_pressed(egui::Key::F))
            });
            if focus_shortcut {
                actions.push(UiAction::FocusSearch);
            } else if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowRight)) {
                actions.push(UiAction::Next);
            } else if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowLeft)) {
                actions.push(UiAction::Previous);
            } else if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowUp)) {
                actions.push(UiAction::SetVolume(self.data.volume.saturating_add(5).min(100)));
            } else if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowDown)) {
                actions.push(UiAction::SetVolume(self.data.volume.saturating_sub(5)));
            } else if !ui.ctx().egui_wants_keyboard_input() {
                if ui.input(|i| i.key_pressed(egui::Key::Space)) {
                    actions.push(UiAction::TogglePlayPause);
                } else if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    let cur = self.data.display_position_ms();
                    let dur = self.data.display_duration_ms();
                    let target = cur.saturating_add(5_000);
                    actions.push(UiAction::Seek(if dur > 0 { target.min(dur) } else { target }));
                } else if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    let target = self.data.display_position_ms().saturating_sub(5_000);
                    actions.push(UiAction::Seek(target));
                } else if ui.input(|i| i.key_pressed(egui::Key::M)) {
                    actions.push(UiAction::ToggleMute);
                } else if !self.data.mini_player_mode && ui.input(|i| i.key_pressed(egui::Key::Q)) {
                    if self.settings.right_drawer_open
                        && self.data.right_drawer_tab == RightDrawerTab::Queue
                    {
                        actions.push(UiAction::ToggleQueueDrawer);
                    } else {
                        actions.push(UiAction::SetRightDrawerTab(RightDrawerTab::Queue));
                        if !self.settings.right_drawer_open {
                            actions.push(UiAction::ToggleQueueDrawer);
                        }
                    }
                } else if !self.data.mini_player_mode && ui.input(|i| i.key_pressed(egui::Key::L)) {
                    if self.settings.right_drawer_open
                        && self.data.right_drawer_tab == RightDrawerTab::Lyrics
                    {
                        actions.push(UiAction::ToggleQueueDrawer);
                    } else {
                        actions.push(UiAction::SetRightDrawerTab(RightDrawerTab::Lyrics));
                        if !self.settings.right_drawer_open {
                            actions.push(UiAction::ToggleQueueDrawer);
                        }
                    }
                }
            }
        }

        let preset = self.active_preset();
        let translucent = backdrop::is_translucent_active();
        let dyn_accent = self.dynamic_accent();
        let tokens = ThemeTokens::from_preset(&preset, self.settings.dark_mode, dyn_accent, translucent);
        let ctx_clone = ui.ctx().clone();

        if self.data.mini_player_mode {
            CentralPanel::default()
                .frame(Frame::NONE.fill(tokens.window_bg))
                .show(ui, |ui| {
                    mini_player::draw(ui, &mut self.data, &mut self.covers, &tokens, &mut actions);
                });
            self.handle_actions(&ctx_clone, actions);
            return;
        }
        let time_secs = self.started_at.elapsed().as_secs_f32();
        let (bars, bass_energy) = spectrum::snapshot();

        // Subtle browse backdrop behind translucent panels when active theme isn't pure Mica.
        let full_rect = ui.max_rect();
        if (!preset.supports_mica || !translucent)
            && self.data.now_playing_progress < 0.99
            && self.data.active_art.is_some()
        {
            let bb = &preset.browse_backdrop;
            self.backdrop_renderer.paint(
                ui,
                full_rect,
                BackdropParams {
                    style: bb.style,
                    time: time_secs * bb.speed,
                    warp_intensity: bb.warp_intensity,
                    scale: 1.18,
                    rotate: 0.0,
                    saturation: bb.saturation,
                    contrast: bb.contrast,
                    dim: bb.dim,
                    alpha: bb.alpha,
                    bass_pulse: 0.0,
                },
                tokens.accent,
            );
        }

        // Custom frameless titlebar
        Panel::top("titlebar")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(titlebar::TITLEBAR_HEIGHT)
            .frame(Frame::NONE.fill(tokens.titlebar_bg))
            .show(ui, |ui| {
                titlebar::draw(ui, &mut self.data, &tokens, &mut actions);
            });

        if self.data.now_playing_progress < 0.99 {
            let show_login = !self.data.has_authenticated_once
                || self.data.playback.auth_state == "needs_login";
            if show_login {
                CentralPanel::default()
                    .frame(Frame::NONE.fill(tokens.window_bg).inner_margin(Margin::same(24)))
                    .show(ui, |ui| {
                        login::draw(ui, &self.data, &tokens, &mut actions);
                    });
            } else {
                // Collapsible left sidebar (full-height from titlebar to bottom edge)
                let side_w = if self.settings.sidebar_collapsed {
                    56.0
                } else {
                    248.0
                };
                Panel::left("sidebar")
                    .resizable(!self.settings.sidebar_collapsed)
                    .default_size(side_w)
                    .min_size(if self.settings.sidebar_collapsed { 56.0 } else { 200.0 })
                    .max_size(if self.settings.sidebar_collapsed { 56.0 } else { 320.0 })
                    .frame(
                        Frame::NONE
                            .fill(tokens.sidebar_bg)
                            .inner_margin(Margin::symmetric(10, 12)),
                    )
                    .show(ui, |ui| {
                        sidebar::draw(
                            ui,
                            &mut self.data,
                            &mut self.covers,
                            &tokens,
                            self.settings.sidebar_collapsed,
                            &mut actions,
                        );
                    });

                // Optional right Queue | Lyrics drawer
                if self.settings.right_drawer_open {
                    Panel::right("queue_drawer")
                        .resizable(true)
                        .default_size(320.0)
                        .min_size(260.0)
                        .max_size(440.0)
                        .frame(
                            Frame::NONE
                                .fill(tokens.sidebar_bg)
                                .inner_margin(Margin::same(14)),
                        )
                        .show(ui, |ui| {
                            queue::draw_drawer(
                                ui,
                                &self.data,
                                &mut self.covers,
                                &mut self.karaoke_state,
                                &preset.lyrics,
                                &tokens,
                                &mut actions,
                            );
                        });
                }

                // Bottom player bar (floating capsule on wide viewports, docked below 980px)
                let floating_bar = full_rect.width() >= 980.0;
                let bar_h = if floating_bar {
                    player_bar::PLAYER_BAR_FLOATING_HEIGHT
                } else {
                    player_bar::PLAYER_BAR_HEIGHT
                };
                let bar_panel_fill = if floating_bar {
                    tokens.window_bg
                } else {
                    tokens.player_bar_bg
                };
                Panel::bottom("player_bar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(bar_h)
                    .frame(Frame::NONE.fill(bar_panel_fill))
                    .show(ui, |ui| {
                        let dsp_active = self.settings.dsp.eq_enabled
                            || (self.settings.dsp.speed - 1.0).abs() > 0.01
                            || self.settings.dsp.crossfade_secs > 0.2
                            || self.settings.dsp.replaygain_enabled;
                        player_bar::draw(
                            ui,
                            &mut self.data,
                            &mut self.covers,
                            &tokens,
                            self.settings.right_drawer_open,
                            dsp_active,
                            floating_bar,
                            &mut actions,
                        );
                    });

                // Playback error / Soloist setup banner above player bar
                if let Some((banner_msg, suggest_settings, dismissible)) =
                    self.active_playback_banner()
                {
                    Panel::bottom("playback_banner")
                        .resizable(false)
                        .show_separator_line(false)
                        .frame(
                            Frame::NONE
                                .fill(Color32::from_rgba_unmultiplied(
                                    tokens.danger.r(),
                                    tokens.danger.g(),
                                    tokens.danger.b(),
                                    if tokens.dark { 34 } else { 22 },
                                ))
                                .stroke(Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(
                                        tokens.danger.r(),
                                        tokens.danger.g(),
                                        tokens.danger.b(),
                                        80,
                                    ),
                                ))
                                .inner_margin(Margin::symmetric(16, 8)),
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                icons::icon_widget(ui, 16.0, Icon::AlertCircle, tokens.danger);
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        &banner_msg,
                                        12.5,
                                        tokens.text,
                                    ))
                                    .wrap(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if dismissible
                                        && controls::icon_btn(
                                            ui,
                                            Icon::WinClose,
                                            13.0,
                                            vec2(24.0, 24.0),
                                            tokens.text_muted,
                                            tokens.surface_hover,
                                            None,
                                            6.0,
                                            "Dismiss",
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::DismissError);
                                    }
                                    if suggest_settings
                                        && controls::secondary_btn(
                                            ui,
                                            Some(Icon::Settings),
                                            "Playback settings",
                                            &tokens,
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::Navigate(Route::Settings));
                                    }
                                    if dismissible
                                        && self.data.current_track().is_some()
                                        && controls::secondary_btn(
                                            ui,
                                            Some(Icon::Refresh),
                                            "Retry",
                                            &tokens,
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::TogglePlayPause);
                                    }
                                });
                            });
                        });
                }

                // Main browse / settings view
                CentralPanel::default()
                    .frame(
                        Frame::NONE
                            .fill(tokens.window_bg)
                            .inner_margin(Margin::symmetric(24, 20)),
                    )
                    .show(ui, |ui| {
                        match self.data.route.clone() {
                            Route::Home => home::draw(
                                ui,
                                &mut self.data,
                                &mut self.covers,
                                &tokens,
                                &mut actions,
                            ),
                            Route::Library(tab) => library::draw(
                                ui,
                                tab,
                                &mut self.data,
                                &mut self.covers,
                                &tokens,
                                &mut actions,
                            ),
                            Route::Settings => settings::draw(
                                ui,
                                &mut self.data,
                                &self.settings,
                                &self.data_dir,
                                self.using_wgpu,
                                &tokens,
                                &mut actions,
                            ),
                            _ => browse::draw(
                                ui,
                                &mut self.data,
                                &mut self.covers,
                                &tokens,
                                &mut actions,
                            ),
                        }
                    });
            }
        }

        // Slide-Up Now Playing Overlay
        if self.data.now_playing_progress > 0.002 {
            let t = self.data.now_playing_progress;
            let eased = 1.0 - (1.0 - t).powi(3);
            let top_y = titlebar::TITLEBAR_HEIGHT;
            let avail_h = (full_rect.height() - top_y).max(100.0);
            let y_offset = (1.0 - eased) * avail_h;
            let np_rect = Rect::from_min_max(
                pos2(full_rect.left(), top_y + y_offset),
                full_rect.max,
            );
            now_playing::draw(
                ui,
                np_rect,
                &mut self.data,
                &mut self.covers,
                &self.backdrop_renderer,
                &preset,
                &self.settings,
                &tokens,
                &mut self.karaoke_state,
                time_secs,
                bass_energy,
                &bars,
                &mut actions,
            );
        }

        // Spotify Connect Devices / Audio & DSP popovers
        if self.data.devices_popover_open && self.data.now_playing_progress < 0.05 {
            self.draw_connect_devices_popover(ui.ctx(), &tokens, &mut actions);
        } else if self.data.dsp_popover_open && self.data.now_playing_progress < 0.05 {
            dsp::draw_dsp_popover(
                ui.ctx(),
                &mut self.data,
                &self.settings,
                &tokens,
                &mut actions,
            );
        }

        // Toast notifications
        if !self.data.toasts.is_empty() {
            egui::Area::new(egui::Id::unique("toasts_overlay"))
                .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-16.0, -96.0))
                .show(ui.ctx(), |ui| {
                    ui.vertical(|ui| {
                        for toast in &self.data.toasts {
                            let border = if toast.is_error {
                                tokens.danger
                            } else {
                                tokens.border
                            };
                            Frame::NONE
                                .fill(tokens.card_bg)
                                .stroke(Stroke::new(1.0, border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.label(fonts::rich_regular(
                                        &toast.message,
                                        12.5,
                                        tokens.text,
                                    ));
                                });
                            ui.add_space(4.0);
                        }
                    });
                });
        }

        if translucent {
            spite_visuals::shader::paint_translucent_sync_barrier(ui.ctx(), full_rect);
        }

        self.handle_actions(&ctx_clone, actions);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.snapshot_resume_queue();
        spectrum::set_visualizer_active(false);
        self.discord.shutdown();
        self.desktop.shutdown();
        if let Some(gl) = gl {
            self.backdrop_renderer.destroy(gl);
        }
        self.bridge.shutdown();
    }
}

impl SpiteApp {
    fn draw_connect_devices_popover(
        &mut self,
        ctx: &egui::Context,
        tokens: &ThemeTokens,
        actions: &mut Vec<UiAction>,
    ) {
        egui::Area::new(egui::Id::unique("connect_devices_popover"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -96.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(tokens.card_bg)
                    .stroke(Stroke::new(1.0, tokens.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(292.0);
                        ui.horizontal(|ui| {
                            icons::icon_widget(ui, 15.0, Icon::Devices, tokens.accent);
                            ui.label(fonts::rich_semibold("Spotify Connect", 14.0, tokens.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if controls::icon_btn(
                                    ui,
                                    Icon::WinClose,
                                    12.0,
                                    vec2(24.0, 24.0),
                                    tokens.text_muted,
                                    tokens.surface_hover,
                                    None,
                                    6.0,
                                    "Close",
                                )
                                .clicked()
                                {
                                    self.data.devices_popover_open = false;
                                }
                                if self.data.personal_api.connected
                                    && self.data.personal_api.devices_authorized
                                    && controls::icon_btn(
                                        ui,
                                        Icon::Refresh,
                                        13.0,
                                        vec2(24.0, 24.0),
                                        tokens.text_muted,
                                        tokens.surface_hover,
                                        None,
                                        6.0,
                                        "Refresh devices",
                                    )
                                    .clicked()
                                {
                                    actions.push(UiAction::RefreshConnectDevices);
                                }
                            });
                        });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(8.0);

                        if !self.data.soloist.device_name.is_empty() {
                            ui.label(fonts::rich_mono(
                                format!("Local engine: {}", self.data.soloist.device_name),
                                11.5,
                                tokens.text_muted,
                            ));
                            ui.add_space(6.0);
                        }

                        if !self.data.personal_api.connected
                            || !self.data.personal_api.devices_authorized
                        {
                            ui.add(
                                egui::Label::new(fonts::rich_regular(
                                    "Connect your Spotify Developer Client ID with Connect permissions in Settings to view and transfer playback across devices.",
                                    12.0,
                                    tokens.text_muted,
                                ))
                                .wrap(),
                            );
                            ui.add_space(10.0);
                            if controls::secondary_btn(
                                ui,
                                Some(Icon::Settings),
                                "Open Settings",
                                tokens,
                            )
                            .clicked()
                            {
                                self.data.devices_popover_open = false;
                                actions.push(UiAction::Navigate(Route::Settings));
                            }
                        } else if self.data.connect_devices_loading
                            && self.data.connect_devices.is_empty()
                        {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(fonts::rich_regular(
                                    "Discovering devices...",
                                    12.5,
                                    tokens.text_muted,
                                ));
                            });
                        } else if let Some(err) = &self.data.connect_devices_error {
                            ui.add(
                                egui::Label::new(fonts::rich_regular(err, 12.0, tokens.danger))
                                    .wrap(),
                            );
                            ui.add_space(8.0);
                            if controls::secondary_btn(ui, Some(Icon::Refresh), "Retry", tokens)
                                .clicked()
                            {
                                actions.push(UiAction::RefreshConnectDevices);
                            }
                        } else if self.data.connect_devices.is_empty() {
                            ui.label(fonts::rich_regular(
                                "No active Spotify Connect devices found",
                                12.5,
                                tokens.text_muted,
                            ));
                        } else {
                            for dev in &self.data.connect_devices {
                                let can_transfer =
                                    dev.id.is_some() && !dev.is_restricted;
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 40.0),
                                    if can_transfer {
                                        egui::Sense::click()
                                    } else {
                                        egui::Sense::hover()
                                    },
                                );
                                if ui.is_rect_visible(rect) {
                                    if dev.is_active {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            tokens.surface_hover,
                                        );
                                    } else if can_transfer && resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            tokens.surface,
                                        );
                                    }
                                    let inner = rect.shrink2(vec2(10.0, 4.0));
                                    let mut child = ui
                                        .new_child(egui::UiBuilder::new().max_rect(inner));
                                    child.horizontal_centered(|ui| {
                                        let col = if dev.is_active {
                                            tokens.accent
                                        } else {
                                            tokens.text
                                        };
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.add(
                                                egui::Label::new(fonts::rich_semibold(
                                                    &dev.name,
                                                    12.5,
                                                    col,
                                                ))
                                                .selectable(false)
                                                .truncate(),
                                            );
                                            let sub = if dev.is_active {
                                                format!("{} · Active", dev.kind)
                                            } else {
                                                dev.kind.clone()
                                            };
                                            ui.label(fonts::rich_regular(
                                                sub,
                                                11.0,
                                                tokens.text_muted,
                                            ));
                                        });
                                    });
                                }
                                if can_transfer && resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if can_transfer
                                    && resp.clicked()
                                    && let Some(id) = &dev.id
                                {
                                    actions.push(UiAction::TransferPlayback {
                                        device_id: id.clone(),
                                        device_name: dev.name.clone(),
                                    });
                                }
                            }
                        }
                    });
            });
    }
}
