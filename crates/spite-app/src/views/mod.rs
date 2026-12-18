pub mod arrive;
pub mod context_menu;
pub mod detail;
pub mod discover;
pub mod drawer;
pub mod home;
pub mod karaoke;
pub mod library;
pub mod mini_player;
pub mod now_playing;
pub mod overlays;
pub mod player_bar;
pub mod search;
pub mod settings;
pub mod setup;
pub mod sidebar;
pub mod titlebar;
pub mod widgets;

use std::time::Duration;

use egui::{
    Align, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel, Rect, ScrollArea,
    Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use spite_core::{AppEvent, PlaybackStatus};
use spite_lyrics::providers::TrackQuery;

use crate::bridge::{Bridge, UiRequest, UiResponse, read_dotenv_client_id};
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader::{self, Background};
use crate::state::{DrawerTab, Route, UiState};
use crate::theme::{self, AccentSource, Appearance};
use karaoke::KaraokeState;

pub struct SpiteApp {
    bridge: Bridge,
    state: UiState,
    covers: CoverCache,
    bg: Background,
    karaoke_state: KaraokeState,
    last_preset_id: String,
    last_theme_light: Option<bool>,
    #[cfg(debug_assertions)]
    qa: QaDriver,
}

impl SpiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>, bg: Background) -> Result<Self, String> {
        let bridge = Bridge::new(cc.egui_ctx.clone())?;
        let covers = CoverCache::new(bridge.runtime_handle());
        let initial_app = bridge.initial_state();
        let dotenv_id = read_dotenv_client_id();
        let mut state = UiState::new(initial_app, dotenv_id);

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
            bridge.send(UiRequest::LoadHome);
            bridge.send(UiRequest::LoadLibrary);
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
            #[cfg(debug_assertions)]
            qa: QaDriver::from_env(),
        })
    }

    fn drain_responses(&mut self, reqs: &mut Vec<UiRequest>) {
        while let Some(resp) = self.bridge.try_recv() {
            match resp {
                UiResponse::StateChanged(next) => {
                    let was_connected = self.state.app.auth.connected;
                    self.state.app = *next;
                    if !was_connected && self.state.app.auth.connected {
                        self.state.set_toast("Signed in to Spotify.");
                        self.state.loading_home = true;
                        self.state.loading_library = true;
                        reqs.push(UiRequest::LoadHome);
                        reqs.push(UiRequest::LoadLibrary);
                        reqs.push(UiRequest::RefreshDevices);
                        if self.state.route == Route::Setup
                            && self.state.app.settings.setup_completed
                        {
                            self.state.navigate(Route::Home);
                        }
                    }
                }
                UiResponse::Event(ev) => match *ev {
                    AppEvent::TrackChanged(_)
                    | AppEvent::PlaybackUpdated(_)
                    | AppEvent::AuthUpdated(_)
                    | AppEvent::SoloistUpdated(_) => {}
                    AppEvent::Toast(msg) => self.state.set_toast(msg),
                    AppEvent::Error(err) => self.state.set_error(err),
                },
                UiResponse::AuthUrlOpened => {
                    self.state
                        .set_toast("Opened Spotify authorization page in your browser.");
                }
                UiResponse::HomeLoaded(dash) => {
                    self.state.home = dash;
                    self.state.home_loaded = true;
                    self.state.loading_home = false;
                }
                UiResponse::TopTracksLoaded(tracks) => {
                    self.state.home.top_tracks = tracks;
                }
                UiResponse::DiscoverLoaded(feed) => {
                    self.state.discover = feed;
                    self.state.discover_loaded = true;
                    self.state.loading_discover = false;
                }
                UiResponse::ArtistRadioLoaded(radio) => {
                    self.state.artist_radio = Some(radio);
                    self.state.loading_radio = false;
                }
                UiResponse::SearchLoaded(bundle) => {
                    self.state.search = bundle;
                    self.state.loading_search = false;
                }
                UiResponse::LibraryLoaded(lib) => {
                    for tr in &lib.saved_tracks {
                        if !tr.id.is_empty() {
                            self.state.saved_track_ids.insert(tr.id.clone());
                        }
                    }
                    self.state.library = lib;
                    self.state.library_loaded = true;
                    self.state.loading_library = false;
                }
                UiResponse::PlaylistLoaded(pl) => {
                    self.state.playlist_detail = Some(*pl);
                    self.state.loading_detail = false;
                }
                UiResponse::AlbumLoaded { album, saved } => {
                    self.state.album_detail = Some(*album);
                    self.state.album_saved = saved;
                    self.state.loading_detail = false;
                }
                UiResponse::ArtistLoaded(detail) => {
                    self.state.artist_detail = Some(*detail);
                    self.state.loading_detail = false;
                }
                UiResponse::QueueLoaded(q) => {
                    self.state.connect_queue = Some(*q);
                    self.state.loading_queue = false;
                }
                UiResponse::DevicesLoaded(devs) => {
                    self.state.app.devices = devs;
                }
                UiResponse::SavedTrackIdsChecked { ids, saved } => {
                    for (id, is_saved) in ids.into_iter().zip(saved) {
                        if is_saved {
                            self.state.saved_track_ids.insert(id);
                        } else {
                            self.state.saved_track_ids.remove(&id);
                        }
                    }
                }
                UiResponse::PlaylistMutated { playlist_id, msg } => {
                    self.state.set_toast(msg);
                    reqs.push(UiRequest::LoadLibrary);
                    if self
                        .state
                        .playlist_detail
                        .as_ref()
                        .is_some_and(|p| p.id == playlist_id)
                        || matches!(&self.state.route, Route::Playlist(id) if *id == playlist_id)
                    {
                        reqs.push(UiRequest::LoadPlaylist(playlist_id));
                    }
                }
                UiResponse::TrackSaveToggled { id, saved } => {
                    if saved {
                        self.state.saved_track_ids.insert(id);
                        self.state.set_toast("Saved track to Liked Songs.");
                    } else {
                        self.state.saved_track_ids.remove(&id);
                        self.state.set_toast("Removed track from Liked Songs.");
                    }
                }
                UiResponse::AlbumSaveToggled { id, saved } => {
                    if self.state.album_detail.as_ref().is_some_and(|a| a.id == id) {
                        self.state.album_saved = saved;
                    }
                    self.state.set_toast(if saved {
                        "Saved album to library."
                    } else {
                        "Removed album from library."
                    });
                }
                UiResponse::ArtistFollowToggled { id, following } => {
                    if let Some(ref mut det) = self.state.artist_detail
                        && det.artist.id == id
                    {
                        det.following = following;
                    }
                    self.state.set_toast(if following {
                        "Followed artist."
                    } else {
                        "Unfollowed artist."
                    });
                }
                UiResponse::LyricsLoaded { track_key, result } => {
                    self.state.loading_lyrics.remove(&track_key);
                    if self.state.lyrics_cache.len() > 64 {
                        self.state.lyrics_cache.clear();
                    }
                    self.state.lyrics_cache.insert(track_key, result);
                }
                UiResponse::Toast(msg) => self.state.set_toast(msg),
                UiResponse::Error(err) => {
                    self.state.loading_home = false;
                    self.state.loading_discover = false;
                    self.state.loading_radio = false;
                    self.state.loading_search = false;
                    self.state.loading_library = false;
                    self.state.loading_detail = false;
                    self.state.loading_queue = false;
                    self.state.set_error(err);
                }
            }
        }
    }

    fn sync_route_load(&mut self, reqs: &mut Vec<UiRequest>) {
        match &self.state.route {
            Route::Playlist(id) => {
                if self.state.playlist_detail.as_ref().is_none_or(|p| p.id != *id) {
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
                if self.state.artist_detail.as_ref().is_none_or(|a| a.artist.id != *id) {
                    self.state.loading_detail = true;
                    reqs.push(UiRequest::LoadArtist(id.clone()));
                }
            }
            Route::Home => {
                if !self.state.home_loaded && !self.state.loading_home {
                    self.state.loading_home = true;
                    reqs.push(UiRequest::LoadHome);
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
            }
            Route::Search | Route::Settings | Route::Setup => {}
        }
    }

    fn sync_current_track(&mut self, ctx: &egui::Context, reqs: &mut Vec<UiRequest>) {
        let Some(track) = self.state.app.playback.current_track.clone() else {
            if !self.state.last_backdrop_cover.is_empty() {
                self.bg.reset_idle();
                self.state.cover_accent = None;
                self.state.last_backdrop_cover.clear();
            }
            return;
        };

        if !track.cover_url.is_empty() && track.cover_url != self.state.last_backdrop_cover
            && let Some(art) = self.covers.ensure_processed(ctx, &track.cover_url)
        {
            self.bg.set_art(art);
            self.state.cover_accent = Some(art.accent);
            self.state.art_brightness = art.brightness;
            self.state.art_changed_secs = self.state.last_frame;
            self.state.last_backdrop_cover = track.cover_url.clone();
        }

        if !track.uri.is_empty()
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

    fn draw_modals(&mut self, ctx: &egui::Context, accent: Color32, reqs: &mut Vec<UiRequest>) {
        let app = &preset::active().app;
        let screen = ctx.content_rect();

        if self.state.create_playlist_open {
            let mut close = false;
            egui::Area::new(egui::Id::unique("create_playlist_scrim"))
                .order(egui::Order::Middle)
                .movable(false)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let resp = ui.allocate_rect(screen, egui::Sense::click());
                    ui.painter()
                        .rect_filled(screen, 0.0, Color32::from_black_alpha(135));
                    if resp.clicked() {
                        close = true;
                    }
                });

            let modal_w = (screen.width() - 48.0).clamp(320.0, 440.0);
            let last_h_id = egui::Id::unique("create_playlist_modal_h");
            let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(240.0));
            let modal_pos = pos2(
                screen.center().x - modal_w * 0.5,
                (screen.center().y - last_h * 0.5).max(screen.top() + 56.0),
            );

            let area_resp = egui::Area::new(egui::Id::unique("create_playlist_modal"))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(modal_pos)
                .show(ctx, |ui| {
                    let glass_rect = Rect::from_min_size(modal_pos, vec2(modal_w, last_h));
                    if let Some(glass) = app.glass.menu
                        && shader::glass_ready()
                    {
                        shader::frost(
                            ui.painter(),
                            glass_rect,
                            shader::Frost {
                                look: glass,
                                radius: f32::from(theme::menu_radius()),
                                opacity: 1.0,
                                fade: 0.0,
                            },
                        );
                    }

                    widgets::popover_frame(&ctx.global_style())
                        .inner_margin(Margin::same(18))
                        .show(ui, |ui| {
                            let body_w = (modal_w - 38.0).max(260.0);
                            ui.set_width(body_w);

                            widgets::row_centered(ui, 30.0, |ui| {
                                ui.label(fonts::rich_bold("Create Playlist", 17.5, theme::text()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                });
                            });

                            ui.add_space(8.0);
                            ui.painter().hline(
                                ui.available_rect_before_wrap().left()
                                    ..=ui.available_rect_before_wrap().right(),
                                ui.cursor().top(),
                                Stroke::new(1.0, theme::glass(0.08)),
                            );
                            ui.add_space(12.0);

                            let label_w = 84.0;
                            let input_w = (body_w - label_w - 10.0).max(160.0);
                            let mut submitted = false;

                            widgets::row_centered(ui, 36.0, |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.allocate_ui_with_layout(
                                    vec2(label_w, 34.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(fonts::rich_regular("Name", 13.0, theme::text_dim()));
                                    },
                                );
                                let r = widgets::text_input(
                                    ui,
                                    &mut self.state.new_playlist_name,
                                    input_w,
                                    "My New Playlist",
                                );
                                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    submitted = true;
                                }
                            });
                            ui.add_space(6.0);

                            widgets::row_centered(ui, 36.0, |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.allocate_ui_with_layout(
                                    vec2(label_w, 34.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(fonts::rich_regular(
                                            "Description",
                                            13.0,
                                            theme::text_dim(),
                                        ));
                                    },
                                );
                                let r = widgets::text_input(
                                    ui,
                                    &mut self.state.new_playlist_desc,
                                    input_w,
                                    "Optional description",
                                );
                                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    submitted = true;
                                }
                            });
                            ui.add_space(10.0);

                            widgets::row_centered(ui, 28.0, |ui| {
                                ui.add_space(label_w + 10.0);
                                widgets::toggle_switch(
                                    ui,
                                    &mut self.state.new_playlist_public,
                                    accent,
                                );
                                ui.add_space(6.0);
                                ui.label(fonts::rich_regular("Public playlist", 13.0, theme::text()));
                            });
                            ui.add_space(16.0);

                            widgets::row_centered(ui, 36.0, |ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if (widgets::primary_btn(ui, "Create", accent).clicked() || submitted)
                                        && !self.state.new_playlist_name.trim().is_empty()
                                    {
                                        let desc = (!self.state.new_playlist_desc.trim().is_empty())
                                            .then(|| self.state.new_playlist_desc.trim().to_owned());
                                        reqs.push(UiRequest::CreatePlaylist {
                                            name: self.state.new_playlist_name.trim().to_owned(),
                                            description: desc,
                                            public: self.state.new_playlist_public,
                                        });
                                        close = true;
                                    }
                                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                                        close = true;
                                    }
                                });
                            });
                        });
                });

            ctx.data_mut(|d| d.insert_temp(last_h_id, area_resp.response.rect.height().max(180.0)));
            if close {
                self.state.create_playlist_open = false;
            }
        }

        if let Some(track_uri) = self.state.add_to_playlist_uri.clone() {
            let mut close = false;
            egui::Area::new(egui::Id::unique("add_to_pl_scrim"))
                .order(egui::Order::Middle)
                .movable(false)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let resp = ui.allocate_rect(screen, egui::Sense::click());
                    ui.painter()
                        .rect_filled(screen, 0.0, Color32::from_black_alpha(135));
                    if resp.clicked() {
                        close = true;
                    }
                });

            let modal_w = (screen.width() - 48.0).clamp(320.0, 420.0);
            let last_h_id = egui::Id::unique("add_to_pl_modal_h");
            let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(320.0));
            let modal_pos = pos2(
                screen.center().x - modal_w * 0.5,
                (screen.center().y - last_h * 0.5).max(screen.top() + 56.0),
            );

            let area_resp = egui::Area::new(egui::Id::unique("add_to_pl_modal"))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(modal_pos)
                .show(ctx, |ui| {
                    let glass_rect = Rect::from_min_size(modal_pos, vec2(modal_w, last_h));
                    if let Some(glass) = app.glass.menu
                        && shader::glass_ready()
                    {
                        shader::frost(
                            ui.painter(),
                            glass_rect,
                            shader::Frost {
                                look: glass,
                                radius: f32::from(theme::menu_radius()),
                                opacity: 1.0,
                                fade: 0.0,
                            },
                        );
                    }

                    widgets::popover_frame(&ctx.global_style())
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            let body_w = (modal_w - 34.0).max(260.0);
                            ui.set_width(body_w);

                            widgets::row_centered(ui, 30.0, |ui| {
                                ui.label(fonts::rich_bold(
                                    "Add Track to Playlist",
                                    17.0,
                                    theme::text(),
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                });
                            });

                            ui.add_space(8.0);
                            ui.painter().hline(
                                ui.available_rect_before_wrap().left()
                                    ..=ui.available_rect_before_wrap().right(),
                                ui.cursor().top(),
                                Stroke::new(1.0, theme::glass(0.08)),
                            );
                            ui.add_space(10.0);

                            if !self.state.library_loaded && !self.state.loading_library {
                                self.state.loading_library = true;
                                reqs.push(UiRequest::LoadLibrary);
                            }
                            if self.state.library.playlists.is_empty() {
                                let msg = if self.state.loading_library || !self.state.library_loaded
                                {
                                    "Loading your playlists…"
                                } else {
                                    "No playlists yet."
                                };
                                ui.add_space(6.0);
                                ui.label(fonts::rich_regular(msg, 13.0, theme::text_dim()));
                                ui.add_space(6.0);
                            } else {
                                let playlists = self.state.library.playlists.clone();
                                ScrollArea::vertical()
                                    .id_salt("add_to_pl_scroll")
                                    .max_height(300.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        for pl in &playlists {
                                            let row_w = ui.available_width();
                                            let (rect, resp) = ui.allocate_exact_size(
                                                vec2(row_w, 46.0),
                                                egui::Sense::click(),
                                            );
                                            let hv = theme::anim_bool(
                                                ui.ctx(),
                                                resp.id.with("h"),
                                                resp.hovered(),
                                                0.10,
                                            );
                                            if ui.is_rect_visible(rect) {
                                                let p = ui.painter();
                                                if hv > 0.01 {
                                                    p.rect_filled(
                                                        rect,
                                                        CornerRadius::same(8),
                                                        theme::glass(0.10 * hv),
                                                    );
                                                }
                                                let cover_rect = Rect::from_min_size(
                                                    pos2(rect.left() + 8.0, rect.center().y - 16.0),
                                                    vec2(32.0, 32.0),
                                                );
                                                widgets::paint_cover(
                                                    ui,
                                                    &mut self.covers,
                                                    &pl.cover_url,
                                                    cover_rect,
                                                    5.0,
                                                    false,
                                                    hv,
                                                    0.0,
                                                    0.0,
                                                    Color32::WHITE,
                                                );
                                                let text_x = cover_rect.right() + 10.0;
                                                let text_w = (rect.right() - text_x - 30.0).max(60.0);
                                                let t_gal = widgets::truncate_to_width(
                                                    p,
                                                    &pl.name,
                                                    fonts::semibold(13.5),
                                                    theme::text(),
                                                    text_w,
                                                );
                                                let s_gal = widgets::truncate_to_width(
                                                    p,
                                                    &format!("{} tracks", pl.track_count),
                                                    fonts::regular(11.5),
                                                    theme::text_dim(),
                                                    text_w,
                                                );
                                                let total_h = t_gal.size().y + 2.0 + s_gal.size().y;
                                                let top_y = rect.center().y - total_h * 0.5;
                                                let t_h = t_gal.size().y;
                                                p.galley(pos2(text_x, top_y), t_gal, theme::text());
                                                p.galley(
                                                    pos2(text_x, top_y + t_h + 2.0),
                                                    s_gal,
                                                    theme::text_dim(),
                                                );
                                                if hv > 0.05 {
                                                    p.text(
                                                        pos2(rect.right() - 14.0, rect.center().y),
                                                        egui::Align2::CENTER_CENTER,
                                                        icon::PLUS.to_string(),
                                                        fonts::icon_font(14.0),
                                                        theme::accent_fg(accent),
                                                    );
                                                }
                                            }
                                            if resp.hovered() {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            }
                                            if resp.clicked() {
                                                reqs.push(UiRequest::AddToPlaylist {
                                                    playlist_id: pl.id.clone(),
                                                    track_uri: track_uri.clone(),
                                                });
                                                close = true;
                                            }
                                        }
                                    });
                            }

                            ui.add_space(10.0);
                            widgets::row_centered(ui, 34.0, |ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                                        close = true;
                                    }
                                });
                            });
                        });
                });

            ctx.data_mut(|d| d.insert_temp(last_h_id, area_resp.response.rect.height().max(180.0)));
            if close {
                self.state.add_to_playlist_uri = None;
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
        self.bg.destroy(gl);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.covers.drain(&ctx);

        let now = ctx.input(|i| i.time);
        let dt = if self.state.last_frame > 0.0 {
            (now - self.state.last_frame).clamp(0.0, 0.1)
        } else {
            0.016
        };
        self.state.last_frame = now;
        self.state.bg_time = (self.state.bg_time + dt) % 3600.0;
        self.state.layer_time = (self.state.layer_time + dt) % 3600.0;

        let mut reqs = Vec::new();
        self.drain_responses(&mut reqs);
        #[cfg(debug_assertions)]
        {
            self.poll_qa(&ctx, &mut reqs);
            self.apply_qa_overrides();
        }
        self.sync_current_track(&ctx, &mut reqs);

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
                titlebar::MediaAction::NavBack => {
                    if !self.state.mini_player && self.state.go_back() {
                        self.sync_route_load(&mut reqs);
                    }
                }
                titlebar::MediaAction::NavForward => {
                    if !self.state.mini_player && self.state.go_forward() {
                        self.sync_route_load(&mut reqs);
                    }
                }
            }
        }

        // Apply preset + Light/Dark mode + FileTheme + Accent resolution
        preset::set_active(&self.state.app.settings.theme_id);
        let p = preset::active();

        let file_theme = theme::file_theme(&self.bridge.themes_dir().join("theme.conf"));
        theme::set_file_theme(&ctx, file_theme);

        let user_light = theme::file_light().unwrap_or_else(|| {
            Appearance::from_key(&self.state.app.settings.appearance_mode).is_light(&ctx)
        });
        let stage_light = if self.state.now_playing_open {
            false
        } else {
            user_light
        };

        let preset_changed = self.last_preset_id != p.id;
        let mode_changed = self.last_theme_light != Some(stage_light);
        if mode_changed {
            theme::set_mode(&ctx, stage_light);
            self.last_theme_light = Some(stage_light);
        }
        if preset_changed || mode_changed {
            theme::apply_chrome(&ctx, p);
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
        titlebar::set_fullscreen(&ctx, is_fullscreen);
        titlebar::set_classic(&ctx, self.state.app.settings.classic_titlebar);
        titlebar::sync(&ctx, !self.state.now_playing_open);
        crate::win_backdrop::follow(
            crate::win_backdrop::shows() && !self.state.now_playing_open,
            stage_light,
        );

        // Global modifier shortcuts (always active)
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
            self.state.context_menu = None;
            self.state.settings_overlay_open = false;
            if self.state.mini_player {
                mini_player::toggle(&ctx, &mut self.state);
            }
            self.state.command_palette_open = !self.state.command_palette_open;
            if self.state.command_palette_open {
                self.state.command_palette_query.clear();
                self.state.command_palette_selected = 0;
                self.state.command_palette_focus = true;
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
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::M)) {
            mini_player::toggle(&ctx, &mut self.state);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.state.context_menu.is_some() {
                self.state.context_menu = None;
            } else if self.state.command_palette_open {
                self.state.command_palette_open = false;
            } else if self.state.settings_overlay_open {
                self.state.settings_overlay_open = false;
            } else if self.state.page_filter_open {
                self.state.page_filter_open = false;
                self.state.page_filter_query.clear();
            } else if self.state.create_playlist_open
                || self.state.add_to_playlist_uri.is_some()
                || self.state.edit_playlist_open
            {
                self.state.create_playlist_open = false;
                self.state.add_to_playlist_uri = None;
                self.state.edit_playlist_open = false;
            } else if self.state.now_playing_open {
                self.state.now_playing_open = false;
            } else if self.state.mini_player {
                mini_player::toggle(&ctx, &mut self.state);
            }
        }

        // Unmodified shortcuts when not typing and no modal dialog is open
        if !ctx.egui_wants_keyboard_input()
            && !self.state.command_palette_open
            && !self.state.settings_overlay_open
            && !self.state.create_playlist_open
            && self.state.add_to_playlist_uri.is_none()
            && !self.state.edit_playlist_open
        {
            if !self.state.mini_player && ctx.input(|i| i.key_pressed(egui::Key::L)) {
                self.state.now_playing_open = !self.state.now_playing_open;
                if self.state.now_playing_open {
                    self.state.np_opened_at = now;
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                if self.state.app.playback.status == PlaybackStatus::Playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowRight)) {
                reqs.push(UiRequest::Next);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowLeft)) {
                reqs.push(UiRequest::Prev);
            }
        }

        if !self.state.mini_player {
            let nav_back = ctx.input(|i| {
                (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft))
                    || i.pointer.button_clicked(egui::PointerButton::Extra1)
            });
            let nav_fwd = ctx.input(|i| {
                (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight))
                    || i.pointer.button_clicked(egui::PointerButton::Extra2)
            });
            if (nav_back && self.state.go_back()) || (nav_fwd && self.state.go_forward()) {
                self.sync_route_load(&mut reqs);
            }
        }

        let show_shell = self.state.route != Route::Setup || self.state.app.auth.connected;
        let floating_bar = player_bar::effective_floating(&self.state);
        let bar_h = player_bar::bar_height(floating_bar || self.state.now_playing_open);

        if self.state.mini_player {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    mini_player::draw(
                        ui,
                        &mut self.state,
                        &mut self.covers,
                        &self.bg,
                        accent,
                        &mut reqs,
                    );
                });
            draw_toast(&ctx, &mut self.state, accent, 8.0);
            titlebar::resize_edges(&ctx);
        } else if self.state.now_playing_open {
            // Leave room at bottom for unified player bar
            let full_rect = ctx.content_rect();
            let stage_rect = full_rect.with_max_y((full_rect.bottom() - bar_h).max(240.0));
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    now_playing::draw(
                        ui,
                        stage_rect,
                        &mut self.state,
                        &mut self.covers,
                        &self.bg,
                        &mut self.karaoke_state,
                        accent,
                        &mut reqs,
                    );
                });

            let bar_rect =
                Rect::from_min_max(pos2(full_rect.left(), stage_rect.bottom()), full_rect.max);
            let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar_rect));
            player_bar::draw(
                &mut bar_ui,
                &mut self.state,
                &mut self.covers,
                accent,
                true,
                &mut reqs,
            );
        } else {
            // Paint seamless full-window backdrop first behind transparent panels
            let screen = ctx.content_rect();
            now_playing::paint_page_backdrop(ui, screen, &self.state, &mut self.covers, &self.bg, accent);

            // Top bar (custom titlebar drag strip + nav + search + status pills)
            Panel::top("top_bar")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(titlebar::HEIGHT)
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    if draw_top_bar(ui, &mut self.state, accent, &mut reqs) {
                        self.sync_route_load(&mut reqs);
                    }
                });

            // Bottom player bar
            if show_shell {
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
                            &mut reqs,
                        );
                    });
            }

            // Left collapsible/resizable navigation sidebar
            if show_shell {
                let collapse_k = theme::anim_bool(
                    &ctx,
                    "sidebar_collapse_anim",
                    self.state.sidebar_collapsed,
                    0.16,
                );
                let target_w = sidebar::target_width(&self.state);
                let animated_w = ctx.animate_value_with_time(
                    egui::Id::unique("sidebar_width_anim"),
                    target_w,
                    0.14,
                );
                Panel::left("sidebar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(animated_w.clamp(60.0, 360.0))
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        sidebar::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            accent,
                            collapse_k,
                            &mut reqs,
                        );
                    });
            }

            // Right drawer (Queue / Lyrics / Devices)
            if show_shell && self.state.drawer_open {
                let glass_fill = if p.app.glass.menu.is_some() && shader::glass_ready() {
                    theme::panel(0.76)
                } else {
                    theme::surface_fill()
                };
                Panel::right("right_drawer")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(drawer::DRAWER_W)
                    .frame(
                        Frame::NONE
                            .fill(glass_fill)
                            .stroke(Stroke::new(1.0, theme::glass(0.08))),
                    )
                    .show(ui, |ui| {
                        drawer::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            &mut self.karaoke_state,
                            accent,
                            &mut reqs,
                        );
                    });
            }

            // Main scrollable viewport
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let scroll_out = ScrollArea::vertical()
                        .id_salt("main_content_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Frame::NONE
                                .inner_margin(Margin {
                                    left: 26,
                                    right: 26,
                                    top: 10,
                                    bottom: 24,
                                })
                                .show(ui, |ui| match &self.state.route.clone() {
                                    Route::Setup => setup::draw(
                                        ui,
                                        &mut self.state,
                                        self.bridge.themes_dir(),
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Home => home::draw(
                                        ui,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Discover => discover::draw(
                                        ui,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Search => search::draw(
                                        ui,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Library => library::draw(
                                        ui,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Playlist(id) => detail::draw_playlist(
                                        ui,
                                        id,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Album(id) => detail::draw_album(
                                        ui,
                                        id,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Artist(id) => detail::draw_artist(
                                        ui,
                                        id,
                                        &mut self.state,
                                        &mut self.covers,
                                        accent,
                                        &mut reqs,
                                    ),
                                    Route::Settings => settings::draw(
                                        ui,
                                        &mut self.state,
                                        &mut self.covers,
                                        self.bridge.themes_dir(),
                                        accent,
                                        &mut reqs,
                                    ),
                                });
                            ui.add_space(28.0);
                        });
                    self.state.page_scrolled = scroll_out.state.clamped_offset().y;
                });
        }

        if !self.state.mini_player {
            self.draw_modals(&ctx, accent, &mut reqs);
            // Rich overlays & context menus
            if !self.state.now_playing_open {
                overlays::draw_page_filter_bar(&ctx, &mut self.state, accent);
            }
            context_menu::draw(&ctx, &mut self.state, accent, &mut reqs);
            overlays::draw_command_palette(&ctx, &mut self.state, &mut self.covers, accent, &mut reqs);
            overlays::draw_settings_overlay(
                &ctx,
                &mut self.state,
                &mut self.covers,
                self.bridge.themes_dir(),
                accent,
                &mut reqs,
            );

            // Floating glass toast banner
            draw_toast(&ctx, &mut self.state, accent, bar_h);

            // Window chrome (resize edges behind top-right curved notch & window buttons)
            titlebar::resize_edges(&ctx);
            titlebar::window_buttons(&ctx);
        } else {
            // Even when modals/drawers aren't drawn on mini player, titlebar handled above
        }

        if !self.state.mini_player && !self.state.now_playing_open {
            let (_, _, is_playing) = self.state.playback_progress();
            let high_rate = self.bg.is_crossfading()
                || (self.state.drawer_open
                    && self.state.drawer_tab == DrawerTab::Lyrics
                    && is_playing)
                || (p.app.page_bg == preset::PageBg::Same
                    && self.state.app.settings.bg_speed > 0.0
                    && p.background.speed > 0.0);
            if high_rate {
                ctx.request_repaint_after(Duration::from_millis(33));
            } else if is_playing {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        for req in reqs {
            self.bridge.send(req);
        }
        #[cfg(debug_assertions)]
        self.tick_qa_ack(&ctx);
        #[cfg(debug_assertions)]
        if self.qa.cmd_path.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

#[cfg(debug_assertions)]
struct QaDriver {
    cmd_path: Option<std::path::PathBuf>,
    ack_path: Option<std::path::PathBuf>,
    last_seq: u64,
    pending_ack: Option<u64>,
    settle_frames: u8,
    theme_override: Option<String>,
    appearance_override: Option<String>,
    bar_mode_override: Option<String>,
    seed_demo_active: bool,
}

#[cfg(debug_assertions)]
impl QaDriver {
    fn from_env() -> Self {
        Self {
            cmd_path: std::env::var_os("SPITE_QA_CMD_FILE").map(std::path::PathBuf::from),
            ack_path: std::env::var_os("SPITE_QA_ACK_FILE").map(std::path::PathBuf::from),
            last_seq: 0,
            pending_ack: None,
            settle_frames: 0,
            theme_override: None,
            appearance_override: None,
            bar_mode_override: None,
            seed_demo_active: false,
        }
    }
}

#[cfg(debug_assertions)]
impl SpiteApp {
    fn poll_qa(&mut self, ctx: &egui::Context, reqs: &mut Vec<UiRequest>) {
        let Some(cmd_path) = self.qa.cmd_path.as_ref() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(cmd_path) else {
            return;
        };
        let trimmed = raw.trim();
        let Some((seq_str, cmds)) = trimmed.split_once('|') else {
            return;
        };
        let Ok(seq) = seq_str.trim().parse::<u64>() else {
            return;
        };
        if seq == 0 || seq == self.qa.last_seq {
            return;
        }
        self.qa.last_seq = seq;

        for token in cmds.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            match token {
                "close" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                "seed_demo" => {
                    self.qa.seed_demo_active = true;
                }
                _ if token.starts_with("route:") => {
                    let arg = &token["route:".len()..];
                    self.state.create_playlist_open = false;
                    self.state.add_to_playlist_uri = None;
                    self.state.settings_overlay_open = false;
                    self.state.command_palette_open = false;
                    self.state.context_menu = None;
                    match arg {
                        "home" => self.state.navigate(Route::Home),
                        "discover" => self.state.navigate(Route::Discover),
                        "library" => self.state.navigate(Route::Library),
                        "search" => self.state.navigate(Route::Search),
                        "settings" => self.state.navigate(Route::Settings),
                        "setup" => self.state.navigate(Route::Setup),
                        "first_playlist" => {
                            if let Some(pl) = self.state.library.playlists.first().cloned() {
                                self.state.loading_detail = true;
                                self.state.navigate(Route::Playlist(pl.id));
                            }
                        }
                        _ => {}
                    }
                    self.sync_route_load(reqs);
                }
                _ if token.starts_with("edit_playlist:") => {
                    let on = &token["edit_playlist:".len()..] == "on";
                    if on {
                        if let Some(ref pl) = self.state.playlist_detail {
                            self.state.edit_playlist_name = pl.name.clone();
                            self.state.edit_playlist_desc = pl.description.clone().unwrap_or_default();
                            self.state.edit_playlist_public = pl.public.unwrap_or(false);
                        } else if let Some(pl) = self.state.library.playlists.first() {
                            self.state.edit_playlist_name = pl.name.clone();
                            self.state.edit_playlist_desc = pl.description.clone();
                            self.state.edit_playlist_public = pl.public;
                        }
                    }
                    self.state.edit_playlist_open = on;
                }
                _ if token.starts_with("library_tab:") => {
                    use crate::state::LibraryTab;
                    self.state.library_tab = match &token["library_tab:".len()..] {
                        "playlists" => LibraryTab::Playlists,
                        "liked" => LibraryTab::SavedTracks,
                        "albums" => LibraryTab::SavedAlbums,
                        "artists" => LibraryTab::FollowedArtists,
                        _ => self.state.library_tab,
                    };
                }
                _ if token.starts_with("settings_tab:") => {
                    use crate::state::SettingsCategory;
                    self.state.settings_tab = match &token["settings_tab:".len()..] {
                        "appearance" => SettingsCategory::Appearance,
                        "playback" => SettingsCategory::Playback,
                        "window" => SettingsCategory::Window,
                        "spotify" => SettingsCategory::Spotify,
                        "discovery" => SettingsCategory::Discovery,
                        "data" => SettingsCategory::Data,
                        _ => self.state.settings_tab,
                    };
                }
                _ if token.starts_with("modal:") => {
                    let arg = &token["modal:".len()..];
                    self.state.create_playlist_open = false;
                    self.state.add_to_playlist_uri = None;
                    self.state.settings_overlay_open = false;
                    self.state.command_palette_open = false;
                    self.state.context_menu = None;
                    match arg {
                        "create_playlist" => self.state.create_playlist_open = true,
                        "add_to_playlist" => {
                            if self.state.library.playlists.is_empty() {
                                self.qa_seed_demo();
                            }
                            self.state.add_to_playlist_uri =
                                Some("spotify:track:qa_demo_track".to_owned());
                        }
                        "quick_settings" => {
                            self.state.settings_tab = crate::state::SettingsCategory::Appearance;
                            self.state.settings_overlay_open = true;
                        }
                        "command_palette" => {
                            self.state.command_palette_query.clear();
                            self.state.command_palette_selected = 0;
                            self.state.command_palette_open = true;
                        }
                        _ => {}
                    }
                }
                _ if token.starts_with("drawer:") => match &token["drawer:".len()..] {
                    "devices" => {
                        self.state.drawer_tab = DrawerTab::Devices;
                        self.state.drawer_open = true;
                    }
                    "lyrics" => {
                        self.state.drawer_tab = DrawerTab::Lyrics;
                        self.state.drawer_open = true;
                    }
                    "queue" => {
                        self.state.drawer_tab = DrawerTab::Queue;
                        self.state.drawer_open = true;
                    }
                    "none" => {
                        self.state.drawer_open = false;
                    }
                    _ => {}
                },
                _ if token.starts_with("now_playing:") => {
                    self.state.now_playing_open = &token["now_playing:".len()..] == "on";
                    if self.state.now_playing_open {
                        self.state.np_opened_at = self.state.last_frame;
                    }
                }
                _ if token.starts_with("now_playing_tab:") => {
                    use crate::state::NowPlayingTab;
                    self.state.now_playing_tab = match &token["now_playing_tab:".len()..] {
                        "lyrics" => NowPlayingTab::Lyrics,
                        "art" => NowPlayingTab::Art,
                        "queue" => NowPlayingTab::Queue,
                        _ => self.state.now_playing_tab,
                    };
                }
                _ if token.starts_with("mini:") => {
                    let target = &token["mini:".len()..] == "on";
                    if self.state.mini_player != target {
                        mini_player::toggle(ctx, &mut self.state);
                    }
                }
                _ if token.starts_with("theme:") => {
                    let id = token["theme:".len()..].to_owned();
                    self.qa.theme_override = Some(id);
                }
                _ if token.starts_with("appearance:") => {
                    let mode = token["appearance:".len()..].to_owned();
                    self.qa.appearance_override = Some(mode);
                }
                _ if token.starts_with("bar_mode:") => {
                    let mode = token["bar_mode:".len()..].to_owned();
                    self.qa.bar_mode_override = Some(mode);
                }
                _ => {}
            }
        }

        self.qa.pending_ack = Some(seq);
        self.qa.settle_frames = 3;
        ctx.request_repaint();
    }

    fn apply_qa_overrides(&mut self) {
        if let Some(ref id) = self.qa.theme_override {
            self.state.app.settings.theme_id = id.clone();
            preset::set_active(id);
        }
        if let Some(ref mode) = self.qa.appearance_override {
            self.state.app.settings.appearance_mode = mode.clone();
        }
        if let Some(ref mode) = self.qa.bar_mode_override {
            self.state.app.settings.player_bar_mode = mode.clone();
        }
        if self.qa.seed_demo_active {
            self.qa_seed_demo();
        }
    }

    fn tick_qa_ack(&mut self, ctx: &egui::Context) {
        let Some(seq) = self.qa.pending_ack else {
            return;
        };
        if self.qa.settle_frames > 0 {
            self.qa.settle_frames -= 1;
            ctx.request_repaint();
            return;
        }
        if let Some(ack_path) = self.qa.ack_path.as_ref() {
            let _ = std::fs::write(ack_path, seq.to_string());
        }
        self.qa.pending_ack = None;
    }

    fn qa_seed_demo(&mut self) {
        use spite_core::{PlaylistSummary, TrackRef, TrackSource};
        use spite_lyrics::{LyricLine, Lyrics, LyricsProvider, SyncKind};

        if self.state.app.playback.current_track.is_none() {
            let demo_uri = "spotify:track:2EqlS6tkEnglzr7tkKAAYD".to_owned();
            self.state.app.playback.current_track = Some(TrackRef {
                id: "2EqlS6tkEnglzr7tkKAAYD".into(),
                uri: demo_uri.clone(),
                name: "Pet Cheetah".into(),
                artists: vec!["Twenty One Pilots".into()],
                artist_ids: vec!["3YQKmKGau1PzlVlkL1iodx".into()],
                album_id: "621cXqrTSSJi1WqDMSLmbL".into(),
                album_name: "Trench".into(),
                cover_url: String::new(),
                duration_ms: 198_000,
                explicit: false,
                source: TrackSource::Spotify,
            });
            self.state.app.playback.position.position_ms = 128_000;
            self.state.app.playback.position.speed = 0.0;
            self.state.app.playback.status = PlaybackStatus::Paused;
            self.state.lyrics_cache.entry(demo_uri).or_insert_with(|| {
                Ok(Some(Lyrics {
                    provider: LyricsProvider::Lrclib,
                    sync_kind: SyncKind::Line,
                    offset_ms: 0,
                    lines: vec![
                        LyricLine {
                            start_ms: 105_000,
                            end_ms: 120_000,
                            text: "I am on an island, no one to confide".into(),
                            words: Vec::new(),
                            agent: None,
                        },
                        LyricLine {
                            start_ms: 120_000,
                            end_ms: 135_000,
                            text: "Eight days straight, eight hours each and not one line".into(),
                            words: Vec::new(),
                            agent: None,
                        },
                        LyricLine {
                            start_ms: 135_000,
                            end_ms: 152_000,
                            text: "I can feel pressure start to possess my mind".into(),
                            words: Vec::new(),
                            agent: None,
                        },
                        LyricLine {
                            start_ms: 152_000,
                            end_ms: 170_000,
                            text: "So I'll take this beat I should delete to exercise".into(),
                            words: Vec::new(),
                            agent: None,
                        },
                    ],
                }))
            });
        }
        if self.state.library.playlists.is_empty() {
            self.state.library.playlists = vec![
                PlaylistSummary {
                    id: "qa-pl-1".into(),
                    uri: "spotify:playlist:qa-pl-1".into(),
                    name: "Late Night Drive".into(),
                    description: "Atmospheric synth & alt-rock".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 24,
                    cover_url: String::new(),
                    public: false,
                },
                PlaylistSummary {
                    id: "qa-pl-2".into(),
                    uri: "spotify:playlist:qa-pl-2".into(),
                    name: "Deep Focus".into(),
                    description: "Instrumental flow".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 42,
                    cover_url: String::new(),
                    public: true,
                },
                PlaylistSummary {
                    id: "qa-pl-3".into(),
                    uri: "spotify:playlist:qa-pl-3".into(),
                    name: "Weekend Favorites".into(),
                    description: "".into(),
                    owner_name: "You".into(),
                    snapshot_id: "1".into(),
                    track_count: 18,
                    cover_url: String::new(),
                    public: false,
                },
            ];
            self.state.library_loaded = true;
            self.state.loading_library = false;
        }
    }
}

fn draw_top_bar(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) -> bool {
    let mut route_changed = false;
    let rect = ui.available_rect_before_wrap();
    let app = &preset::active().app;

    if state.page_scrolled > 2.0 {
        if let Some(glass) = app.glass.top_bar
            && shader::glass_ready()
        {
            shader::frost(
                ui.painter(),
                rect,
                shader::Frost {
                    look: glass,
                    radius: 0.0,
                    opacity: 1.0,
                    fade: 0.0,
                },
            );
        } else {
            ui.painter().rect_filled(rect, 0.0, theme::panel(0.72));
        }
    }

    titlebar::drag_area_over_search(ui, rect, "top_bar_drag");

    let r_gap = titlebar::right_gap(ui.ctx(), rect, 4.0);
    Frame::NONE
        .inner_margin(Margin {
            left: 12,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            widgets::row_centered(ui, 38.0, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Distinct sidebar rail vector icon button (never looks like '<' Back button)
                let (sb_rect, sb_resp) = ui.allocate_exact_size(vec2(32.0, 30.0), egui::Sense::click());
                let sb_hv = theme::anim_bool(ui.ctx(), sb_resp.id.with("h"), sb_resp.hovered(), 0.1);
                if ui.is_rect_visible(sb_rect) {
                    let p = ui.painter();
                    if sb_hv > 0.01 {
                        p.circle_filled(
                            sb_rect.center(),
                            15.0,
                            theme::glass(0.11 * sb_hv * theme::hover_k()),
                        );
                    }
                    let stroke_col = theme::lerp_color(theme::text_dim(), theme::text(), sb_hv);
                    let icon_r = egui::Rect::from_center_size(sb_rect.center(), vec2(15.0, 12.0));
                    p.rect_stroke(icon_r, CornerRadius::same(3), Stroke::new(1.3, stroke_col), StrokeKind::Inside);
                    if !state.sidebar_collapsed {
                        p.rect_filled(
                            egui::Rect::from_min_max(icon_r.min + vec2(2.0, 2.0), pos2(icon_r.left() + 5.0, icon_r.bottom() - 2.0)),
                            CornerRadius::same(1),
                            theme::with_alpha(stroke_col, 0.75),
                        );
                    }
                    p.vline(
                        icon_r.left() + 5.5,
                        icon_r.top() + 1.5..=icon_r.bottom() - 1.5,
                        Stroke::new(1.2, stroke_col),
                    );
                }
                if sb_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if sb_resp
                    .on_hover_text(if state.sidebar_collapsed {
                        "Expand sidebar"
                    } else {
                        "Collapse sidebar"
                    })
                    .clicked()
                {
                    state.sidebar_collapsed = !state.sidebar_collapsed;
                    state.app.settings.sidebar_collapsed = state.sidebar_collapsed;
                    reqs.push(UiRequest::SetSidebarCollapsed(state.sidebar_collapsed));
                }

                let back_en = !state.back_stack.is_empty();
                let fwd_en = !state.forward_stack.is_empty();
                ui.add_enabled_ui(back_en, |ui| {
                    if widgets::ghost_icon_btn(ui, icon::CHEVRON_LEFT, 16.0, 30.0, "Back (Alt+Left)").clicked()
                        && state.go_back()
                    {
                        route_changed = true;
                    }
                });
                ui.add_enabled_ui(fwd_en, |ui| {
                    if widgets::ghost_icon_btn(ui, icon::CHEVRON_RIGHT, 16.0, 30.0, "Forward (Alt+Right)")
                        .clicked()
                        && state.go_forward()
                    {
                        route_changed = true;
                    }
                });

                // Search pill sized to guarantee zero collision with right-side status pills & window buttons
                let sl = &app.search_look;
                let loading_any = state.loading_home
                    || state.loading_discover
                    || state.loading_library
                    || state.loading_search
                    || state.loading_detail;
                let right_reserve = r_gap + 170.0 + if state.app.soloist.state == spite_soloist::SoloistState::Ready { 64.0 } else { 0.0 } + if loading_any { 28.0 } else { 0.0 };
                let avail_for_search = (rect.right() - right_reserve - ui.cursor().left() - 16.0).max(150.0);
                let max_search_w = sl.max_px.clamp(240.0, 460.0);
                let search_w = if state.app.settings.centered_search {
                    (rect.width() * 0.34).clamp(200.0, max_search_w).min(avail_for_search)
                } else {
                    (rect.width() * 0.28).clamp(180.0, 340.0).min(avail_for_search)
                };
                if state.app.settings.centered_search {
                    let ideal_pad = (rect.center().x - search_w * 0.5 - ui.cursor().left()).max(8.0);
                    let max_pad = (avail_for_search - search_w).max(0.0);
                    ui.add_space(ideal_pad.min(max_pad));
                } else {
                    ui.add_space(8.0);
                }

                let search_rect = draw_search_pill(ui, state, search_w, sl, accent, reqs);
                titlebar::set_search_box(ui.ctx(), search_rect);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().interact_size.y = 38.0;
                    if r_gap > 0.0 {
                        ui.add_space(r_gap);
                    }
                    if widgets::ghost_icon_btn(
                        ui,
                        icon::SETTINGS,
                        15.0,
                        28.0,
                        "Quick Settings (Ctrl+,)",
                    )
                    .clicked()
                    {
                        state.context_menu = None;
                        state.command_palette_open = false;
                        state.settings_overlay_open = !state.settings_overlay_open;
                    }
                    if state.app.auth.connected {
                        let user = state
                            .app
                            .auth
                            .display_name
                            .as_deref()
                            .or(state.app.auth.user_id.as_deref())
                            .unwrap_or("Connected");
                        theme::status_pill(ui, &widgets::ellipsis(user, 18), accent);
                    } else {
                        theme::status_pill(ui, "Signed Out", Color32::from_rgb(235, 100, 100));
                    }
                    if state.app.soloist.state == spite_soloist::SoloistState::Ready {
                        theme::status_pill(ui, "Soloist", accent);
                    }
                    if loading_any {
                        let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
                        widgets::paint_loader(ui, r.center(), 7.0, accent);
                    }
                });
            });
        });
    route_changed
}

fn draw_search_pill(
    ui: &mut Ui,
    state: &mut UiState,
    width: f32,
    sl: &preset::SearchLook,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) -> Rect {
    let h = sl.height.clamp(34.0, 38.0);
    let r = CornerRadius::same(preset::active().app.search_radius.clamp(6.0, 24.0) as u8);
    let fill = if !sl.color.is_empty() && !theme::light() {
        preset::paint(&sl.color, accent)
    } else {
        theme::glass(preset::active().app.search_alpha.max(0.08))
    };

    let (box_rect, _) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
    ui.painter().rect_filled(box_rect, r, fill);
    if preset::active().app.search_border > 0.0 {
        ui.painter().rect_stroke(
            box_rect,
            r,
            Stroke::new(1.0, theme::glass(preset::active().app.search_border)),
            StrokeKind::Inside,
        );
    }

    let inner_rect = box_rect.shrink2(vec2(10.0, 4.0));
    let mut inner_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    inner_ui.set_clip_rect(ui.clip_rect().intersect(box_rect));
    inner_ui.spacing_mut().item_spacing.x = 6.0;
    inner_ui.label(
        egui::RichText::new(icon::SEARCH.to_string())
            .font(fonts::icon_font(14.5))
            .color(if sl.accent_icon {
                theme::accent_fg(accent)
            } else {
                theme::text_dim()
            }),
    );

    let clear_reserve = if !state.title_search_input.is_empty() { 28.0 } else { 0.0 };
    let input_w = (inner_rect.width() - 22.0 - clear_reserve).max(60.0);
    let resp = inner_ui.add_sized(
        vec2(input_w, 24.0),
        TextEdit::singleline(&mut state.title_search_input)
            .frame(Frame::NONE)
            .hint_text("Search Spotify (Ctrl+K)")
            .font(fonts::regular(13.5)),
    );

    if state.focus_search_box {
        resp.request_focus();
        state.focus_search_box = false;
    }

    let enter_pressed = resp.lost_focus() && inner_ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter_pressed && !state.title_search_input.trim().is_empty() {
        state.search_input = state.title_search_input.trim().to_owned();
        state.loading_search = true;
        state.navigate(Route::Search);
        reqs.push(UiRequest::Search(state.search_input.clone()));
    }

    if !state.title_search_input.is_empty()
        && widgets::ghost_icon_btn(&mut inner_ui, icon::X, 13.0, 22.0, "Clear").clicked()
    {
        state.title_search_input.clear();
    }

    box_rect
}

fn draw_toast(ctx: &egui::Context, state: &mut UiState, accent: Color32, bar_h: f32) {
    let Some((is_err, msg, created_at)) = state.toast.clone() else {
        return;
    };
    let tl = &preset::active().app.toast_look;
    let ttl = f64::from(tl.secs.clamp(2.0, 8.0));
    let elapsed = state.last_frame - created_at;
    if elapsed >= ttl {
        state.toast = None;
        return;
    }
    if elapsed < 0.2 || elapsed > ttl - 0.35 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64((ttl - 0.35 - elapsed).max(0.05)));
    }

    let alpha = if elapsed < 0.2 {
        (elapsed / 0.2) as f32
    } else if elapsed > ttl - 0.35 {
        ((ttl - elapsed) / 0.35) as f32
    } else {
        1.0
    }
    .clamp(0.0, 1.0);

    let screen = ctx.content_rect();
    let y = screen.bottom() - bar_h - 46.0;
    let fill = if is_err {
        Color32::from_rgb(185, 52, 58)
    } else if !tl.color.is_empty() {
        preset::paint(&tl.color, accent)
    } else {
        theme::menu_fill_solid()
    };

    egui::Area::new(egui::Id::unique("spite_toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -(bar_h + 18.0)))
        .show(ctx, |ui| {
            let _ = y;
            Frame::NONE
                .fill(theme::with_alpha(fill, tl.alpha * alpha))
                .stroke(Stroke::new(1.0, theme::glass(0.14 * alpha)))
                .corner_radius(CornerRadius::same(tl.radius.clamp(6.0, 24.0) as u8))
                .inner_margin(Margin::symmetric(16, 9))
                .show(ui, |ui| {
                    let fg = if is_err {
                        Color32::WHITE
                    } else if !tl.text_color.is_empty() {
                        preset::paint(&tl.text_color, accent)
                    } else {
                        theme::text()
                    };
                    ui.label(fonts::rich_semibold(msg, 13.0, fg.gamma_multiply(alpha)));
                });
        });
}
