pub mod detail;
pub mod discover;
pub mod drawer;
pub mod home;
pub mod library;
pub mod player_bar;
pub mod search;
pub mod settings;
pub mod setup;
pub mod sidebar;
pub mod titlebar;
pub mod widgets;

use egui::{CentralPanel, Frame, Margin, Panel, RichText};
use spite_core::{AppEvent, PlaybackStatus};

use crate::bridge::{Bridge, UiRequest, UiResponse, read_dotenv_client_id};
use crate::covers::CoverCache;
use crate::state::{Route, UiState};
use crate::theme::{DARK, accent_button, apply_theme};

pub struct SpiteApp {
    bridge: Bridge,
    state: UiState,
    covers: CoverCache,
}

impl SpiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        apply_theme(&cc.egui_ctx);
        let bridge = Bridge::new(cc.egui_ctx.clone())?;
        let covers = CoverCache::new(bridge.runtime_handle());
        let initial_app = bridge.initial_state();
        let dotenv_id = read_dotenv_client_id();
        let mut state = UiState::new(initial_app, dotenv_id);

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
                        if self.state.route == Route::Setup && self.state.app.settings.setup_completed {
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

    fn draw_modals(&mut self, ctx: &egui::Context, reqs: &mut Vec<UiRequest>) {
        if self.state.create_playlist_open {
            let mut open = self.state.create_playlist_open;
            egui::Window::new("Create Playlist")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.text_edit_singleline(&mut self.state.new_playlist_name);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Description:");
                        ui.text_edit_singleline(&mut self.state.new_playlist_desc);
                    });
                    ui.checkbox(&mut self.state.new_playlist_public, "Public playlist");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if accent_button(ui, "Create").clicked()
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
                        if ui.button("Cancel").clicked() {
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
                    ui.set_min_width(260.0);
                    if self.state.library.playlists.is_empty() {
                        ui.label("Loading your playlists…");
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for pl in &self.state.library.playlists {
                                    if ui
                                        .button(format!("{} ({} tracks)", pl.name, pl.track_count))
                                        .clicked()
                                    {
                                        reqs.push(UiRequest::AddToPlaylist {
                                            playlist_id: pl.id.clone(),
                                            track_uri: track_uri.clone(),
                                        });
                                        self.state.add_to_playlist_uri = None;
                                    }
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
        DARK.window_bg.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.covers.drain(&ctx);

        let mut reqs = Vec::new();
        self.drain_responses(&mut reqs);

        // Global shortcuts when not typing in a text field
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K)) {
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

        // Custom frameless top titlebar
        Panel::top("titlebar")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(titlebar::TITLEBAR_HEIGHT)
            .frame(Frame::NONE.fill(DARK.sidebar_bg))
            .show(ui, |ui| {
                titlebar::draw(ui, &mut self.state, &mut reqs);
            });

        // Bottom player bar
        if self.state.route != Route::Setup || self.state.app.auth.connected {
            Panel::bottom("player_bar")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(player_bar::PLAYER_BAR_HEIGHT)
                .frame(Frame::NONE.fill(DARK.player_bg).inner_margin(Margin::symmetric(12, 8)))
                .show(ui, |ui| {
                    player_bar::draw(ui, &mut self.state, &mut self.covers, &mut reqs);
                });
        }

        // Optional toast/error banner above player bar
        if let Some((is_err, msg)) = self.state.banner.clone() {
            let fill = if is_err {
                DARK.danger.gamma_multiply(0.22)
            } else {
                DARK.accent.gamma_multiply(0.18)
            };
            let text_col = if is_err { DARK.danger } else { DARK.accent_hover };
            Panel::bottom("banner")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(fill).inner_margin(Margin::symmetric(14, 6)))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg).size(12.5).color(text_col));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Dismiss").clicked() {
                                self.state.banner = None;
                            }
                        });
                    });
                });
        }

        // Left navigation sidebar
        if self.state.route != Route::Setup || self.state.app.auth.connected {
            Panel::left("sidebar")
                .resizable(true)
                .default_size(220.0)
                .min_size(180.0)
                .max_size(300.0)
                .frame(
                    Frame::NONE
                        .fill(DARK.sidebar_bg)
                        .inner_margin(Margin::symmetric(10, 6)),
                )
                .show(ui, |ui| {
                    sidebar::draw(ui, &mut self.state, &mut reqs);
                });
        }

        // Optional right Queue | Devices drawer
        if self.state.drawer_open {
            Panel::right("right_drawer")
                .resizable(true)
                .default_size(310.0)
                .min_size(250.0)
                .max_size(420.0)
                .frame(
                    Frame::NONE
                        .fill(DARK.sidebar_bg)
                        .inner_margin(Margin::symmetric(10, 8)),
                )
                .show(ui, |ui| {
                    drawer::draw(ui, &mut self.state, &mut self.covers, &mut reqs);
                });
        }

        // Main central workspace
        CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(DARK.window_bg)
                    .inner_margin(Margin::symmetric(22, 18)),
            )
            .show(ui, |ui| match self.state.route.clone() {
                Route::Setup => setup::draw(ui, &mut self.state, &mut reqs),
                Route::Home => home::draw(ui, &mut self.state, &mut self.covers, &mut reqs),
                Route::Discover => discover::draw(ui, &mut self.state, &mut self.covers, &mut reqs),
                Route::Search => search::draw(ui, &mut self.state, &mut self.covers, &mut reqs),
                Route::Library => library::draw(ui, &mut self.state, &mut self.covers, &mut reqs),
                Route::Playlist(id) => {
                    detail::draw_playlist(ui, &id, &mut self.state, &mut self.covers, &mut reqs)
                }
                Route::Album(id) => {
                    detail::draw_album(ui, &id, &mut self.state, &mut self.covers, &mut reqs)
                }
                Route::Artist(id) => {
                    detail::draw_artist(ui, &id, &mut self.state, &mut self.covers, &mut reqs)
                }
                Route::Settings => settings::draw(ui, &mut self.state, &mut reqs),
            });

        self.draw_modals(&ctx, &mut reqs);

        for req in reqs {
            self.bridge.send(req);
        }
    }
}
