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
use spite_core::{AppEvent, JamRole, PlaybackStatus, PlaybackTarget};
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
    smtc: Option<crate::win_smtc::WinSmtc>,
    force_quit: bool,
    pending_open_uri: Option<String>,
    #[cfg(debug_assertions)]
    qa: QaDriver,
}

impl SpiteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        bg: Background,
        raw_hwnd: Option<*mut std::ffi::c_void>,
        initial_uri: Option<String>,
    ) -> Result<Self, String> {
        let bridge = Bridge::new(cc.egui_ctx.clone())?;
        let covers = CoverCache::new(bridge.runtime_handle());
        let initial_app = bridge.initial_state();
        let dotenv_id = read_dotenv_client_id();
        let mut state = UiState::new(initial_app, dotenv_id);

        crate::single_instance::set_egui_ctx(&cc.egui_ctx);
        crate::win_tray::set_egui_ctx(&cc.egui_ctx);
        let smtc = raw_hwnd.and_then(|h| {
            let _ = crate::win_tray::init(h);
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
            force_quit: false,
            pending_open_uri: initial_uri,
            #[cfg(debug_assertions)]
            qa: QaDriver::from_env(),
        })
    }

    fn handle_spotify_uri(&mut self, uri: &str, reqs: &mut Vec<UiRequest>) {
        if let Some(id) = uri.strip_prefix("spotify:playlist:")
            && !id.is_empty()
        {
            self.state.navigate(Route::Playlist(id.to_owned()));
            self.sync_route_load(reqs);
        } else if let Some(id) = uri.strip_prefix("spotify:album:")
            && !id.is_empty()
        {
            self.state.navigate(Route::Album(id.to_owned()));
            self.sync_route_load(reqs);
        } else if let Some(id) = uri.strip_prefix("spotify:artist:")
            && !id.is_empty()
        {
            self.state.navigate(Route::Artist(id.to_owned()));
            self.sync_route_load(reqs);
        } else if uri.starts_with("spotify:") {
            reqs.push(UiRequest::PlayUri(uri.to_owned()));
        }
    }

    fn drain_responses(&mut self, reqs: &mut Vec<UiRequest>) {
        while let Some(resp) = self.bridge.try_recv() {
            match resp {
                UiResponse::StateChanged(next) => {
                    let was_connected = self.state.app.auth.connected;
                    let was_jam = self.state.app.jam.is_active();
                    let prev_remote_id = self.state.last_remote_device_id.clone();
                    let next_remote_id = match &next.playback.target {
                        PlaybackTarget::RemoteConnect { .. } => next
                            .devices
                            .iter()
                            .find(|d| d.is_active)
                            .and_then(|d| d.id.clone()),
                        _ => None,
                    };
                    self.state.app = *next;
                    if (!was_jam && self.state.app.jam.is_active())
                        || (next_remote_id.is_some() && next_remote_id != prev_remote_id)
                    {
                        self.state.jam_banner_dismissed = false;
                    }
                    if next_remote_id.is_some() {
                        self.state.last_remote_device_id = next_remote_id;
                    }
                    if !was_connected && self.state.app.auth.connected {
                        self.state.set_toast("Signed in to Spotify.");
                        self.state.loading_home = true;
                        self.state.loading_library = true;
                        self.state.made_for_you_loading = true;
                        reqs.push(UiRequest::LoadHome(self.state.top_tracks_range));
                        reqs.push(UiRequest::LoadMadeForYou {
                            force_refresh: false,
                        });
                        reqs.push(UiRequest::LoadLibrary);
                        reqs.push(UiRequest::LoadPlaylistFolders);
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
                UiResponse::HomeLoaded { top_range, mut dash } => {
                    if top_range != self.state.top_tracks_range
                        && !self.state.home.top_tracks.is_empty()
                    {
                        dash.top_tracks = self.state.home.top_tracks.clone();
                    }
                    if dash.made_for_you.is_empty() && !self.state.home.made_for_you.is_empty() {
                        dash.made_for_you = self.state.home.made_for_you.clone();
                    }
                    self.state.home = dash;
                    self.state.home_loaded = true;
                    self.state.loading_home = false;
                }
                UiResponse::TopTracksLoaded { range, tracks } => {
                    if range == self.state.top_tracks_range {
                        self.state.home.top_tracks = tracks;
                    }
                }
                UiResponse::HomeMixLoaded(mix) => {
                    self.state.home.home_mix = mix;
                    self.state.home_mix_loading = false;
                }
                UiResponse::MadeForYouLoaded(mixes) => {
                    if let Route::Mix(ref active_id) = self.state.route
                        && let Some(found) = mixes.iter().find(|m| &m.id == active_id)
                    {
                        self.state.active_mix = Some(found.clone());
                    }
                    self.state.home.made_for_you = mixes.clone();
                    self.state.discover.made_for_you = mixes;
                    self.state.made_for_you_loading = false;
                }
                UiResponse::PlaylistFoldersLoaded(folders) => {
                    self.state.playlist_folders = folders;
                    self.state.folders_loaded = true;
                }
                UiResponse::PlaylistFoldersExported(json) => {
                    self.state.import_folders_json = json;
                }
                UiResponse::DiscoverLoaded(feed) => {
                    self.state.discover = feed;
                    self.state.discover_loaded = true;
                    self.state.loading_discover = false;
                }
                UiResponse::RadioMixLoaded { generation, mix } => {
                    if generation == self.state.radio_generation {
                        self.state.loading_radio = false;
                        let uris: Vec<String> = mix.tracks.iter().map(|t| t.uri.clone()).collect();
                        self.state.radio_mix = Some(mix);
                        if self.state.radio_auto_play_gen == Some(generation) {
                            self.state.radio_auto_play_gen = None;
                            if !uris.is_empty() {
                                reqs.push(UiRequest::PlayTrackList {
                                    uris,
                                    start_index: 0,
                                });
                            }
                        }
                    }
                }
                UiResponse::ListenBrainzPlaylistLoaded(resolved) => {
                    self.state.lb_playlist_resolved = Some(resolved);
                    self.state.lb_playlist_loading = false;
                }
                UiResponse::BlocklistLoaded(entries) => {
                    self.state.blocklist_entries = entries;
                    self.state.blocklist_loaded = true;
                }
                UiResponse::SearchLoaded { query, bundle } => {
                    if self.state.active_search_query.is_empty()
                        || query == self.state.active_search_query
                    {
                        self.state.search = bundle;
                        self.state.loading_search = false;
                    }
                }
                UiResponse::SearchMoreLoaded {
                    query,
                    kind,
                    bundle,
                } => {
                    self.state.loading_more = false;
                    if query == self.state.search.query {
                        use spite_api::SearchType;
                        match kind {
                            SearchType::Track => {
                                for tr in bundle.tracks {
                                    if !self.state.search.tracks.iter().any(|t| t.uri == tr.uri) {
                                        self.state.search.tracks.push(tr);
                                    }
                                }
                                self.state.search.tracks_total = bundle.tracks_total;
                                self.state.search.tracks_next_offset = bundle.tracks_next_offset;
                            }
                            SearchType::Album => {
                                for alb in bundle.albums {
                                    if !self.state.search.albums.iter().any(|a| a.id == alb.id) {
                                        self.state.search.albums.push(alb);
                                    }
                                }
                                self.state.search.albums_total = bundle.albums_total;
                                self.state.search.albums_next_offset = bundle.albums_next_offset;
                            }
                            SearchType::Artist => {
                                for art in bundle.artists {
                                    if !self.state.search.artists.iter().any(|a| a.id == art.id) {
                                        self.state.search.artists.push(art);
                                    }
                                }
                                self.state.search.artists_total = bundle.artists_total;
                                self.state.search.artists_next_offset = bundle.artists_next_offset;
                            }
                            SearchType::Playlist => {
                                for pl in bundle.playlists {
                                    if !self.state.search.playlists.iter().any(|p| p.id == pl.id) {
                                        self.state.search.playlists.push(pl);
                                    }
                                }
                                self.state.search.playlists_total = bundle.playlists_total;
                                self.state.search.playlists_next_offset =
                                    bundle.playlists_next_offset;
                            }
                        }
                    }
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
                UiResponse::PlaylistLoaded {
                    playlist,
                    following,
                } => {
                    self.state.playlist_detail = Some(*playlist);
                    self.state.playlist_following = Some(following);
                    self.state.loading_detail = false;
                    self.state.loading_more = false;
                }
                UiResponse::PlaylistMoreLoaded { id, page } => {
                    self.state.loading_more = false;
                    if let Some(ref mut pl) = self.state.playlist_detail
                        && pl.id == id
                        && let Some(ref mut existing) = pl.items
                    {
                        existing.items.extend(page.items);
                        existing.total = page.total;
                        existing.next = page.next;
                        existing.offset = page.offset;
                        existing.limit = page.limit;
                    }
                }
                UiResponse::SavedTracksMoreLoaded(page) => {
                    self.state.loading_more = false;
                    for tr in page.items {
                        if !tr.id.is_empty() {
                            self.state.saved_track_ids.insert(tr.id.clone());
                        }
                        if !self.state.library.saved_tracks.iter().any(|t| t.uri == tr.uri) {
                            self.state.library.saved_tracks.push(tr);
                        }
                    }
                    self.state.library.saved_tracks_total = page.total;
                }
                UiResponse::SavedAlbumsMoreLoaded(page) => {
                    self.state.loading_more = false;
                    for alb in page.items {
                        if !self.state.library.saved_albums.iter().any(|a| a.id == alb.id) {
                            self.state.library.saved_albums.push(alb);
                        }
                    }
                    self.state.library.saved_albums_total = page.total;
                }
                UiResponse::PlaylistsMoreLoaded(page) => {
                    self.state.loading_more = false;
                    for pl in page.items {
                        if !self.state.library.playlists.iter().any(|p| p.id == pl.id) {
                            self.state.library.playlists.push(pl);
                        }
                    }
                    self.state.library.playlists_total = page.total;
                }
                UiResponse::FollowedArtistsMoreLoaded { items, next_after } => {
                    self.state.loading_more = false;
                    for art in items {
                        if !self
                            .state
                            .library
                            .followed_artists
                            .iter()
                            .any(|a| a.id == art.id)
                        {
                            self.state.library.followed_artists.push(art);
                        }
                    }
                    self.state.library.artists_next_after = next_after;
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
                UiResponse::HistoryLoaded(entries) => {
                    self.state.listening_history = entries;
                    self.state.history_loaded = true;
                    self.state.loading_history = false;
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
                UiResponse::PlaylistFollowToggled { id, following } => {
                    if self
                        .state
                        .playlist_detail
                        .as_ref()
                        .is_some_and(|p| p.id == id)
                    {
                        self.state.playlist_following = Some(following);
                    }
                    reqs.push(UiRequest::LoadLibrary);
                    self.state.set_toast(if following {
                        "Followed playlist."
                    } else {
                        "Removed playlist from library."
                    });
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
                UiResponse::LocalFilesLoaded(tracks) => {
                    self.state.local_tracks = tracks;
                    self.state.local_loaded = true;
                    self.state.local_scan_loading = false;
                }
                UiResponse::LastFmAuthStarted => {
                    self.state.lastfm_auth_pending = true;
                }
                UiResponse::LastFmAuthCompleted => {
                    self.state.lastfm_auth_pending = false;
                }
                UiResponse::Toast(msg) => self.state.set_toast(msg),
                UiResponse::Error(err) => {
                    self.state.loading_home = false;
                    self.state.loading_discover = false;
                    self.state.loading_radio = false;
                    self.state.home_mix_loading = false;
                    self.state.made_for_you_loading = false;
                    self.state.lb_playlist_loading = false;
                    self.state.loading_search = false;
                    self.state.loading_library = false;
                    self.state.local_scan_loading = false;
                    self.state.loading_detail = false;
                    self.state.loading_queue = false;
                    self.state.loading_history = false;
                    self.state.loading_more = false;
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
            self.state.last_queue_track_uri = None;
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
                                            let already_in = self
                                                .state
                                                .playlist_detail
                                                .as_ref()
                                                .is_some_and(|detail| {
                                                    detail.id == pl.id
                                                        && detail
                                                            .item_list()
                                                            .iter()
                                                            .filter_map(|i| i.track())
                                                            .any(|t| t.uri == track_uri)
                                                });
                                            let confirming_dup = self
                                                .state
                                                .duplicate_add_confirm
                                                .as_ref()
                                                .is_some_and(|(pid, uri)| {
                                                    pid == &pl.id && uri == &track_uri
                                                });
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
                                                let right_badge_w = if confirming_dup {
                                                    96.0
                                                } else if already_in {
                                                    116.0
                                                } else {
                                                    30.0
                                                };
                                                let text_w =
                                                    (rect.right() - text_x - right_badge_w).max(60.0);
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
                                                if confirming_dup {
                                                    p.text(
                                                        pos2(rect.right() - 10.0, rect.center().y),
                                                        egui::Align2::RIGHT_CENTER,
                                                        "Add Anyway?",
                                                        fonts::semibold(11.5),
                                                        theme::accent_fg(accent),
                                                    );
                                                } else if already_in {
                                                    p.text(
                                                        pos2(rect.right() - 10.0, rect.center().y),
                                                        egui::Align2::RIGHT_CENTER,
                                                        "Already in playlist",
                                                        fonts::regular(11.0),
                                                        theme::text_faint(),
                                                    );
                                                } else if hv > 0.05 {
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
                                                if already_in && !confirming_dup {
                                                    self.state.duplicate_add_confirm =
                                                        Some((pl.id.clone(), track_uri.clone()));
                                                } else {
                                                    reqs.push(UiRequest::AddToPlaylist {
                                                        playlist_id: pl.id.clone(),
                                                        track_uri: track_uri.clone(),
                                                    });
                                                    close = true;
                                                }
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
                self.state.duplicate_add_confirm = None;
            }
        }

        if self.state.create_folder_open {
            let mut close = false;
            egui::Area::new(egui::Id::unique("create_folder_scrim"))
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

            let modal_w = (screen.width() - 48.0).clamp(300.0, 400.0);
            let modal_pos = pos2(
                screen.center().x - modal_w * 0.5,
                (screen.center().y - 95.0).max(screen.top() + 56.0),
            );
            egui::Area::new(egui::Id::unique("create_folder_modal"))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(modal_pos)
                .show(ctx, |ui| {
                    widgets::popover_frame(&ctx.global_style())
                        .inner_margin(Margin::same(18))
                        .show(ui, |ui| {
                            let body_w = (modal_w - 38.0).max(240.0);
                            ui.set_width(body_w);
                            widgets::row_centered(ui, 30.0, |ui| {
                                ui.label(fonts::rich_bold("New Playlist Folder", 17.0, theme::text()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                });
                            });
                            ui.add_space(10.0);
                            let r = widgets::text_input(
                                ui,
                                &mut self.state.new_folder_name,
                                body_w,
                                "Folder name",
                            );
                            let enter =
                                r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            ui.add_space(14.0);
                            widgets::row_centered(ui, 34.0, |ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if (widgets::primary_btn(ui, "Create", accent).clicked() || enter)
                                        && !self.state.new_folder_name.trim().is_empty()
                                    {
                                        reqs.push(UiRequest::CreatePlaylistFolder(
                                            self.state.new_folder_name.trim().to_owned(),
                                        ));
                                        close = true;
                                    }
                                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                                        close = true;
                                    }
                                });
                            });
                        });
                });
            if close {
                self.state.create_folder_open = false;
            }
        }

        if let Some(folder_id) = self.state.rename_folder_id.clone() {
            let mut close = false;
            egui::Area::new(egui::Id::unique("rename_folder_scrim"))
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

            let modal_w = (screen.width() - 48.0).clamp(300.0, 400.0);
            let modal_pos = pos2(
                screen.center().x - modal_w * 0.5,
                (screen.center().y - 95.0).max(screen.top() + 56.0),
            );
            egui::Area::new(egui::Id::unique("rename_folder_modal"))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(modal_pos)
                .show(ctx, |ui| {
                    widgets::popover_frame(&ctx.global_style())
                        .inner_margin(Margin::same(18))
                        .show(ui, |ui| {
                            let body_w = (modal_w - 38.0).max(240.0);
                            ui.set_width(body_w);
                            widgets::row_centered(ui, 30.0, |ui| {
                                ui.label(fonts::rich_bold("Rename Folder", 17.0, theme::text()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 26.0, "Close (Esc)")
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                });
                            });
                            ui.add_space(10.0);
                            let r = widgets::text_input(
                                ui,
                                &mut self.state.rename_folder_name,
                                body_w,
                                "Folder name",
                            );
                            let enter =
                                r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            ui.add_space(14.0);
                            widgets::row_centered(ui, 34.0, |ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if (widgets::primary_btn(ui, "Save", accent).clicked() || enter)
                                        && !self.state.rename_folder_name.trim().is_empty()
                                    {
                                        reqs.push(UiRequest::RenamePlaylistFolder {
                                            id: folder_id,
                                            name: self.state.rename_folder_name.trim().to_owned(),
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
            if close {
                self.state.rename_folder_id = None;
            }
        }

        if self.state.import_folders_open {
            let mut close = false;
            egui::Area::new(egui::Id::unique("import_folders_scrim"))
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

            let modal_w = (screen.width() - 48.0).clamp(360.0, 540.0);
            let modal_pos = pos2(
                screen.center().x - modal_w * 0.5,
                (screen.center().y - 180.0).max(screen.top() + 56.0),
            );
            egui::Area::new(egui::Id::unique("import_folders_modal"))
                .order(egui::Order::Foreground)
                .movable(false)
                .fixed_pos(modal_pos)
                .show(ctx, |ui| {
                    widgets::popover_frame(&ctx.global_style())
                        .inner_margin(Margin::same(18))
                        .show(ui, |ui| {
                            let body_w = (modal_w - 38.0).max(300.0);
                            ui.set_width(body_w);
                            widgets::row_centered(ui, 30.0, |ui| {
                                ui.label(fonts::rich_bold(
                                    "Import / Export Playlist Folders",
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
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular(
                                "Spotify Web API does not expose Desktop folder trees directly. Export spitefy folders as JSON or paste a Spotify rootlist/spitefy folder JSON export below.",
                                12.0,
                                theme::text_dim(),
                            ));
                            ui.add_space(10.0);
                            ScrollArea::vertical()
                                .id_salt("import_folders_scroll")
                                .max_height(190.0)
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        vec2(body_w - 8.0, 180.0),
                                        TextEdit::multiline(&mut self.state.import_folders_json)
                                            .font(fonts::regular(12.0))
                                            .hint_text("{\"folders\": [{\"name\": \"Workout\", \"playlist_ids\": [...]}]}"),
                                    );
                                });
                            ui.add_space(12.0);
                            widgets::row_centered(ui, 34.0, |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if widgets::secondary_btn(ui, "Refresh Export").clicked() {
                                    reqs.push(UiRequest::ExportPlaylistFolders);
                                }
                                if widgets::secondary_btn(ui, "Copy").clicked() {
                                    ctx.copy_text(self.state.import_folders_json.clone());
                                    self.state.set_toast("Copied folder JSON to clipboard.");
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if widgets::primary_btn(ui, "Import JSON", accent).clicked()
                                        && !self.state.import_folders_json.trim().is_empty()
                                    {
                                        reqs.push(UiRequest::ImportPlaylistFolders(
                                            self.state.import_folders_json.clone(),
                                        ));
                                        close = true;
                                    }
                                    if widgets::secondary_btn(ui, "Close").clicked() {
                                        close = true;
                                    }
                                });
                            });
                        });
                });
            if close {
                self.state.import_folders_open = false;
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
        crate::win_tray::remove();
        self.smtc = None;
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
        if self.state.app.auth.connected
            && let Some(uri) = self.pending_open_uri.take()
        {
            self.handle_spotify_uri(&uri, &mut reqs);
        }
        for msg in crate::single_instance::drain_messages() {
            match msg {
                crate::single_instance::InstanceMessage::Show => {
                    crate::win_tray::show_window();
                }
                crate::single_instance::InstanceMessage::OpenUri(uri) => {
                    crate::win_tray::show_window();
                    if self.state.app.auth.connected {
                        self.handle_spotify_uri(&uri, &mut reqs);
                    } else {
                        self.pending_open_uri = Some(uri);
                    }
                }
            }
        }
        for tray_act in crate::win_tray::drain_actions() {
            match tray_act {
                crate::win_tray::TrayAction::Show => crate::win_tray::show_window(),
                crate::win_tray::TrayAction::ToggleShow => crate::win_tray::toggle_window_visibility(),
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
        self.sync_current_track(&ctx, &mut reqs);
        self.tick_sleep_timer(&ctx, now, &mut reqs);
        if let Some(smtc) = self.smtc.as_mut() {
            smtc.sync(&self.state.app.playback, self.state.app.settings.smtc_enabled);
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
                titlebar::MediaAction::NavBack => self.try_nav_back(now, &mut reqs),
                titlebar::MediaAction::NavForward => self.try_nav_forward(now, &mut reqs),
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
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Q)) {
            self.force_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && self.state.app.settings.close_to_tray
            && !self.force_quit
            && crate::win_tray::is_active()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::win_tray::hide_window();
        }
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
            } else if self.state.sleep_menu_open {
                self.state.sleep_menu_open = false;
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
                || self.state.create_folder_open
                || self.state.rename_folder_id.is_some()
                || self.state.import_folders_open
            {
                self.state.create_playlist_open = false;
                self.state.add_to_playlist_uri = None;
                self.state.duplicate_add_confirm = None;
                self.state.edit_playlist_open = false;
                self.state.create_folder_open = false;
                self.state.rename_folder_id = None;
                self.state.import_folders_open = false;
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
            && !self.state.create_folder_open
            && self.state.rename_folder_id.is_none()
            && !self.state.import_folders_open
        {
            if !self.state.mini_player && ctx.input(|i| i.key_pressed(egui::Key::L)) {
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
            if nav_back {
                self.try_nav_back(now, &mut reqs);
            } else if nav_fwd {
                self.try_nav_forward(now, &mut reqs);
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
            // Unified Now Playing stage fills full window; floating player bar hovers over bottom
            let full_rect = ctx.content_rect();
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    now_playing::draw(
                        ui,
                        full_rect,
                        bar_h,
                        &mut self.state,
                        &mut self.covers,
                        &self.bg,
                        &mut self.karaoke_state,
                        accent,
                        &mut reqs,
                    );
                });

            let cap_rect = player_bar::floating_capsule_rect(full_rect);
            egui::Area::new(egui::Id::unique("np_floating_player_bar"))
                .order(egui::Order::Middle)
                .movable(false)
                .constrain(false)
                .fixed_pos(cap_rect.min)
                .show(&ctx, |ui| {
                    ui.set_min_size(cap_rect.size());
                    ui.set_max_size(cap_rect.size());
                    player_bar::draw(
                        ui,
                        &mut self.state,
                        &mut self.covers,
                        accent,
                        true,
                        &mut reqs,
                    );
                });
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
                            &mut reqs,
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
                    &ctx,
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
                            &mut reqs,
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
                            &mut reqs,
                        );
                    });
            }

            // Main scrollable viewport
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    if show_shell && self.state.route != Route::Setup {
                        draw_jam_connect_banner(ui, &mut self.state, accent, &mut reqs);
                    }
                    let mut scroll_area = ScrollArea::vertical()
                        .id_salt("main_content_scroll")
                        .auto_shrink([false, false]);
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
                                    Route::Mix(id) => detail::draw_mix(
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
                            ui.add_space(bottom_pad);
                        });
                    self.state.page_scrolled = scroll_out.state.clamped_offset().y;
                });

            if show_shell && floating_bar {
                let cap_rect = player_bar::floating_capsule_rect(screen);
                egui::Area::new(egui::Id::unique("floating_player_bar"))
                    .order(egui::Order::Middle)
                    .movable(false)
                    .constrain(false)
                    .fixed_pos(cap_rect.min)
                    .show(&ctx, |ui| {
                        ui.set_min_size(cap_rect.size());
                        ui.set_max_size(cap_rect.size());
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

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if !minimized && !self.state.mini_player && !self.state.now_playing_open {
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
            } else if animated_bg {
                ctx.request_repaint_after(Duration::from_millis(if is_playing { 33 } else { 120 }));
            } else if is_playing {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        let safe_queue = self.state.is_jam_safe_queue();
        for req in reqs {
            let forwarded = if safe_queue {
                match req {
                    UiRequest::PlayUri(uri) => {
                        if uri.starts_with("spotify:track:") {
                            self.state.set_toast("Queued track safely for Jam.");
                            Some(UiRequest::AddToQueue(uri))
                        } else {
                            self.state
                                .set_toast("Safe Jam mode blocked interrupting the Jam session.");
                            None
                        }
                    }
                    UiRequest::PlayTrackList { uris, start_index } => {
                        if let Some(uri) = uris
                            .get(start_index)
                            .filter(|u| u.starts_with("spotify:track:"))
                            .cloned()
                        {
                            self.state.set_toast("Queued track safely for Jam.");
                            Some(UiRequest::AddToQueue(uri))
                        } else {
                            self.state
                                .set_toast("Safe Jam mode blocked interrupting the Jam session.");
                            None
                        }
                    }
                    UiRequest::PlayContext {
                        fallback_track_uri, ..
                    } => {
                        if let Some(uri) =
                            fallback_track_uri.filter(|u| u.starts_with("spotify:track:"))
                        {
                            self.state.set_toast("Queued track safely for Jam.");
                            Some(UiRequest::AddToQueue(uri))
                        } else {
                            self.state
                                .set_toast("Safe Jam mode blocked interrupting the Jam session.");
                            None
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
                            self.state.set_toast("Queued track safely for Jam.");
                            Some(UiRequest::AddToQueue(uri))
                        } else {
                            self.state
                                .set_toast("Safe Jam mode blocked interrupting the Jam session.");
                            None
                        }
                    }
                    other => Some(other),
                }
            } else {
                Some(req)
            };
            if let Some(r) = forwarded {
                self.bridge.send(r);
            }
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
    jam_mode_override: Option<String>,
    seed_demo_active: bool,
    scroll_y: Option<f32>,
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
            jam_mode_override: None,
            seed_demo_active: false,
            scroll_y: None,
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
                    self.force_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                "seed_demo" => {
                    self.qa.seed_demo_active = true;
                }
                _ if token.starts_with("route:") => {
                    let arg = &token["route:".len()..];
                    self.qa.scroll_y = None;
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
                        "album" => {
                            if self.state.album_detail.is_none() {
                                self.qa_seed_demo();
                            }
                            let id = self
                                .state
                                .album_detail
                                .as_ref()
                                .map(|a| a.id.clone())
                                .unwrap_or_else(|| "qa-alb-1".to_owned());
                            self.state.loading_detail = false;
                            self.state.navigate(Route::Album(id));
                        }
                        "mix" => {
                            if self.state.home.made_for_you.is_empty() {
                                self.qa_seed_demo();
                            }
                            if let Some(mix) = self.state.home.made_for_you.first().cloned() {
                                let id = mix.id.clone();
                                self.state.active_mix = Some(mix);
                                self.state.navigate(Route::Mix(id));
                            }
                        }
                        _ => {}
                    }
                    self.sync_route_load(reqs);
                }
                "sidebar:collapsed" => {
                    self.state.sidebar_collapsed = true;
                    self.state.app.settings.sidebar_collapsed = true;
                    self.state.sidebar_drag_width = None;
                }
                "sidebar:expanded" => {
                    self.state.sidebar_collapsed = false;
                    self.state.app.settings.sidebar_collapsed = false;
                    self.state.sidebar_drag_width = None;
                }
                _ if token.starts_with("centered_search:") => {
                    let on = &token["centered_search:".len()..] == "on";
                    self.state.app.settings.centered_search = on;
                }
                _ if token.starts_with("search_text:") => {
                    let q = token["search_text:".len()..].to_owned();
                    self.state.search_input = q.clone();
                    self.state.title_search_input = q;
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
                        "local" => LibraryTab::LocalFiles,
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
                        "integrations" => SettingsCategory::Integrations,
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
                    "history" => {
                        self.state.drawer_tab = DrawerTab::History;
                        self.state.drawer_open = true;
                        if self.state.listening_history.is_empty() {
                            self.qa_seed_demo();
                        }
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
                _ if token.starts_with("jam:") => {
                    let mode = token["jam:".len()..].to_owned();
                    self.qa.jam_mode_override = Some(mode);
                }
                _ if token.starts_with("scroll:") => {
                    let y = token["scroll:".len()..].parse::<f32>().ok();
                    self.qa.scroll_y = y;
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
        if let Some(mode) = self.qa.jam_mode_override.clone() {
            self.apply_qa_jam_mode(&mode);
        }
    }

    fn apply_qa_jam_mode(&mut self, mode: &str) {
        use spite_api::ConnectDisallows;
        use spite_core::{AutoplayStatus, JamSessionState, TrackRef, TrackSource};

        let ensure_qa_devices = |devs: &mut Vec<spite_api::ConnectDevice>| {
            if !devs.iter().any(|d| d.id.as_deref() == Some("qa-dev-soloist")) {
                *devs = Self::qa_demo_devices();
            }
        };

        let set_active_dev = |devs: &mut Vec<spite_api::ConnectDevice>, target_name: &str| {
            for d in devs {
                d.is_active = d.name.eq_ignore_ascii_case(target_name);
            }
        };

        let make_q_track = |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| TrackRef {
            id: id.into(),
            uri: format!("spotify:track:{id}"),
            name: name.into(),
            artists: vec![artist.into()],
            artist_ids: vec![format!("qa-art-{id}")],
            album_id: format!("qa-alb-{id}"),
            album_name: album.into(),
            cover_url: String::new(),
            duration_ms: dur_ms,
            explicit: false,
            source: TrackSource::Spotify,
        };

        match mode {
            "host" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = true;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::Soloist;
                self.state.app.playback.context_uri = Some("spotify:playlist:qa-pl-1".into());
                set_active_dev(&mut self.state.app.devices, "spitefy");
                self.state.app.autoplay.status = AutoplayStatus::JamPaused;
                let you_tr = make_q_track(
                    "qa-q-man-1",
                    "Chlorine",
                    "Twenty One Pilots",
                    "Trench",
                    324_000,
                );
                let jam_tr = make_q_track(
                    "qa-q-jam-ext",
                    "Breathe Deeper",
                    "Tame Impala",
                    "The Slow Rush",
                    372_000,
                );
                let jam_uri = jam_tr.uri.clone();
                let you_uri = you_tr.uri.clone();
                self.state.app.queue.upcoming = vec![you_tr, jam_tr];
                self.state.app.queue.local_queued_uris = vec![you_uri];
                self.state.app.queue.autoplay_uris.clear();
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState {
                    companion_enabled: true,
                    safe_queue_mode: true,
                    role: JamRole::HostOutput,
                    output_device_name: "spitefy".into(),
                    output_device_kind: "Computer".into(),
                    output_is_soloist: true,
                    is_private_session: false,
                    is_restricted_device: false,
                    smart_shuffle: false,
                    disallows: ConnectDisallows::default(),
                    external_queued_uris: vec![jam_uri],
                    local_queued_count: 1,
                    status_note: None,
                };
            }
            "guest" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = false;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::RemoteConnect {
                    device_id: "qa-dev-speaker".into(),
                    device_name: "Living Room Speaker".into(),
                };
                self.state.app.playback.context_uri = Some("spotify:playlist:qa-pl-1".into());
                set_active_dev(&mut self.state.app.devices, "Living Room Speaker");
                self.state.app.autoplay.status = AutoplayStatus::JamPaused;
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState {
                    companion_enabled: true,
                    safe_queue_mode: true,
                    role: JamRole::Participant,
                    output_device_name: "Living Room Speaker".into(),
                    output_device_kind: "Speaker".into(),
                    output_is_soloist: false,
                    is_private_session: false,
                    is_restricted_device: false,
                    smart_shuffle: true,
                    disallows: ConnectDisallows {
                        pausing: true,
                        resuming: true,
                        seeking: true,
                        skipping_prev: true,
                        toggling_shuffle: true,
                        ..ConnectDisallows::default()
                    },
                    external_queued_uris: vec!["spotify:track:qa-q-jam-ext".into()],
                    local_queued_count: 2,
                    status_note: Some("Playback locked by Jam host".into()),
                };
            }
            "remote" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.state = spite_soloist::SoloistState::Ready;
                self.state.app.soloist.installed = true;
                self.state.app.soloist.logged_in = true;
                self.state.app.soloist.is_active = false;
                self.state.app.soloist.device_name = "spitefy".into();
                self.state.app.playback.target = PlaybackTarget::RemoteConnect {
                    device_id: "qa-dev-speaker".into(),
                    device_name: "Living Room Speaker".into(),
                };
                set_active_dev(&mut self.state.app.devices, "Living Room Speaker");
                self.state.app.autoplay.status = AutoplayStatus::Idle;
                self.state.jam_banner_dismissed = false;
                self.state.app.jam = JamSessionState::default();
            }
            "off" => {
                ensure_qa_devices(&mut self.state.app.devices);
                self.state.app.soloist.is_active = true;
                self.state.app.playback.target = PlaybackTarget::Soloist;
                set_active_dev(&mut self.state.app.devices, "spitefy");
                self.state.app.autoplay.status = AutoplayStatus::Idle;
                self.state.app.jam = JamSessionState::default();
            }
            _ => {}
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
        use spite_core::{
            AlbumSummary, ArtistSummary, AutoplayState, AutoplayStatus, HomeDiscoveryMix,
            PersonalMix, PlaylistSummary, TrackRef, TrackSource,
        };
        use spite_discovery::{
            CreatedForPlaylist, DiscoveryPopularity, FreshRelease, MadeForYouKind, RadioMixResult,
            RadioSeed, RadioSource, ResolvedAlbum, SimilarArtist,
        };
        use spite_lyrics::{LyricLine, Lyrics, LyricsProvider, SyncKind};
        use spite_store::{BlocklistEntry, PlaylistFolder};

        self.state.app.auth.connected = true;
        self.state.home_loaded = true;
        self.state.discover_loaded = true;

        let make_track = |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| TrackRef {
            id: id.into(),
            uri: format!("spotify:track:{id}"),
            name: name.into(),
            artists: vec![artist.into()],
            artist_ids: vec![format!("qa-art-{}", id)],
            album_id: format!("qa-alb-{}", id),
            album_name: album.into(),
            cover_url: String::new(),
            duration_ms: dur_ms,
            explicit: false,
            source: TrackSource::Spotify,
        };

        if self
            .state
            .app
            .playback
            .current_track
            .as_ref()
            .is_none_or(|t| t.name.trim().is_empty())
        {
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
        if self.state.listening_history.is_empty()
            && let Some(tr) = self.state.app.playback.current_track.clone()
        {
            self.state.listening_history = vec![spite_core::HistoryEntry {
                track: tr,
                context_uri: Some("spotify:playlist:qa-pl-1".into()),
                played_at: 1_700_000_000,
            }];
            self.state.history_loaded = true;
        }

        if self.state.home.quick_playlists.is_empty() {
            self.state.home.quick_playlists = self.state.library.playlists.clone();
        }
        if self.state.playlist_folders.is_empty() {
            self.state.folders_loaded = true;
            self.state.playlist_folders = vec![PlaylistFolder {
                id: "qa-fld-1".into(),
                name: "Chill & Atmospheric".into(),
                sort_order: 0,
                collapsed: false,
                playlist_ids: vec!["qa-pl-1".into(), "qa-pl-2".into()],
            }];
        }
        if self.state.home.made_for_you.is_empty() {
            let mixes = vec![
                PersonalMix {
                    id: "daylist".into(),
                    kind: MadeForYouKind::Daylist,
                    title: "daylist · alt-pop afternoon".into(),
                    subtitle: "Twenty One Pilots, Tame Impala & M83".into(),
                    description: "Updated for your afternoon listening vibe".into(),
                    accent_hint: "#5c9ce6".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track("qa-dl-1", "Shy Away", "Twenty One Pilots", "Scaled And Icy", 175_000),
                        make_track("qa-dl-2", "Let It Happen", "Tame Impala", "Currents", 467_000),
                        make_track("qa-dl-3", "Midnight City", "M83", "Hurry Up, We're Dreaming", 243_000),
                    ],
                    updated_at: 1_700_000_000,
                },
                PersonalMix {
                    id: "daily-mix-1".into(),
                    kind: MadeForYouKind::DailyMix,
                    title: "Daily Mix 1".into(),
                    subtitle: "Twenty One Pilots, Foster The People, Cage The Elephant".into(),
                    description: "A daily blend built from your top tracks".into(),
                    accent_hint: "#e06c75".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track("qa-dm-1", "Chlorine", "Twenty One Pilots", "Trench", 324_000),
                        make_track("qa-dm-2", "Pumped Up Kicks", "Foster The People", "Torches", 239_000),
                    ],
                    updated_at: 1_700_000_000,
                },
                PersonalMix {
                    id: "on-repeat".into(),
                    kind: MadeForYouKind::OnRepeat,
                    title: "On Repeat".into(),
                    subtitle: "Songs you can't stop playing right now".into(),
                    description: "Your current heavy rotation".into(),
                    accent_hint: "#61afef".into(),
                    cover_urls: vec![],
                    tracks: vec![
                        make_track("qa-or-1", "Jumpsuit", "Twenty One Pilots", "Trench", 238_000),
                        make_track("qa-or-2", "Borderline", "Tame Impala", "The Slow Rush", 237_000),
                    ],
                    updated_at: 1_700_000_000,
                },
            ];
            self.state.home.made_for_you = mixes.clone();
            self.state.discover.made_for_you = mixes;
        }
        if self.state.discover.fresh_releases.is_empty() {
            self.state.discover.fresh_releases = vec![
                ResolvedAlbum {
                    release: FreshRelease {
                        release_name: "Clancy".into(),
                        artist_credit_name: "Twenty One Pilots".into(),
                        release_date: "2026-12-12".into(),
                        release_mbid: "qa-rel-1".into(),
                        ..Default::default()
                    },
                    spotify_album: Some(spite_api::SimpleAlbum {
                        id: "qa-alb-1".into(),
                        uri: "spotify:album:qa-alb-1".into(),
                        name: "Trench (Deluxe Release)".into(),
                        release_date: "2026-12-12".into(),
                        total_tracks: 14,
                        ..Default::default()
                    }),
                },
                ResolvedAlbum {
                    release: FreshRelease {
                        release_name: "Deadbeat".into(),
                        artist_credit_name: "Tame Impala".into(),
                        release_date: "2026-12-10".into(),
                        release_mbid: "qa-rel-2".into(),
                        ..Default::default()
                    },
                    spotify_album: Some(spite_api::SimpleAlbum {
                        id: "qa-alb-2".into(),
                        uri: "spotify:album:qa-alb-2".into(),
                        name: "Currents B-Sides".into(),
                        release_date: "2026-12-10".into(),
                        total_tracks: 8,
                        ..Default::default()
                    }),
                },
            ];
        }
        if self.state.album_detail.is_none() {
            let make_st = |num: u32, disc: u32, id: &str, name: &str, dur_ms: u32| {
                spite_api::SimpleTrack {
                    id: id.into(),
                    uri: format!("spotify:track:{id}"),
                    name: name.into(),
                    duration_ms: dur_ms,
                    track_number: num,
                    disc_number: disc,
                    explicit: false,
                    is_local: false,
                    artists: vec![spite_api::SimpleArtist {
                        id: "qa-art-1".into(),
                        uri: "spotify:artist:qa-art-1".into(),
                        name: "Twenty One Pilots".into(),
                    }],
                }
            };
            let album_tracks = vec![
                make_st(1, 1, "qa-t1", "Jumpsuit", 238_000),
                make_st(2, 1, "qa-t2", "Levitate", 145_000),
                make_st(3, 1, "qa-t3", "Morph", 259_000),
                make_st(4, 1, "qa-t4", "My Blood", 229_000),
                make_st(5, 1, "qa-t5", "Chlorine", 324_000),
                make_st(6, 1, "qa-t6", "Smithereens", 177_000),
                make_st(7, 1, "qa-t7", "Neon Gravestones", 240_000),
                make_st(8, 1, "qa-t8", "The Hype", 265_000),
                make_st(9, 1, "qa-t9", "Nico and the Niners", 227_000),
                make_st(10, 1, "qa-t10", "Bandito", 330_000),
            ];
            self.state.album_detail = Some(spite_api::Album {
                id: "qa-alb-1".into(),
                uri: "spotify:album:qa-alb-1".into(),
                name: "Trench".into(),
                album_type: "album".into(),
                release_date: "2018-10-05".into(),
                total_tracks: album_tracks.len() as u32,
                images: vec![],
                artists: vec![spite_api::SimpleArtist {
                    id: "qa-art-1".into(),
                    uri: "spotify:artist:qa-art-1".into(),
                    name: "Twenty One Pilots".into(),
                }],
                tracks: Some(spite_api::Paging {
                    items: album_tracks,
                    total: 10,
                    limit: 50,
                    offset: 0,
                    next: None,
                    previous: None,
                }),
                label: Some("Fueled By Ramen".into()),
            });
            self.state.album_saved = true;
        }
        if self.state.home.recently_played.is_empty() {
            self.state.home.recently_played = vec![
                make_track("qa-rec-1", "Shy Away", "Twenty One Pilots", "Scaled And Icy", 175_000),
                make_track("qa-rec-2", "After Hours", "The Weeknd", "After Hours", 361_000),
                make_track("qa-rec-3", "Instant Crush", "Daft Punk", "Random Access Memories", 337_000),
                make_track("qa-rec-4", "Midnight City", "M83", "Hurry Up, We're Dreaming", 243_000),
                make_track("qa-rec-5", "Let It Happen", "Tame Impala", "Currents", 467_000),
                make_track("qa-rec-6", "Veridis Quo", "Daft Punk", "Discovery", 345_000),
            ];
        }
        if self.state.home.top_tracks.is_empty() {
            self.state.home.top_tracks = vec![
                make_track("qa-top-1", "Jumpsuit", "Twenty One Pilots", "Trench", 238_000),
                make_track("qa-top-2", "The Less I Know The Better", "Tame Impala", "Currents", 216_000),
                make_track("qa-top-3", "Digital Love", "Daft Punk", "Discovery", 301_000),
                make_track("qa-top-4", "Blinding Lights", "The Weeknd", "After Hours", 200_000),
            ];
        }
        if self.state.home.home_mix.is_none() {
            self.state.home.home_mix = Some(HomeDiscoveryMix {
                seed_artist: "Twenty One Pilots".into(),
                source: RadioSource::Hybrid,
                tracks: vec![
                    make_track("qa-mix-1", "Borderline", "Tame Impala", "The Slow Rush", 237_000),
                    make_track("qa-mix-2", "1901", "Phoenix", "Wolfgang Amadeus Phoenix", 193_000),
                    make_track("qa-mix-3", "Helena Beat", "Foster The People", "Torches", 276_000),
                    make_track("qa-mix-4", "Do I Wanna Know?", "Arctic Monkeys", "AM", 272_000),
                    make_track("qa-mix-5", "Wait", "M83", "Hurry Up, We're Dreaming", 343_000),
                    make_track("qa-mix-6", "Touch", "Daft Punk", "Random Access Memories", 498_000),
                    make_track("qa-mix-7", "Time to Pretend", "MGMT", "Oracular Spectacular", 261_000),
                    make_track("qa-mix-8", "Lisztomania", "Phoenix", "Wolfgang Amadeus Phoenix", 241_000),
                ],
                cached_only: true,
                quota_limited: false,
            });
        }
        if self.state.home.saved_albums.is_empty() {
            self.state.home.saved_albums = vec![
                AlbumSummary {
                    id: "qa-alb-1".into(),
                    uri: "spotify:album:qa-alb-1".into(),
                    name: "Trench".into(),
                    artists: vec!["Twenty One Pilots".into()],
                    release_date: "2018-10-05".into(),
                    cover_url: String::new(),
                    total_tracks: 14,
                },
                AlbumSummary {
                    id: "qa-alb-2".into(),
                    uri: "spotify:album:qa-alb-2".into(),
                    name: "Currents".into(),
                    artists: vec!["Tame Impala".into()],
                    release_date: "2015-07-17".into(),
                    cover_url: String::new(),
                    total_tracks: 13,
                },
            ];
        }
        if self.state.home.top_artists.is_empty() {
            self.state.home.top_artists = vec![
                ArtistSummary {
                    id: "qa-art-1".into(),
                    uri: "spotify:artist:qa-art-1".into(),
                    name: "Twenty One Pilots".into(),
                    image_url: String::new(),
                    genres: vec!["alt rock".into()],
                },
                ArtistSummary {
                    id: "qa-art-2".into(),
                    uri: "spotify:artist:qa-art-2".into(),
                    name: "Tame Impala".into(),
                    image_url: String::new(),
                    genres: vec!["psychedelic pop".into()],
                },
            ];
        }
        let needs_demo_queue = self.state.app.queue.upcoming.len() < 12
            || self
                .state
                .app
                .queue
                .upcoming
                .iter()
                .any(|t| t.name.trim().is_empty())
            || self.state.app.queue.autoplay_uris.is_empty();
        if needs_demo_queue {
            let man1 = make_track("qa-q-man-1", "Chlorine", "Twenty One Pilots", "Trench", 324_000);
            let man2 = make_track("qa-q-man-2", "Shy Away", "Twenty One Pilots", "Scaled And Icy", 175_000);
            let mut upcoming = vec![man1, man2];
            for i in 1..=20 {
                upcoming.push(make_track(
                    &format!("qa-q-ctx-{i}"),
                    &format!("Album Track {i}"),
                    "Twenty One Pilots",
                    "Trench",
                    200_000 + i * 3_000,
                ));
            }
            let auto1 = make_track("qa-q-auto-1", "The Less I Know The Better", "Tame Impala", "Currents", 216_000);
            let auto2 = make_track("qa-q-auto-2", "Midnight City", "M83", "Hurry Up, We're Dreaming", 243_000);
            let a1_uri = auto1.uri.clone();
            let a2_uri = auto2.uri.clone();
            upcoming.push(auto1);
            upcoming.push(auto2);
            self.state.connect_queue = None;
            self.state.app.queue.upcoming = upcoming;
            self.state.app.queue.context_lookahead_count = 20;
            self.state.app.queue.autoplay_uris = vec![a1_uri, a2_uri];
            self.state.app.settings.autoplay_enabled = true;
            self.state.app.autoplay = AutoplayState {
                enabled: true,
                status: AutoplayStatus::Idle,
                queued_count: 2,
                last_seed: Some("Twenty One Pilots".into()),
                last_error: None,
            };
        }
        if self.state.radio_seed_artist.is_empty() {
            self.state.radio_seed_artist = "Twenty One Pilots".into();
        }
        if self.state.radio_mix.is_none() {
            let make_api_track = |id: &str, name: &str, artist: &str, album: &str, dur_ms: u32| {
                spite_api::Track {
                    id: id.into(),
                    uri: format!("spotify:track:{id}"),
                    name: name.into(),
                    duration_ms: dur_ms,
                    artists: vec![spite_api::SimpleArtist {
                        id: format!("qa-art-{id}"),
                        uri: format!("spotify:artist:qa-art-{id}"),
                        name: artist.into(),
                    }],
                    album: spite_api::SimpleAlbum {
                        id: format!("qa-alb-{id}"),
                        uri: format!("spotify:album:qa-alb-{id}"),
                        name: album.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            };
            self.state.radio_mix = Some(RadioMixResult {
                seed: RadioSeed::Artist {
                    name: "Twenty One Pilots".into(),
                },
                popularity: DiscoveryPopularity::Balanced,
                source: RadioSource::Hybrid,
                similar_artists: vec![
                    SimilarArtist {
                        mbid: "mbid-1".into(),
                        name: "Foster The People".into(),
                        total_listen_count: 900_000,
                    },
                    SimilarArtist {
                        mbid: "mbid-2".into(),
                        name: "Cage The Elephant".into(),
                        total_listen_count: 750_000,
                    },
                    SimilarArtist {
                        mbid: "mbid-3".into(),
                        name: "AJR".into(),
                        total_listen_count: 620_000,
                    },
                ],
                tracks: vec![
                    make_api_track("qa-rad-1", "Pumped Up Kicks", "Foster The People", "Torches", 239_000),
                    make_api_track("qa-rad-2", "Ain't No Rest for the Wicked", "Cage The Elephant", "Cage The Elephant", 175_000),
                    make_api_track("qa-rad-3", "Cigarette Daydreams", "Cage The Elephant", "Melophobia", 208_000),
                    make_api_track("qa-rad-4", "Sit Next to Me", "Foster The People", "Sacred Hearts Club", 243_000),
                ],
                quota_limited: false,
            });
        }
        if self.state.discover.created_for_playlists.is_empty() {
            self.state.discover.created_for_playlists = vec![
                CreatedForPlaylist {
                    identifier: "https://listenbrainz.org/playlist/qa-lb-1".into(),
                    title: "Weekly Exploration for You".into(),
                    annotation: "".into(),
                    creator: "ListenBrainz".into(),
                    date: "2026-12-14".into(),
                },
                CreatedForPlaylist {
                    identifier: "https://listenbrainz.org/playlist/qa-lb-2".into(),
                    title: "Weekly Jams for You".into(),
                    annotation: "".into(),
                    creator: "ListenBrainz".into(),
                    date: "2026-12-14".into(),
                },
            ];
        }
        if self.state.blocklist_entries.is_empty() {
            self.state.blocklist_loaded = true;
            self.state.blocklist_entries = vec![
                BlocklistEntry {
                    kind: "artist".into(),
                    target_key: "imagine dragons".into(),
                    display_name: "Imagine Dragons".into(),
                    created_at: 1_700_000_000,
                },
                BlocklistEntry {
                    kind: "track".into(),
                    target_key: "qa-blocked-track".into(),
                    display_name: "Sample Blocked Track".into(),
                    created_at: 1_700_000_000,
                },
            ];
        }
        if self.state.app.devices.is_empty() {
            self.state.app.devices = Self::qa_demo_devices();
        }
        if !self.state.local_loaded {
            let make_local = |file: &str, title: &str, artist: &str, album: &str, dur_ms: u32| {
                let p = std::path::PathBuf::from(file);
                TrackRef {
                    id: format!("local:file:{file}"),
                    uri: format!("local:file:{file}"),
                    name: title.into(),
                    artists: vec![artist.into()],
                    artist_ids: Vec::new(),
                    album_id: String::new(),
                    album_name: album.into(),
                    cover_url: String::new(),
                    duration_ms: dur_ms,
                    explicit: false,
                    source: TrackSource::Local(p),
                }
            };
            self.state.app.settings.local_music_dirs = vec![
                r"D:\Music\Lossless FLAC".to_owned(),
                r"C:\Users\maddy\Music\Live Sets".to_owned(),
            ];
            self.state.local_tracks = vec![
                make_local(
                    r"D:\Music\Lossless FLAC\Bandito (24-bit).flac",
                    "Bandito (24-bit Master)",
                    "Twenty One Pilots",
                    "Trench (FLAC)",
                    330_000,
                ),
                make_local(
                    r"D:\Music\Lossless FLAC\Let It Happen.flac",
                    "Let It Happen (Lossless)",
                    "Tame Impala",
                    "Currents (FLAC)",
                    467_000,
                ),
                make_local(
                    r"C:\Users\maddy\Music\Live Sets\Midnight City (Live).wav",
                    "Midnight City (Red Rocks Live)",
                    "M83",
                    "Live Archive (WAV)",
                    264_000,
                ),
                make_local(
                    r"C:\Users\maddy\Music\Live Sets\Veridis Quo.mp3",
                    "Veridis Quo (320kbps)",
                    "Daft Punk",
                    "Discovery",
                    345_000,
                ),
            ];
            self.state.local_loaded = true;
            self.state.local_scan_loading = false;
            self.state.app.settings.close_to_tray = true;
            self.state.app.settings.smtc_enabled = true;
            self.state.app.settings.discord_rpc_enabled = true;
            self.state.app.settings.scrobble_listenbrainz = true;
            self.state.app.settings.scrobble_lastfm = true;
            self.state.app.discord = spite_core::DiscordRpcStatus::Connected;
            self.state.app.scrobble = spite_core::ScrobbleStatus {
                listenbrainz_enabled: true,
                listenbrainz_configured: true,
                lastfm_enabled: true,
                lastfm_connected: true,
                lastfm_username: Some("maddy_scrobbles".to_owned()),
                lastfm_has_api_secret: true,
                lastfm_auth_pending: false,
                pending_retries: 0,
                total_scrobbled: 42,
                last_scrobbled_track: Some("Twenty One Pilots — Bandito".to_owned()),
                last_error: None,
            };
        }
    }

    fn qa_demo_devices() -> Vec<spite_api::ConnectDevice> {
        vec![
            spite_api::ConnectDevice {
                id: Some("qa-dev-soloist".into()),
                is_active: true,
                is_private_session: false,
                is_restricted: false,
                name: "spitefy".into(),
                kind: "Computer".into(),
                volume_percent: Some(72),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-speaker".into()),
                is_active: false,
                is_private_session: false,
                is_restricted: false,
                name: "Living Room Speaker".into(),
                kind: "Speaker".into(),
                volume_percent: Some(58),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-laptop".into()),
                is_active: false,
                is_private_session: true,
                is_restricted: false,
                name: "Work Laptop".into(),
                kind: "Computer".into(),
                volume_percent: Some(40),
                supports_volume: true,
            },
            spite_api::ConnectDevice {
                id: Some("qa-dev-car".into()),
                is_active: false,
                is_private_session: false,
                is_restricted: true,
                name: "Car Audio".into(),
                kind: "Automobile".into(),
                volume_percent: None,
                supports_volume: false,
            },
        ]
    }
}

impl SpiteApp {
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
                self.state.sleep_timer.last_track_uri = cur_uri;
            } else if cur_uri.is_some() && self.state.sleep_timer.last_track_uri != cur_uri {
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
                let right_reserve = r_gap
                    + 170.0
                    + if state.app.soloist.state == spite_soloist::SoloistState::Ready {
                        64.0
                    } else {
                        0.0
                    }
                    + if state.app.jam.is_active() { 96.0 } else { 0.0 }
                    + if loading_any { 28.0 } else { 0.0 };
                let home_btn_w = if state.app.settings.centered_search {
                    38.0
                } else {
                    0.0
                };
                let avail_for_search =
                    (rect.right() - right_reserve - ui.cursor().left() - 16.0 - home_btn_w)
                        .max(150.0);
                let max_search_w = sl.max_px.clamp(240.0, 460.0);
                let search_w = if state.app.settings.centered_search {
                    (rect.width() * 0.34).clamp(200.0, max_search_w).min(avail_for_search)
                } else {
                    (rect.width() * 0.28).clamp(180.0, 340.0).min(avail_for_search)
                };
                if state.app.settings.centered_search {
                    let ideal_pad =
                        (rect.center().x - search_w * 0.5 - home_btn_w - ui.cursor().left())
                            .max(8.0);
                    let max_pad = (avail_for_search - search_w).max(0.0);
                    ui.add_space(ideal_pad.min(max_pad));
                    let home_active = state.route == Route::Home;
                    let (h_rect, h_resp) =
                        ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                    let h_hv =
                        theme::anim_bool(ui.ctx(), h_resp.id.with("h"), h_resp.hovered(), 0.12);
                    if ui.is_rect_visible(h_rect) {
                        let p = ui.painter();
                        let fill = if home_active {
                            theme::with_alpha(accent, 0.22)
                        } else {
                            theme::glass(0.08 + 0.08 * h_hv)
                        };
                        p.circle_filled(h_rect.center(), 16.0, fill);
                        if home_active {
                            p.circle_stroke(
                                h_rect.center(),
                                15.5,
                                Stroke::new(1.0, theme::with_alpha(accent, 0.45)),
                            );
                        }
                        p.text(
                            h_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            icon::HOUSE.to_string(),
                            fonts::icon_font(15.5),
                            if home_active {
                                theme::accent_fg(accent)
                            } else {
                                theme::lerp_color(theme::text_dim(), theme::text(), h_hv)
                            },
                        );
                    }
                    if h_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if h_resp.on_hover_text("Home").clicked() {
                        state.navigate(Route::Home);
                        route_changed = true;
                    }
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
                    if state.app.jam.is_active() {
                        let (jam_lbl, jam_col) = match state.app.jam.role {
                            JamRole::HostOutput => ("Jam · Host", accent),
                            JamRole::Participant => {
                                ("Jam · Guest", Color32::from_rgb(240, 185, 65))
                            }
                            JamRole::Inactive => ("Jam", accent),
                        };
                        let jam_resp = theme::status_pill(ui, jam_lbl, jam_col)
                            .interact(egui::Sense::click());
                        if jam_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if jam_resp
                            .on_hover_text("Open Playback Routing & Jam Companion")
                            .clicked()
                        {
                            if state.drawer_open && state.drawer_tab == DrawerTab::Devices {
                                state.drawer_open = false;
                            } else {
                                state.drawer_open = true;
                                state.drawer_tab = DrawerTab::Devices;
                                reqs.push(UiRequest::RefreshDevices);
                            }
                        }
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

fn draw_jam_connect_banner(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let jam_active = state.app.jam.is_active();
    let remote_name = match &state.app.playback.target {
        PlaybackTarget::RemoteConnect { device_name, .. } => Some(device_name.clone()),
        _ => None,
    };
    let show_remote = !jam_active && remote_name.is_some() && !state.jam_banner_dismissed;
    if !jam_active && !show_remote {
        return;
    }

    let soloist_ready = state.app.soloist.state == spite_soloist::SoloistState::Ready;
    let accent_fg = theme::accent_fg(accent);
    let fill = if jam_active {
        theme::with_alpha(accent, 0.11)
    } else {
        theme::glass(0.07)
    };
    let stroke = if jam_active {
        theme::with_alpha(accent, 0.35)
    } else {
        theme::glass(0.12)
    };

    Frame::NONE
        .inner_margin(Margin {
            left: 22,
            right: 22,
            top: 6,
            bottom: 4,
        })
        .show(ui, |ui| {
            Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    widgets::row_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let glyph = if jam_active {
                            icon::USERS
                        } else {
                            icon::MONITOR_SPEAKER
                        };
                        ui.label(
                            egui::RichText::new(glyph.to_string())
                                .font(fonts::icon_font(15.5))
                                .color(accent_fg),
                        );

                        let (title, sub) = if jam_active {
                            let dev = if !state.app.jam.output_device_name.is_empty() {
                                state.app.jam.output_device_name.as_str()
                            } else {
                                remote_name.as_deref().unwrap_or("Connect")
                            };
                            let t = match state.app.jam.role {
                                JamRole::HostOutput => "Jam Host Output · spitefy Speaker".to_owned(),
                                JamRole::Participant => format!("Jam Companion · Playing on {dev}"),
                                JamRole::Inactive => "Jam Companion".to_owned(),
                            };
                            let mut cues = vec!["Autoplay paused"];
                            if state.app.jam.safe_queue_mode {
                                cues.push("Safe Queue");
                            }
                            if state.app.jam.disallows.is_restricted_participant() {
                                cues.push("Host-Controlled");
                            }
                            (t, cues.join(" · "))
                        } else {
                            let dev = remote_name.as_deref().unwrap_or("Spotify Connect");
                            (
                                format!("Playing on Spotify Connect: {dev}"),
                                "Switch audio to spitefy or enable Jam Companion".to_owned(),
                            )
                        };

                        let show_use_spitefy = if jam_active {
                            state.app.jam.role != JamRole::HostOutput
                                && soloist_ready
                                && !state.app.soloist.is_active
                        } else {
                            soloist_ready
                        };
                        let right_reserve = if jam_active {
                            184.0 + if show_use_spitefy { 108.0 } else { 0.0 }
                        } else {
                            208.0 + if show_use_spitefy { 108.0 } else { 0.0 }
                        };
                        let left_w = (ui.available_width() - right_reserve).max(90.0);
                        let (t_rect, _) = ui.allocate_exact_size(vec2(left_w, 32.0), egui::Sense::hover());
                        if ui.is_rect_visible(t_rect) {
                            let p = ui.painter();
                            let t_gal = widgets::truncate_to_width(
                                p,
                                &title,
                                fonts::semibold(13.0),
                                theme::text(),
                                left_w,
                            );
                            let s_gal = widgets::truncate_to_width(
                                p,
                                &sub,
                                fonts::regular(11.5),
                                theme::text_dim(),
                                left_w,
                            );
                            let total_h = t_gal.size().y + 1.0 + s_gal.size().y;
                            let top_y = t_rect.center().y - total_h * 0.5;
                            let t_h = t_gal.size().y;
                            let mut clip = p.clone();
                            clip.set_clip_rect(p.clip_rect().intersect(t_rect));
                            clip.galley(pos2(t_rect.left(), top_y), t_gal, theme::text());
                            clip.galley(
                                pos2(t_rect.left(), top_y + t_h + 1.0),
                                s_gal,
                                theme::text_dim(),
                            );
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if jam_active {
                                if widgets::secondary_btn(ui, "Leave Jam").clicked() {
                                    reqs.push(UiRequest::SetJamCompanion(false));
                                }
                                if widgets::secondary_btn(ui, "Devices").clicked() {
                                    state.drawer_open = true;
                                    state.drawer_tab = DrawerTab::Devices;
                                    reqs.push(UiRequest::RefreshDevices);
                                }
                                if show_use_spitefy
                                    && widgets::primary_btn(ui, "Use spitefy", accent).clicked()
                                {
                                    reqs.push(UiRequest::ActivateSoloist);
                                }
                            } else {
                                if widgets::ghost_icon_btn(
                                    ui,
                                    icon::X,
                                    14.0,
                                    26.0,
                                    "Dismiss banner",
                                )
                                .clicked()
                                {
                                    state.jam_banner_dismissed = true;
                                }
                                if widgets::secondary_btn(ui, "Devices").clicked() {
                                    state.drawer_open = true;
                                    state.drawer_tab = DrawerTab::Devices;
                                    reqs.push(UiRequest::RefreshDevices);
                                }
                                if widgets::secondary_btn(ui, "Jam Mode").clicked() {
                                    reqs.push(UiRequest::SetJamCompanion(true));
                                }
                                if show_use_spitefy
                                    && widgets::primary_btn(ui, "Use spitefy", accent).clicked()
                                {
                                    reqs.push(UiRequest::ActivateSoloist);
                                }
                            }
                        });
                    });
                });
        });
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

    if resp.changed() {
        state.search_input = state.title_search_input.clone();
    }

    if state.focus_search_box {
        resp.request_focus();
        state.focus_search_box = false;
    }

    let enter_pressed = resp.lost_focus() && inner_ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter_pressed && !state.title_search_input.trim().is_empty() {
        let q = state.title_search_input.trim().to_owned();
        state.search_input = q.clone();
        state.active_search_query = q.clone();
        state.loading_search = true;
        state.navigate(Route::Search);
        reqs.push(UiRequest::Search(q));
    }

    if !state.title_search_input.is_empty()
        && widgets::ghost_icon_btn(&mut inner_ui, icon::X, 13.0, 22.0, "Clear").clicked()
    {
        state.title_search_input.clear();
        state.search_input.clear();
        state.active_search_query.clear();
        state.loading_search = false;
        state.search = spite_core::SearchBundle::default();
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
