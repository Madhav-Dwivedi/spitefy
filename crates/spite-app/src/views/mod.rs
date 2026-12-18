pub mod detail;
pub mod discover;
pub mod drawer;
pub mod home;
pub mod karaoke;
pub mod library;
pub mod now_playing;
pub mod player_bar;
pub mod search;
pub mod settings;
pub mod setup;
pub mod sidebar;
pub mod titlebar;

use std::time::{Duration, Instant};

use egui::{CentralPanel, Color32, Frame, Margin, Panel, Stroke};
use spite_core::{AppEvent, PlaybackStatus};
use spite_lyrics::providers::TrackQuery;

use crate::backdrop::{BackdropParams, BackdropRenderer, BackdropStyle};
use crate::bridge::{Bridge, UiRequest, UiResponse, read_dotenv_client_id};
use crate::controls;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{NowPlayingTab, Route, UiState};
use crate::theme::{self, ThemePreset, ThemeTokens, apply_theme, resolve_preset};
use karaoke::KaraokeState;

pub struct SpiteApp {
    bridge: Bridge,
    state: UiState,
    covers: CoverCache,
    backdrop: BackdropRenderer,
    presets: Vec<ThemePreset>,
    karaoke_state: KaraokeState,
    started_at: Instant,
}

impl SpiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        fonts::install(&cc.egui_ctx);

        let bridge = Bridge::new(cc.egui_ctx.clone())?;
        let covers = CoverCache::new(bridge.runtime_handle());
        let initial_app = bridge.initial_state();
        let dotenv_id = read_dotenv_client_id();
        let mut state = UiState::new(initial_app, dotenv_id);

        let mut backdrop = BackdropRenderer::default();
        backdrop.register_wgpu(cc.wgpu_render_state.as_ref());

        let presets = theme::load_presets(bridge.themes_dir());
        let initial_preset = resolve_preset(&presets, &state.app.settings.theme_id);
        let initial_tokens = ThemeTokens::from_preset(initial_preset, None);
        apply_theme(&cc.egui_ctx, &initial_tokens);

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
            backdrop,
            presets,
            karaoke_state: KaraokeState::default(),
            started_at: Instant::now(),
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
                    AppEvent::TrackChanged(_) | AppEvent::PlaybackUpdated(_) => {}
                    AppEvent::AuthUpdated(_) | AppEvent::SoloistUpdated(_) => {}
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

    fn sync_current_track(&mut self, ctx: &egui::Context, reqs: &mut Vec<UiRequest>) {
        let Some(track) = self.state.app.playback.current_track.clone() else {
            return;
        };

        if !track.cover_url.is_empty() && track.cover_url != self.state.last_backdrop_cover {
            if let Some(art) = self.covers.ensure_processed(ctx, &track.cover_url) {
                self.backdrop.set_art(art);
                self.state.dynamic_accent = Some(art.accent);
                self.state.last_backdrop_cover = track.cover_url.clone();
            }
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

    fn draw_modals(
        &mut self,
        ctx: &egui::Context,
        tokens: &ThemeTokens,
        reqs: &mut Vec<UiRequest>,
    ) {
        if self.state.create_playlist_open {
            let mut open = self.state.create_playlist_open;
            egui::Window::new("Create Playlist")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular("Name:", 12.5, tokens.text_muted));
                        ui.text_edit_singleline(&mut self.state.new_playlist_name);
                    });
                    ui.horizontal(|ui| {
                        ui.label(fonts::rich_regular(
                            "Description:",
                            12.5,
                            tokens.text_muted,
                        ));
                        ui.text_edit_singleline(&mut self.state.new_playlist_desc);
                    });
                    ui.checkbox(&mut self.state.new_playlist_public, "Public playlist");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if controls::primary_btn(ui, "Create", tokens).clicked()
                            && !self.state.new_playlist_name.trim().is_empty()
                        {
                            let desc = (!self.state.new_playlist_desc.trim().is_empty())
                                .then(|| self.state.new_playlist_desc.trim().to_owned());
                            reqs.push(UiRequest::CreatePlaylist {
                                name: self.state.new_playlist_name.trim().to_owned(),
                                description: desc,
                                public: self.state.new_playlist_public,
                            });
                            self.state.create_playlist_open = false;
                        }
                        if controls::secondary_btn(ui, "Cancel", tokens).clicked() {
                            self.state.create_playlist_open = false;
                        }
                    });
                });
            self.state.create_playlist_open &= open;
        }

        if let Some(track_uri) = self.state.add_to_playlist_uri.clone() {
            let mut open = true;
            egui::Window::new("Add Track to Playlist")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_min_width(280.0);
                    if self.state.library.playlists.is_empty() {
                        ui.label(fonts::rich_regular(
                            "Loading your playlists…",
                            12.5,
                            tokens.text_muted,
                        ));
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for pl in &self.state.library.playlists {
                                    if controls::secondary_btn(
                                        ui,
                                        &format!("{} ({} tracks)", pl.name, pl.track_count),
                                        tokens,
                                    )
                                    .clicked()
                                    {
                                        reqs.push(UiRequest::AddToPlaylist {
                                            playlist_id: pl.id.clone(),
                                            track_uri: track_uri.clone(),
                                        });
                                        self.state.add_to_playlist_uri = None;
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                    }
                });
            if !open {
                self.state.add_to_playlist_uri = None;
            }
        }
    }
}

impl eframe::App for SpiteApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let preset = resolve_preset(&self.presets, &self.state.app.settings.theme_id);
        let dyn_accent = self
            .state
            .app
            .settings
            .dynamic_accent
            .then_some(self.state.dynamic_accent)
            .flatten();
        ThemeTokens::from_preset(preset, dyn_accent)
            .window_bg
            .to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.covers.drain(&ctx);

        let mut reqs = Vec::new();
        self.drain_responses(&mut reqs);
        self.sync_current_track(&ctx, &mut reqs);

        let preset = resolve_preset(&self.presets, &self.state.app.settings.theme_id).clone();
        let dyn_accent = self
            .state
            .app
            .settings
            .dynamic_accent
            .then_some(self.state.dynamic_accent)
            .flatten();
        let tokens = ThemeTokens::from_preset(&preset, dyn_accent);
        apply_theme(&ctx, &tokens);

        // Global shortcuts when not typing in a text field
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.state.theme_picker_open {
                    self.state.theme_picker_open = false;
                } else if self.state.now_playing_open {
                    self.state.now_playing_open = false;
                } else {
                    self.state.create_playlist_open = false;
                    self.state.add_to_playlist_uri = None;
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                if self.state.now_playing_open {
                    self.state.now_playing_open = false;
                } else {
                    self.state.now_playing_tab = NowPlayingTab::Lyrics;
                    self.state.now_playing_open = true;
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K)) {
                self.state.now_playing_open = false;
                self.state.focus_search_box = true;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                if self.state.app.playback.status == PlaybackStatus::Playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            }
        }

        let time_secs = self.started_at.elapsed().as_secs_f32();
        let is_playing = self.state.app.playback.status == PlaybackStatus::Playing;

        // Custom frameless top titlebar
        Panel::top("titlebar")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(titlebar::TITLEBAR_HEIGHT)
            .frame(Frame::NONE.fill(tokens.titlebar_bg))
            .show(ui, |ui| {
                titlebar::draw(ui, &mut self.state, &tokens, &mut reqs);
            });

        if self.state.now_playing_open {
            CentralPanel::default()
                .frame(Frame::NONE.fill(Color32::from_rgb(11, 11, 13)))
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    now_playing::draw(
                        ui,
                        rect,
                        &mut self.state,
                        &mut self.covers,
                        &self.backdrop,
                        &self.presets,
                        &preset,
                        &tokens,
                        &mut self.karaoke_state,
                        time_secs,
                        &mut reqs,
                    );
                });
        } else {
            // Bottom player bar (centered floating capsule or docked bar)
            if self.state.route != Route::Setup || self.state.app.auth.connected {
                let floating = self.state.app.settings.floating_player_bar;
                let bar_h = if floating {
                    player_bar::PLAYER_BAR_FLOATING_HEIGHT
                } else {
                    player_bar::PLAYER_BAR_HEIGHT
                };
                Panel::bottom("player_bar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(bar_h)
                    .frame(Frame::NONE.fill(if floating {
                        Color32::TRANSPARENT
                    } else {
                        tokens.player_bar_bg
                    }))
                    .show(ui, |ui| {
                        player_bar::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            &tokens,
                            floating,
                            &mut reqs,
                        );
                    });
            }

            // Optional toast/error banner above player bar
            if let Some((is_err, msg)) = self.state.banner.clone() {
                let fill = if is_err {
                    tokens.danger.gamma_multiply(0.22)
                } else {
                    tokens.accent.gamma_multiply(0.18)
                };
                let text_col = if is_err { tokens.danger } else { tokens.text };
                Panel::bottom("banner")
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        Frame::NONE
                            .fill(fill)
                            .stroke(Stroke::new(1.0, tokens.border))
                            .inner_margin(Margin::symmetric(14, 6)),
                    )
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(fonts::rich_regular(msg, 12.5, text_col));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if controls::secondary_btn(ui, "Dismiss", &tokens).clicked() {
                                        self.state.banner = None;
                                    }
                                },
                            );
                        });
                    });
            }

            // Left navigation sidebar (collapsible 232px / 64px)
            if self.state.route != Route::Setup || self.state.app.auth.connected {
                let sb_w = if self.state.sidebar_collapsed {
                    sidebar::SIDEBAR_COLLAPSED_W
                } else {
                    sidebar::SIDEBAR_EXPANDED_W
                };
                Panel::left("sidebar")
                    .resizable(false)
                    .show_separator_line(false)
                    .exact_size(sb_w)
                    .frame(
                        Frame::NONE
                            .fill(tokens.sidebar_bg)
                            .inner_margin(Margin::symmetric(10, 10)),
                    )
                    .show(ui, |ui| {
                        sidebar::draw(ui, &mut self.state, &mut self.covers, &tokens, &mut reqs);
                    });
            }

            // Optional right Queue | Lyrics | Devices drawer
            if self.state.drawer_open {
                Panel::right("right_drawer")
                    .resizable(true)
                    .show_separator_line(false)
                    .default_size(320.0)
                    .min_size(260.0)
                    .max_size(440.0)
                    .frame(
                        Frame::NONE
                            .fill(tokens.sidebar_bg)
                            .inner_margin(Margin::symmetric(12, 10)),
                    )
                    .show(ui, |ui| {
                        drawer::draw(
                            ui,
                            &mut self.state,
                            &mut self.covers,
                            &preset,
                            &tokens,
                            &mut self.karaoke_state,
                            &mut reqs,
                        );
                    });
            }

            // Main central workspace with subtle wgpu shader / accent gradient wash behind content
            CentralPanel::default()
                .frame(Frame::NONE.fill(Color32::from_rgb(13, 13, 15)))
                .show(ui, |ui| {
                    let panel_rect = ui.max_rect();
                    let bb = &preset.browse_backdrop;
                    self.backdrop.paint(
                        ui,
                        panel_rect,
                        BackdropParams {
                            style: bb.style,
                            time: time_secs * bb.speed,
                            warp_intensity: bb.warp_intensity,
                            scale: 1.28,
                            rotate: 0.0,
                            saturation: bb.saturation,
                            contrast: bb.contrast,
                            dim: bb.dim,
                            alpha: bb.alpha,
                            bass_pulse: 0.0,
                        },
                        tokens.accent,
                    );

                    if (bb.style == BackdropStyle::Kawarp && is_playing)
                        || self.backdrop.is_crossfading()
                    {
                        ctx.request_repaint_after(Duration::from_millis(33));
                    }

                    let content_rect = panel_rect.shrink2(egui::vec2(24.0, 20.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                        match self.state.route.clone() {
                            Route::Setup => {
                                setup::draw(ui, &mut self.state, &tokens, &mut reqs);
                            }
                            Route::Home => {
                                home::draw(
                                    ui,
                                    &mut self.state,
                                    &mut self.covers,
                                    &tokens,
                                    &mut reqs,
                                );
                            }
                            Route::Discover => {
                                discover::draw(
                                    ui,
                                    &mut self.state,
                                    &mut self.covers,
                                    &tokens,
                                    &mut reqs,
                                );
                            }
                            Route::Search => {
                                search::draw(
                                    ui,
                                    &mut self.state,
                                    &mut self.covers,
                                    &tokens,
                                    &mut reqs,
                                );
                            }
                            Route::Library => {
                                library::draw(
                                    ui,
                                    &mut self.state,
                                    &mut self.covers,
                                    &tokens,
                                    &mut reqs,
                                );
                            }
                            Route::Playlist(id) => detail::draw_playlist(
                                ui,
                                &id,
                                &mut self.state,
                                &mut self.covers,
                                &tokens,
                                &mut reqs,
                            ),
                            Route::Album(id) => detail::draw_album(
                                ui,
                                &id,
                                &mut self.state,
                                &mut self.covers,
                                &tokens,
                                &mut reqs,
                            ),
                            Route::Artist(id) => detail::draw_artist(
                                ui,
                                &id,
                                &mut self.state,
                                &mut self.covers,
                                &tokens,
                                &mut reqs,
                            ),
                            Route::Settings => {
                                settings::draw(
                                    ui,
                                    &mut self.state,
                                    &self.presets,
                                    &tokens,
                                    &mut reqs,
                                );
                            }
                        }
                    });
                });
        }

        self.draw_modals(&ctx, &tokens, &mut reqs);

        for req in reqs {
            if let UiRequest::SaveLyricsOffset {
                ref track_key,
                offset_ms,
            } = req
                && let Some(Ok(Some(lyr))) = self.state.lyrics_cache.get_mut(track_key)
            {
                lyr.offset_ms = offset_ms;
            }
            self.bridge.send(req);
        }
    }
}
