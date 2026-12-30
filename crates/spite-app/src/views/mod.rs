pub mod arrive;
mod chrome;
pub mod context_menu;
pub mod detail;
pub mod discover;
pub mod drawer;
pub mod home;
pub mod karaoke;
pub mod library;
pub mod mini_player;
mod modals;
pub mod now_playing;
pub mod overlays;
pub mod player_bar;
#[cfg(debug_assertions)]
mod qa;
mod responses;
pub mod search;
pub mod settings;
pub mod setup;
pub mod sidebar;
pub mod stats;
#[cfg(test)]
mod table_bench;
pub mod theme_studio;
pub mod titlebar;
pub mod track_table;
pub mod widgets;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use egui::{CentralPanel, Color32, Frame, Margin, Panel, ScrollArea};
use spite_core::{PlaybackStatus, TrackQuery};

use crate::bridge::{Bridge, UiRequest, read_dotenv_client_id};
use crate::covers::CoverCache;
use crate::keybindings;
use crate::preset;
use crate::shader::Background;
use crate::state::{DrawerTab, Route, UiState};
use crate::theme::{self, AccentSource, Appearance};
use karaoke::KaraokeState;

/// Clear the stored offset, kinetic velocity and any pending scroll animation
/// exactly once per visit, including when a cached page is opened again.
fn page_scroll(ui: &egui::Ui, state: &mut UiState, salt: &'static str) -> ScrollArea {
    if std::mem::take(&mut state.reset_page_scroll) {
        egui::scroll_area::State::default()
            .store(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(salt)));
    }
    ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false, false])
}

enum SafeJamAction {
    Forward(UiRequest),
    Rewrite { req: UiRequest, toast: &'static str },
    Block(&'static str),
}

fn filter_request_for_safe_jam(req: UiRequest) -> SafeJamAction {
    const QUEUED_MSG: &str = "Queued track safely for Jam.";
    const BLOCKED_MSG: &str = "Safe Jam mode blocked interrupting the Jam session.";
    match req {
        UiRequest::PlaySearchTrack(track) => {
            filter_request_for_safe_jam(UiRequest::PlayUri(track.uri))
        }
        UiRequest::PlayLocalTracks { .. } | UiRequest::PlayQueueItem { .. } => {
            SafeJamAction::Block(BLOCKED_MSG)
        }
        UiRequest::PlayUri(uri) => {
            if uri.starts_with("spotify:track:") {
                SafeJamAction::Rewrite {
                    req: UiRequest::AddToQueue(uri),
                    toast: QUEUED_MSG,
                }
            } else {
                SafeJamAction::Block(BLOCKED_MSG)
            }
        }
        UiRequest::PlayTrackList { uris, start_index } => {
            if let Some(uri) = uris
                .get(start_index)
                .filter(|u| u.starts_with("spotify:track:"))
                .cloned()
            {
                SafeJamAction::Rewrite {
                    req: UiRequest::AddToQueue(uri),
                    toast: QUEUED_MSG,
                }
            } else {
                SafeJamAction::Block(BLOCKED_MSG)
            }
        }
        UiRequest::PlayContext {
            fallback_track_uri, ..
        } => {
            if let Some(uri) = fallback_track_uri.filter(|u| u.starts_with("spotify:track:")) {
                SafeJamAction::Rewrite {
                    req: UiRequest::AddToQueue(uri),
                    toast: QUEUED_MSG,
                }
            } else {
                SafeJamAction::Block(BLOCKED_MSG)
            }
        }
        UiRequest::PlayContextWithFallback {
            fallback_uris,
            start_index,
            ..
        } => {
            if let Some(uri) = fallback_uris
                .get(start_index)
                .filter(|u| u.starts_with("spotify:track:"))
                .cloned()
            {
                SafeJamAction::Rewrite {
                    req: UiRequest::AddToQueue(uri),
                    toast: QUEUED_MSG,
                }
            } else {
                SafeJamAction::Block(BLOCKED_MSG)
            }
        }
        other => SafeJamAction::Forward(other),
    }
}

pub struct SpiteApp {
    bridge: Bridge,
    state: UiState,
    covers: CoverCache,
    bg: Background,
    karaoke_state: KaraokeState,
    last_preset_id: String,
    last_theme_light: Option<bool>,
    smtc: Option<crate::win_smtc::WinSmtc>,
    #[cfg(windows)]
    taskbar: Option<crate::win_taskbar::Taskbar>,
    force_quit: bool,
    /// Hotkey settings that are registered with Windows; `None` while none are.
    registered_hotkeys: Option<BTreeMap<String, String>>,
    last_ui_at: Instant,
    pending_open_uri: Option<String>,
    #[cfg(debug_assertions)]
    qa: qa::QaDriver,
}

impl SpiteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        bg: Background,
        raw_hwnd: Option<*mut std::ffi::c_void>,
        initial_uri: Option<String>,
    ) -> Result<Self, String> {
        let bridge = Bridge::new(cc.egui_ctx.clone())?;
        let initial_app = bridge.initial_state();
        let covers = CoverCache::new_with_proxy(
            bridge.runtime_handle(),
            &initial_app.settings.proxy_mode,
            &initial_app.settings.proxy_url,
        );
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let dotenv_id = read_dotenv_client_id();
        let mut state = UiState::new(initial_app, dotenv_id);

        crate::single_instance::set_egui_ctx(&cc.egui_ctx);
        crate::win_tray::set_egui_ctx(&cc.egui_ctx);
        crate::win_hotkeys::set_egui_ctx(&cc.egui_ctx);
        let smtc = raw_hwnd.and_then(|h| {
            let _ = crate::win_tray::init(h);
            crate::win_hotkeys::init(h);
            match crate::win_smtc::WinSmtc::new(h) {
                Ok(s) => Some(s),
                Err(err) => {
                    log::warn!("WinSmtc init skipped: {err}");
                    None
                }
            }
        });

        preset::set_active(&state.app.settings.theme_id);
        let p = preset::active();
        let file_theme = theme::file_theme(&bridge.themes_dir().join("theme.conf"));
        theme::set_file_theme(&cc.egui_ctx, file_theme);

        let appearance = Appearance::from_key(&state.app.settings.appearance_mode);
        let is_light = theme::file_light().unwrap_or_else(|| appearance.is_light(&cc.egui_ctx));
        theme::set_mode(&cc.egui_ctx, is_light);
        theme::apply_chrome(&cc.egui_ctx, p);

        if state.app.auth.connected {
            state.loading_home = true;
            state.loading_library = true;
            state.made_for_you_loading = true;
            bridge.send(UiRequest::LoadHome(state.top_tracks_range));
            bridge.send(UiRequest::LoadMadeForYou {
                force_refresh: false,
            });
            bridge.send(UiRequest::LoadLibrary);
            bridge.send(UiRequest::LoadPlaylistFolders);
            bridge.send(UiRequest::RefreshDevices);
            bridge.send(UiRequest::RefreshConnectState);
        }

        Ok(Self {
            bridge,
            state,
            covers,
            bg,
            karaoke_state: KaraokeState::default(),
            last_preset_id: p.id.clone(),
            last_theme_light: Some(is_light),
            smtc,
            #[cfg(windows)]
            taskbar: raw_hwnd.and_then(|h| crate::win_taskbar::Taskbar::new(h, &cc.egui_ctx)),
            force_quit: false,
            registered_hotkeys: None,
            last_ui_at: Instant::now(),
            pending_open_uri: initial_uri,
            #[cfg(debug_assertions)]
            qa: qa::QaDriver::from_env(),
        })
    }

    fn handle_spotify_uri(&mut self, uri: &str, reqs: &mut Vec<UiRequest>) {
        let valid_id = |id: &str| {
            !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
        };
        if let Some(id) = uri.strip_prefix("spotify:playlist:")
            && valid_id(id)
        {
            self.state.navigate(Route::Playlist(id.to_owned()));
            self.sync_route_load(reqs);
        } else if let Some(id) = uri.strip_prefix("spotify:album:")
            && valid_id(id)
        {
            self.state.navigate(Route::Album(id.to_owned()));
            self.sync_route_load(reqs);
        } else if let Some(id) = uri.strip_prefix("spotify:artist:")
            && valid_id(id)
        {
            self.state.navigate(Route::Artist(id.to_owned()));
            self.sync_route_load(reqs);
        } else if let Some(id) = uri.strip_prefix("spotify:track:")
            && valid_id(id)
        {
            reqs.push(UiRequest::PlayUri(format!("spotify:track:{id}")));
        }
    }

    fn sync_route_load(&mut self, reqs: &mut Vec<UiRequest>) {
        match &self.state.route {
            Route::Playlist(id) => {
                if self
                    .state
                    .playlist_detail
                    .as_ref()
                    .is_none_or(|p| p.id != *id)
                {
                    self.state.loading_detail = true;
                    reqs.push(UiRequest::LoadPlaylist(id.clone()));
                }
            }
            Route::Album(id) => {
                if self.state.album_detail.as_ref().is_none_or(|a| a.id != *id) {
                    self.state.loading_detail = true;
                    reqs.push(UiRequest::LoadAlbum(id.clone()));
                }
            }
            Route::Artist(id) => {
                if self
                    .state
                    .artist_detail
                    .as_ref()
                    .is_none_or(|a| a.artist.id != *id)
                {
                    self.state.loading_detail = true;
                    reqs.push(UiRequest::LoadArtist(id.clone()));
                }
            }
            Route::Home => {
                if !self.state.home_loaded && !self.state.loading_home {
                    self.state.loading_home = true;
                    reqs.push(UiRequest::LoadHome(self.state.top_tracks_range));
                }
            }
            Route::Discover => {
                if !self.state.discover_loaded && !self.state.loading_discover {
                    self.state.loading_discover = true;
                    reqs.push(UiRequest::LoadDiscover {
                        fresh_days: self.state.fresh_days,
                    });
                }
            }
            Route::Library => {
                if !self.state.library_loaded && !self.state.loading_library {
                    self.state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                if !self.state.smart_playlists_loaded {
                    reqs.push(UiRequest::LoadSmartPlaylists);
                }
            }
            Route::Stats => {
                if !self.state.loading_stats {
                    self.state.loading_stats = true;
                    reqs.push(UiRequest::LoadListeningStats(self.state.stats_range));
                }
            }
            Route::Mix(id) => {
                let found = self
                    .state
                    .home
                    .made_for_you
                    .iter()
                    .chain(self.state.discover.made_for_you.iter())
                    .find(|m| m.id == *id)
                    .cloned();
                if let Some(mix) = found {
                    self.state.active_mix = Some(mix);
                } else if !self.state.made_for_you_loading {
                    self.state.made_for_you_loading = true;
                    reqs.push(UiRequest::LoadMadeForYou {
                        force_refresh: false,
                    });
                }
            }
            Route::Search | Route::Settings | Route::Setup | Route::ThemeStudio => {}
        }
    }

    fn sync_current_track(&mut self, ctx: &egui::Context, reqs: &mut Vec<UiRequest>) {
        let Some(track) = self.state.app.playback.current_track.clone() else {
            if !self.state.last_backdrop_cover.is_empty() {
                self.bg.reset_idle();
                self.state.cover_accent = None;
                self.state.last_backdrop_cover.clear();
            }
            self.state.last_queue_track_uri = None;
            return;
        };

        if !track.cover_url.is_empty()
            && track.cover_url != self.state.last_backdrop_cover
            && let Some(art) = self.covers.ensure_processed(ctx, &track.cover_url)
        {
            self.bg.set_art(art);
            self.state.cover_accent = Some(art.accent);
            self.state.art_brightness = art.brightness;
            self.state.art_changed_secs = self.state.last_frame;
            self.state.last_backdrop_cover = track.cover_url.clone();
        }

        if !track.uri.is_empty()
            && self.state.last_queue_track_uri.as_deref() != Some(track.uri.as_str())
        {
            self.state.last_queue_track_uri = Some(track.uri.clone());
            if (self.state.drawer_open && self.state.drawer_tab == DrawerTab::Queue)
                || (self.state.now_playing_open
                    && self.state.now_playing_tab == crate::state::NowPlayingTab::Queue)
            {
                reqs.push(UiRequest::LoadQueue);
            }
        }

        if !track.uri.is_empty()
            && !track.name.trim().is_empty()
            && !self.state.lyrics_cache.contains_key(&track.uri)
            && !self.state.loading_lyrics.contains(&track.uri)
        {
            self.state.loading_lyrics.insert(track.uri.clone());
            reqs.push(UiRequest::FetchLyrics(TrackQuery {
                track_key: track.uri.clone(),
                title: track.name.clone(),
                artist: track.artist_line(),
                album: track.album_name.clone(),
                duration_ms: track.duration_ms,
            }));
        }
    }

    fn process_system_events(&mut self, ctx: &egui::Context, now: f64, reqs: &mut Vec<UiRequest>) {
        if self.state.app.auth.connected
            && self.state.app.settings.setup_completed
            && let Some(uri) = self.pending_open_uri.take()
        {
            self.handle_spotify_uri(&uri, reqs);
        }
        for msg in crate::single_instance::drain_messages() {
            match msg {
                crate::single_instance::InstanceMessage::Show => {
                    crate::win_tray::show_window();
                }
                crate::single_instance::InstanceMessage::OpenUri(uri) => {
                    crate::win_tray::show_window();
                    if self.state.app.auth.connected && self.state.app.settings.setup_completed {
                        self.handle_spotify_uri(&uri, reqs);
                    } else {
                        self.pending_open_uri = Some(uri);
                    }
                }
            }
        }
        for tray_act in crate::win_tray::drain_actions() {
            match tray_act {
                crate::win_tray::TrayAction::Show => crate::win_tray::show_window(),
                crate::win_tray::TrayAction::ToggleShow => {
                    crate::win_tray::toggle_window_visibility()
                }
                crate::win_tray::TrayAction::PlayPause => {
                    if self.state.app.playback.status == PlaybackStatus::Playing {
                        reqs.push(UiRequest::Pause);
                    } else {
                        reqs.push(UiRequest::Play);
                    }
                }
                crate::win_tray::TrayAction::Next => reqs.push(UiRequest::Next),
                crate::win_tray::TrayAction::Prev => reqs.push(UiRequest::Prev),
                crate::win_tray::TrayAction::Quit => {
                    self.force_quit = true;
                    crate::win_tray::show_window();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.tick_sleep_timer(ctx, now, reqs);
        if let Some(smtc) = self.smtc.as_mut() {
            smtc.sync(
                &self.state.app.playback,
                self.state.app.settings.smtc_enabled,
            );
        }
        if crate::win_tray::is_active() {
            let tip = match self.state.app.playback.current_track.as_ref() {
                Some(t) => {
                    let suffix = if self.state.app.playback.status == PlaybackStatus::Paused {
                        " [Paused]"
                    } else {
                        ""
                    };
                    format!("spitefy — {} — {}{suffix}", t.name, t.artist_line())
                }
                None => "spitefy".to_owned(),
            };
            crate::win_tray::update_tooltip(&tip);
        }
        #[cfg(windows)]
        if let Some(taskbar) = &mut self.taskbar {
            let (pos_ms, dur_ms, playing) = self.state.playback_progress();
            taskbar.sync(playing, pos_ms, dur_ms, &self.state.app.jam);
        }
        for action in crate::win_hotkeys::drain_actions() {
            if !matches!(
                action.as_str(),
                "play_pause" | "next_track" | "prev_track" | "like_current"
            ) {
                crate::win_tray::show_window();
            }
            self.run_shortcut(ctx, &action, reqs);
        }

        for action in titlebar::drain_media_actions() {
            match action {
                titlebar::MediaAction::PlayPause => {
                    if self.state.app.playback.status == PlaybackStatus::Playing {
                        reqs.push(UiRequest::Pause);
                    } else {
                        reqs.push(UiRequest::Play);
                    }
                }
                titlebar::MediaAction::Play => reqs.push(UiRequest::Play),
                titlebar::MediaAction::Pause | titlebar::MediaAction::Stop => {
                    reqs.push(UiRequest::Pause);
                }
                titlebar::MediaAction::Next => reqs.push(UiRequest::Next),
                titlebar::MediaAction::Prev => reqs.push(UiRequest::Prev),
                titlebar::MediaAction::NavBack => self.try_nav_back(now, reqs),
                titlebar::MediaAction::NavForward => self.try_nav_forward(now, reqs),
            }
        }
    }

    fn sync_theme_and_backdrop(
        &mut self,
        ctx: &egui::Context,
    ) -> (&'static preset::Preset, Color32) {
        preset::set_active(&self.state.app.settings.theme_id);
        let p = preset::active();

        let file_theme = theme::file_theme(&self.bridge.themes_dir().join("theme.conf"));
        theme::set_file_theme(ctx, file_theme);

        let user_light = theme::file_light().unwrap_or_else(|| {
            Appearance::from_key(&self.state.app.settings.appearance_mode).is_light(ctx)
        });
        let stage_light = if self.state.now_playing_open {
            false
        } else {
            user_light
        };

        let preset_changed = self.last_preset_id != p.id;
        let mode_changed = self.last_theme_light != Some(stage_light);
        if mode_changed {
            theme::set_mode(ctx, stage_light);
            self.last_theme_light = Some(stage_light);
        }
        if preset_changed || mode_changed {
            theme::apply_chrome(ctx, p);
            self.last_preset_id = p.id.clone();
        }

        let accent = theme::resolve_accent(
            self.state.app.settings.react_to_cover,
            AccentSource::from_key(&self.state.app.settings.accent_source),
            p,
            self.state.cover_accent,
            file_theme.accent,
        );

        let is_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        titlebar::set_fullscreen(ctx, is_fullscreen);
        titlebar::set_classic(ctx, self.state.app.settings.classic_titlebar);
        titlebar::sync(ctx, !self.state.now_playing_open);
        crate::win_backdrop::follow(
            crate::win_backdrop::shows() && !self.state.now_playing_open,
            stage_light,
        );

        (p, accent)
    }

    /// Runs an action from `keybindings::SHORTCUT_ACTIONS`.
    fn run_shortcut(&mut self, ctx: &egui::Context, action: &str, reqs: &mut Vec<UiRequest>) {
        let state = &mut self.state;
        match action {
            "play_pause" => {
                reqs.push(if state.app.playback.status == PlaybackStatus::Playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            }
            "next_track" => reqs.push(UiRequest::Next),
            "prev_track" => reqs.push(UiRequest::Prev),
            "like_current" => {
                if let Some(track) = state.app.playback.current_track.as_ref()
                    && !track.id.is_empty()
                {
                    reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                }
            }
            "toggle_mini_player" => mini_player::toggle(ctx, state),
            "toggle_lyrics" | "toggle_queue" | "focus_search" | "command_palette" => {
                if state.mini_player {
                    mini_player::toggle(ctx, state);
                }
                match action {
                    "toggle_lyrics" => player_bar::toggle_panel(state, DrawerTab::Lyrics, reqs),
                    "toggle_queue" => player_bar::toggle_panel(state, DrawerTab::Queue, reqs),
                    "focus_search" => {
                        state.now_playing_open = false;
                        state.focus_search_box = true;
                    }
                    _ => {
                        state.context_menu = None;
                        state.settings_overlay_open = false;
                        state.command_palette_open = !state.command_palette_open;
                        if state.command_palette_open {
                            state.command_palette_query.clear();
                            state.command_palette_selected = 0;
                            state.command_palette_focus = true;
                        }
                    }
                }
            }
            _ => log::warn!("unknown shortcut action {action}"),
        }
    }

    /// Registers the global hotkeys after they changed. They are released while a new shortcut is
    /// recorded, because Windows would swallow the keys otherwise.
    fn sync_global_hotkeys(&mut self) {
        let wanted = &self.state.app.settings.global_hotkeys;
        if self.state.shortcut_capture_target.is_some() {
            if self.registered_hotkeys.take().is_some() {
                crate::win_hotkeys::sync_hotkeys(&BTreeMap::new());
            }
        } else if self.registered_hotkeys.as_ref() != Some(wanted) {
            crate::win_hotkeys::sync_hotkeys(&keybindings::effective_bindings(wanted, true));
            self.registered_hotkeys = Some(wanted.clone());
        }
    }

    /// Keeps running in the tray instead of closing, when that is enabled.
    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested())
            && self.state.app.settings.setup_completed
            && self.state.app.settings.close_to_tray
            && !self.force_quit
            && crate::win_tray::is_active()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::win_tray::hide_window();
        }
    }

    /// Current time in the clock of `UiState`. egui's own clock stands still while the window is
    /// hidden, which would stop the sleep timer.
    fn now(&self, ctx: &egui::Context) -> f64 {
        let hidden = crate::win_tray::is_window_hidden()
            || ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if hidden {
            self.state.last_frame + self.last_ui_at.elapsed().as_secs_f64()
        } else {
            ctx.input(|i| i.time)
        }
    }

    fn send_requests(&mut self, reqs: Vec<UiRequest>) {
        let safe_queue = self.state.is_jam_safe_queue();
        for req in reqs {
            if matches!(&req, UiRequest::ToggleSaveTrack(id) if spite_core::is_local_uri(id)) {
                self.state
                    .set_error("Local files cannot be saved to Liked Songs.");
            } else if safe_queue {
                match filter_request_for_safe_jam(req) {
                    SafeJamAction::Forward(r) => self.bridge.send(r),
                    SafeJamAction::Rewrite { req: r, toast } => {
                        self.state.set_toast(toast);
                        self.bridge.send(r);
                    }
                    SafeJamAction::Block(toast) => self.state.set_toast(toast),
                }
            } else {
                self.bridge.send(req);
            }
        }
    }

    fn handle_keyboard_shortcuts(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        reqs: &mut Vec<UiRequest>,
    ) {
        // The next keys are recorded by Settings instead of running something.
        if self.state.shortcut_capture_target.is_some() {
            return;
        }
        if ctx.input(|i| i.modifiers.command_only() && i.key_pressed(egui::Key::Q)) {
            self.force_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.state.route == Route::Setup {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        let dialog_open = self.is_dialog_open();
        for (action, chord) in
            keybindings::effective_bindings(&self.state.app.settings.keybindings, false)
        {
            let Some(chord) = keybindings::ShortcutChord::parse(&chord) else {
                continue;
            };
            let works_everywhere = chord.has_command_modifier()
                && !matches!(
                    action.as_str(),
                    "play_pause" | "next_track" | "prev_track" | "like_current"
                );
            if (works_everywhere || !(typing || dialog_open)) && ctx.input(|i| chord.pressed(i)) {
                self.run_shortcut(ctx, &action, reqs);
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F))
            && !self.state.mini_player
            && !self.state.now_playing_open
        {
            self.state.page_filter_open = true;
            self.state.page_filter_focus = true;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma))
            && !self.state.mini_player
        {
            self.state.context_menu = None;
            self.state.command_palette_open = false;
            self.state.settings_overlay_open = !self.state.settings_overlay_open;
            if !self.state.settings_overlay_open {
                self.state.shortcut_capture_target = None;
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let mut handled = true;
            if self.state.context_menu.is_some() {
                self.state.context_menu = None;
            } else if self.state.eq_popover_open {
                self.state.eq_popover_open = false;
            } else if self.state.sleep_menu_open {
                self.state.sleep_menu_open = false;
            } else if self.state.command_palette_open {
                self.state.command_palette_open = false;
            } else if self.state.settings_overlay_open {
                self.state.settings_overlay_open = false;
                self.state.shortcut_capture_target = None;
            } else if self.state.page_filter_open {
                self.state.page_filter_open = false;
                self.state.page_filter_query.clear();
            } else if self.state.create_playlist_open
                || self.state.add_to_playlist_uri.is_some()
                || self.state.edit_playlist_open
                || self.state.create_folder_open
                || self.state.rename_folder_id.is_some()
                || self.state.import_folders_open
                || self.state.smart_playlist_modal_open
                || self.state.duplicate_modal_open
            {
                self.state.create_playlist_open = false;
                self.state.add_to_playlist_uri = None;
                self.state.duplicate_add_confirm = None;
                self.state.edit_playlist_open = false;
                self.state.create_folder_open = false;
                self.state.rename_folder_id = None;
                self.state.import_folders_open = false;
                self.state.smart_playlist_modal_open = false;
                self.state.duplicate_modal_open = false;
            } else if self.state.now_playing_open {
                self.state.now_playing_open = false;
            } else if self.state.mini_player {
                mini_player::toggle(ctx, &mut self.state);
            } else {
                handled = false;
            }
            if handled {
                ctx.input_mut(|i| {
                    let _ = i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
            }
        }

        // Unmodified shortcuts when not typing and no modal dialog is open
        if !typing && !dialog_open {
            if !self.state.mini_player
                && ctx.input(|i| i.modifiers.is_none() && i.key_pressed(egui::Key::L))
            {
                self.state.now_playing_open = !self.state.now_playing_open;
                if self.state.now_playing_open {
                    self.state.np_opened_at = now;
                }
            }
            if ctx.input(|i| {
                !i.modifiers.command
                    && !i.modifiers.ctrl
                    && !i.modifiers.alt
                    && i.key_pressed(egui::Key::M)
            }) {
                let vol = self.state.app.playback.volume;
                if vol > 0 {
                    self.state.volume_muted_restore = Some(vol);
                    reqs.push(UiRequest::SetVolume(0));
                } else {
                    let restore = self.state.volume_muted_restore.take().unwrap_or(75);
                    reqs.push(UiRequest::SetVolume(restore));
                }
            }
        }

        if !self.state.mini_player && !typing && !dialog_open && !self.state.now_playing_open {
            let nav_back = ctx.input(|i| {
                (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft))
                    || i.pointer.button_clicked(egui::PointerButton::Extra1)
            });
            let nav_fwd = ctx.input(|i| {
                (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight))
                    || i.pointer.button_clicked(egui::PointerButton::Extra2)
            });
            if nav_back {
                self.try_nav_back(now, reqs);
            } else if nav_fwd {
                self.try_nav_forward(now, reqs);
            }
        }
    }

    fn is_dialog_open(&self) -> bool {
        let state = &self.state;
        state.command_palette_open
            || state.settings_overlay_open
            || state.create_playlist_open
            || state.add_to_playlist_uri.is_some()
            || state.edit_playlist_open
            || state.create_folder_open
            || state.rename_folder_id.is_some()
            || state.import_folders_open
            || state.smart_playlist_modal_open
            || state.duplicate_modal_open
    }

    fn render_app_content(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        accent: Color32,
        reqs: &mut Vec<UiRequest>,
    ) {
        // Standalone pre-app onboarding stage: keep the main spitefy shell hidden until setup finishes.
        if self.state.route == Route::Setup {
            let screen = ctx.content_rect();
            now_playing::paint_page_backdrop(
                ui,
                screen,
                &self.state,
                &mut self.covers,
                &self.bg,
                accent,
            );
            Panel::top("setup_top_drag")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(38.0)
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    titlebar::drag_area_over_search(ui, rect, "setup_top_drag");
                });
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                #[allow(unused_mut)]
                let mut scroll_area = page_scroll(ui, &mut self.state, "setup_content_scroll");
                #[cfg(debug_assertions)]
                if let Some(y) = self.qa.scroll_y {
                    scroll_area = scroll_area.vertical_scroll_offset(y);
                }
                let scroll_out = scroll_area.show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(Margin {
                            left: 28,
                            right: 28,
                            top: 12,
                            bottom: 28,
                        })
                        .show(ui, |ui| {
                            setup::draw(
                                ui,
                                &mut self.state,
                                self.bridge.themes_dir(),
                                accent,
                                reqs,
                            );
                        });
                });
                // A card may have navigated while we drew the outgoing page.
                if !self.state.reset_page_scroll {
                    self.state.page_scrolled = scroll_out.state.clamped_offset().y;
                }
            });
            chrome::draw_toast(ctx, &mut self.state, accent, 18.0);
            titlebar::resize_edges(ctx);
            titlebar::window_buttons(ctx);
            return;
        }

        let show_shell = true;
        let floating_bar = player_bar::effective_floating(&self.state);
        let bar_h = player_bar::bar_height(floating_bar || self.state.now_playing_open);

        if self.state.mini_player {
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                mini_player::draw(
                    ui,
                    &mut self.state,
                    &mut self.covers,
                    &self.bg,
                    accent,
                    reqs,
                );
            });
            chrome::draw_toast(ctx, &mut self.state, accent, 8.0);
            titlebar::resize_edges(ctx);
            return;
        }

        if self.state.now_playing_open {
            // Unified Now Playing stage fills full window; floating player bar hovers over bottom
            let full_rect = ctx.content_rect();
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                now_playing::draw(
                    ui,
                    full_rect,
                    bar_h,
                    &mut self.state,
                    &mut self.covers,
                    &self.bg,
                    &mut self.karaoke_state,
                    accent,
                    reqs,
                );
            });

            let cap_rect = player_bar::floating_capsule_rect(full_rect);
            egui::Area::new(egui::Id::unique("np_floating_player_bar"))
                .order(egui::Order::Middle)
                .movable(false)
                .constrain(false)
                .fixed_pos(cap_rect.min)
                .show(ctx, |ui| {
                    ui.set_min_size(cap_rect.size());
                    ui.set_max_size(cap_rect.size());
                    player_bar::draw(ui, &mut self.state, &mut self.covers, accent, true, reqs);
                });
        } else {
            // Paint seamless full-window backdrop first behind transparent panels
            let screen = ctx.content_rect();
            now_playing::paint_page_backdrop(
                ui,
                screen,
                &self.state,
                &mut self.covers,
                &self.bg,
                accent,
            );

            // Top bar (custom titlebar drag strip + nav + search + status pills)
            Panel::top("top_bar")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(titlebar::HEIGHT)
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    if chrome::draw_top_bar(ui, &mut self.state, accent, reqs) {
                        self.sync_route_load(reqs);
                    }
                });

            // Docked bottom player bar (omitted when floating so sidebar/drawer/pages spill to full height)
            if show_shell && !floating_bar {
                Panel::bottom("player_bar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(bar_h)
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        player_bar::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            accent,
                            false,
                            reqs,
                        );
                    });
            }

            let bottom_pad = if show_shell && floating_bar {
                bar_h + 14.0
            } else {
                18.0
            };

            // Left collapsible/resizable navigation sidebar
            if show_shell {
                let anim_collapse = theme::anim_bool(
                    ctx,
                    "sidebar_collapse_anim",
                    self.state.sidebar_collapsed,
                    0.16,
                );
                let collapse_k = if self.state.sidebar_drag_width.is_some() {
                    if self.state.sidebar_collapsed {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    anim_collapse
                };
                let target_w = sidebar::target_width(&self.state);
                let width_secs = if self.state.sidebar_drag_width.is_some() {
                    0.0
                } else {
                    0.14
                };
                let animated_w = ctx.animate_value_with_time(
                    egui::Id::unique("sidebar_width_anim"),
                    target_w,
                    width_secs,
                );
                Panel::left("sidebar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(animated_w.clamp(64.0, 360.0))
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        sidebar::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            accent,
                            collapse_k,
                            reqs,
                        );
                    });
            }

            // Right drawer (Queue / Lyrics / Devices / History) — backdrop owned by drawer::draw
            if show_shell && self.state.drawer_open {
                Panel::right("right_drawer")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(drawer::DRAWER_W)
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        drawer::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            &mut self.karaoke_state,
                            accent,
                            bottom_pad,
                            reqs,
                        );
                    });
            }

            // Main scrollable viewport
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                if show_shell && self.state.route != Route::Setup {
                    chrome::draw_jam_connect_banner(ui, &mut self.state, accent, reqs);
                }
                #[allow(unused_mut)]
                let mut scroll_area = page_scroll(ui, &mut self.state, "main_content_scroll");
                #[cfg(debug_assertions)]
                if let Some(y) = self.qa.scroll_y {
                    scroll_area = scroll_area.vertical_scroll_offset(y);
                }
                let scroll_out = scroll_area.show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(Margin {
                            left: 22,
                            right: 22,
                            top: 6,
                            bottom: 18,
                        })
                        .show(ui, |ui| match &self.state.route.clone() {
                            Route::Setup => setup::draw(
                                ui,
                                &mut self.state,
                                self.bridge.themes_dir(),
                                accent,
                                reqs,
                            ),
                            Route::Home => {
                                home::draw(ui, &mut self.state, &mut self.covers, accent, reqs)
                            }
                            Route::Discover => {
                                discover::draw(ui, &mut self.state, &mut self.covers, accent, reqs)
                            }
                            Route::Search => {
                                search::draw(ui, &mut self.state, &mut self.covers, accent, reqs)
                            }
                            Route::Library => {
                                library::draw(ui, &mut self.state, &mut self.covers, accent, reqs)
                            }
                            Route::Stats => {
                                stats::draw(ui, &mut self.state, &mut self.covers, accent, reqs)
                            }
                            Route::ThemeStudio => theme_studio::draw(
                                ui,
                                &mut self.state,
                                self.bridge.themes_dir(),
                                accent,
                                reqs,
                            ),
                            Route::Playlist(id) => detail::draw_playlist(
                                ui,
                                id,
                                &mut self.state,
                                &mut self.covers,
                                accent,
                                reqs,
                            ),
                            Route::Album(id) => detail::draw_album(
                                ui,
                                id,
                                &mut self.state,
                                &mut self.covers,
                                accent,
                                reqs,
                            ),
                            Route::Artist(id) => detail::draw_artist(
                                ui,
                                id,
                                &mut self.state,
                                &mut self.covers,
                                accent,
                                reqs,
                            ),
                            Route::Mix(id) => detail::draw_mix(
                                ui,
                                id,
                                &mut self.state,
                                &mut self.covers,
                                accent,
                                reqs,
                            ),
                            Route::Settings => settings::draw(
                                ui,
                                &mut self.state,
                                &mut self.covers,
                                self.bridge.themes_dir(),
                                accent,
                                reqs,
                            ),
                        });
                    ui.add_space(bottom_pad);
                });
                // A card may have navigated while we drew the outgoing page.
                if !self.state.reset_page_scroll {
                    self.state.page_scrolled = scroll_out.state.clamped_offset().y;
                }
            });

            if show_shell && floating_bar {
                let cap_rect = player_bar::floating_capsule_rect(screen);
                egui::Area::new(egui::Id::unique("floating_player_bar"))
                    .order(egui::Order::Middle)
                    .movable(false)
                    .constrain(false)
                    .fixed_pos(cap_rect.min)
                    .show(ctx, |ui| {
                        ui.set_min_size(cap_rect.size());
                        ui.set_max_size(cap_rect.size());
                        player_bar::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            accent,
                            false,
                            reqs,
                        );
                    });
            }
        }

        self.draw_modals(ctx, accent, reqs);
        if let Some(ref drag) = self.state.track_drag {
            widgets::paint_track_drag_ghost(ctx, &drag.label, drag.tracks.len(), accent);
            if ctx.input(|i| i.pointer.any_released() || i.key_pressed(egui::Key::Escape)) {
                self.state.track_drag = None;
            }
        }
        // Rich overlays & context menus
        if !self.state.now_playing_open {
            overlays::draw_page_filter_bar(ctx, &mut self.state, accent);
        }
        context_menu::draw(ctx, &mut self.state, accent, reqs);
        overlays::draw_command_palette(ctx, &mut self.state, &mut self.covers, accent, reqs);
        overlays::draw_settings_overlay(
            ctx,
            &mut self.state,
            &mut self.covers,
            self.bridge.themes_dir(),
            accent,
            reqs,
        );

        // Floating glass update banner & toast banner
        chrome::draw_update_banner(ctx, &mut self.state, accent, bar_h, reqs);
        chrome::draw_toast(ctx, &mut self.state, accent, bar_h);

        // Window chrome (resize edges behind top-right curved notch & window buttons)
        titlebar::resize_edges(ctx);
        titlebar::window_buttons(ctx);
    }

    fn schedule_repaint(&self, ctx: &egui::Context, p: &preset::Preset) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let hidden_in_tray = crate::win_tray::is_window_hidden();
        if !minimized && !hidden_in_tray && !self.state.mini_player && !self.state.now_playing_open
        {
            let (_, _, is_playing) = self.state.playback_progress();
            let high_rate = self.bg.is_crossfading()
                || (self.state.drawer_open
                    && self.state.drawer_tab == DrawerTab::Lyrics
                    && is_playing);
            let animated_bg = p.app.page_bg == preset::PageBg::Same
                && self.state.app.settings.bg_speed > 0.0
                && p.background.speed > 0.0;
            if high_rate {
                ctx.request_repaint_after(Duration::from_millis(33));
            } else if animated_bg && is_playing {
                // Pause shader animation while paused/idle; throttle unfocused playback.
                let smooth = ctx.input(|i| i.focused);
                ctx.request_repaint_after(Duration::from_millis(if smooth { 33 } else { 120 }));
            } else if is_playing {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    fn try_nav_back(&mut self, now: f64, reqs: &mut Vec<UiRequest>) {
        if !self.state.mini_player
            && now - self.state.last_nav_action_secs >= 0.15
            && self.state.go_back()
        {
            self.state.last_nav_action_secs = now;
            self.sync_route_load(reqs);
        }
    }

    fn try_nav_forward(&mut self, now: f64, reqs: &mut Vec<UiRequest>) {
        if !self.state.mini_player
            && now - self.state.last_nav_action_secs >= 0.15
            && self.state.go_forward()
        {
            self.state.last_nav_action_secs = now;
            self.sync_route_load(reqs);
        }
    }

    fn tick_sleep_timer(&mut self, ctx: &egui::Context, now: f64, reqs: &mut Vec<UiRequest>) {
        if self.state.sleep_timer.after_current_track != self.state.sleep_end_of_track_synced {
            self.state.sleep_end_of_track_synced = self.state.sleep_timer.after_current_track;
            reqs.push(UiRequest::SetAutoplaySuppressed(
                self.state.sleep_end_of_track_synced,
            ));
        }
        if self.state.sleep_timer.after_current_track {
            let cur_uri = self
                .state
                .app
                .playback
                .current_track
                .as_ref()
                .map(|t| t.uri.clone());
            if self.state.sleep_timer.last_track_uri.is_none() {
                self.state.sleep_timer.last_generation = self.state.app.playback.generation;
                self.state.sleep_timer.last_track_uri = cur_uri;
            } else if self
                .state
                .sleep_timer
                .crossed_boundary(&cur_uri, self.state.app.playback.generation)
            {
                reqs.push(UiRequest::Pause);
                self.state.sleep_timer.clear();
                if self.state.sleep_end_of_track_synced {
                    self.state.sleep_end_of_track_synced = false;
                    reqs.push(UiRequest::SetAutoplaySuppressed(false));
                }
                self.state.set_toast("Sleep timer paused playback.");
            } else if self.state.app.playback.status == PlaybackStatus::Idle {
                self.state.sleep_timer.clear();
                if self.state.sleep_end_of_track_synced {
                    self.state.sleep_end_of_track_synced = false;
                    reqs.push(UiRequest::SetAutoplaySuppressed(false));
                }
            }
            return;
        }
        if let Some(end) = self.state.sleep_timer.end_time_secs {
            if now >= end {
                reqs.push(UiRequest::Pause);
                self.state.sleep_timer.clear();
                self.state.set_toast("Sleep timer paused playback.");
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }
}

impl eframe::App for SpiteApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if crate::win_backdrop::shows() {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            theme::bg().to_normalized_gamma_f32()
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        crate::win_hotkeys::unregister_all();
        crate::win_tray::remove();
        self.smtc = None;
        self.bg.destroy(gl);
    }

    /// Runs before every `ui`, and also while the window is minimized or hidden in the tray, when
    /// eframe skips `ui`. Media keys, hotkeys, tray and timers have to work then too.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = self.now(ctx);
        let mut reqs = Vec::new();
        self.drain_responses(&mut reqs);
        if !self.state.update_checked_startup {
            self.state.update_checked_startup = true;
            if !crate::single_instance::is_qa_env() {
                reqs.push(UiRequest::CheckForUpdates { force: false });
            }
        }
        if matches!(
            self.state.update_state,
            spite_core::UpdateState::ReadyToRestart { .. }
        ) {
            // The update is started on exit, so this must not end up in the tray.
            self.force_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.handle_close_request(ctx);
        self.sync_global_hotkeys();
        self.process_system_events(ctx, now, &mut reqs);
        self.send_requests(reqs);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let target_zoom = self.state.app.settings.ui_scale.clamp(0.85, 1.25);
        if (ctx.zoom_factor() - target_zoom).abs() > 0.01 {
            ctx.set_zoom_factor(target_zoom);
        }
        widgets::set_compact_rows(self.state.app.settings.compact_track_rows);
        self.covers.drain(&ctx);

        let now = ctx.input(|i| i.time);
        let dt = if self.state.last_frame > 0.0 {
            (now - self.state.last_frame).clamp(0.0, 0.1)
        } else {
            0.016
        };
        self.last_ui_at = Instant::now();
        self.state.last_frame = now;
        self.state.bg_time = (self.state.bg_time + dt) % 3600.0;
        self.state.layer_time = (self.state.layer_time + dt) % 3600.0;

        let mut reqs = Vec::new();
        #[cfg(debug_assertions)]
        {
            self.poll_qa(&ctx, &mut reqs);
            self.apply_qa_overrides();
        }
        self.sync_current_track(&ctx, &mut reqs);
        let (p, accent) = self.sync_theme_and_backdrop(&ctx);
        self.handle_keyboard_shortcuts(&ctx, now, &mut reqs);
        self.render_app_content(ui, &ctx, accent, &mut reqs);
        self.schedule_repaint(&ctx, p);
        self.send_requests(reqs);

        #[cfg(debug_assertions)]
        self.tick_qa_ack(&ctx);
        #[cfg(debug_assertions)]
        if self.qa.cmd_path.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SafeJamAction, filter_request_for_safe_jam};
    use crate::bridge::UiRequest;

    #[test]
    fn filter_request_for_safe_jam_rewrites_tracks_and_blocks_interrupts() {
        match filter_request_for_safe_jam(UiRequest::PlayUri("spotify:track:abc".into())) {
            SafeJamAction::Rewrite {
                req: UiRequest::AddToQueue(uri),
                ..
            } => assert_eq!(uri, "spotify:track:abc"),
            _ => panic!("expected Rewrite AddToQueue"),
        }

        assert!(matches!(
            filter_request_for_safe_jam(UiRequest::PlayUri("spotify:playlist:pl1".into())),
            SafeJamAction::Block(_)
        ));

        match filter_request_for_safe_jam(UiRequest::PlayTrackList {
            uris: vec!["spotify:track:t0".into(), "spotify:track:t1".into()],
            start_index: 1,
        }) {
            SafeJamAction::Rewrite {
                req: UiRequest::AddToQueue(uri),
                ..
            } => assert_eq!(uri, "spotify:track:t1"),
            _ => panic!("expected Rewrite AddToQueue"),
        }

        match filter_request_for_safe_jam(UiRequest::PlayContext {
            context_uri: "spotify:album:a1".into(),
            offset: None,
            fallback_track_uri: Some("spotify:track:fb".into()),
        }) {
            SafeJamAction::Rewrite {
                req: UiRequest::AddToQueue(uri),
                ..
            } => assert_eq!(uri, "spotify:track:fb"),
            _ => panic!("expected Rewrite AddToQueue"),
        }

        assert!(matches!(
            filter_request_for_safe_jam(UiRequest::PlayContext {
                context_uri: "spotify:album:a1".into(),
                offset: None,
                fallback_track_uri: None,
            }),
            SafeJamAction::Block(_)
        ));

        match filter_request_for_safe_jam(UiRequest::PlayContextWithFallback {
            context_uri: "spotify:album:a1".into(),
            offset: None,
            fallback_uris: vec!["spotify:track:f0".into()],
            start_index: 0,
        }) {
            SafeJamAction::Rewrite {
                req: UiRequest::AddToQueue(uri),
                ..
            } => assert_eq!(uri, "spotify:track:f0"),
            _ => panic!("expected Rewrite AddToQueue"),
        }

        for uri in ["spotify:track:q0", "local:file:C:/q0.mp3"] {
            let uris = vec![uri.to_owned()];
            assert!(matches!(
                filter_request_for_safe_jam(UiRequest::PlayQueueItem { index: 0, uris }),
                SafeJamAction::Block(_)
            ));
        }

        assert!(matches!(
            filter_request_for_safe_jam(UiRequest::Pause),
            SafeJamAction::Forward(UiRequest::Pause)
        ));
        assert!(matches!(
            filter_request_for_safe_jam(UiRequest::SetVolume(55)),
            SafeJamAction::Forward(UiRequest::SetVolume(55))
        ));
    }
}

#[cfg(test)]
mod alignment_tests;
