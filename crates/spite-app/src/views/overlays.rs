//! Power-user overlays: Ctrl+K Command Palette, Ctrl+F In-Page Filter bar, and Ctrl+, Settings sheet.

use std::path::Path;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Margin, Order, Rect,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, pos2, vec2,
};
use spite_core::PlaybackStatus;
use spite_soloist::RepeatMode;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader;
use crate::state::{DrawerTab, Route, UiState};
use crate::theme;
use crate::views::{mini_player, settings, titlebar, widgets};

#[derive(Clone)]
enum PaletteAction {
    SearchSpotify(String),
    Navigate(Route),
    ToggleNowPlaying,
    ToggleMiniPlayer,
    OpenSettingsOverlay,
    PlayPause,
    Next,
    Prev,
    ToggleShuffle,
    CycleRepeat,
    OpenDrawer(DrawerTab),
    ToggleJamCompanion,
    ToggleJamSafeQueue,
    ActivateSoloist,
    DeactivateSoloist,
    PlayUri(String),
    OpenPlaylist(String),
    OpenAlbum(String),
    OpenArtist(String),
    SetTheme(String, String),
    LoadGenreMix(String, String),
    SleepMinutes(u64),
    SleepEndOfTrack,
    SleepCancel,
    CheckForUpdates,
    ClearUpNext,
    SaveQueueAsPlaylist,
}

#[derive(Clone)]
struct PaletteEntry {
    glyph: char,
    title: String,
    subtitle: String,
    badge: &'static str,
    action: PaletteAction,
}

#[derive(Clone, PartialEq, Eq)]
struct PaletteCacheKey {
    query: String,
    is_playing: bool,
    shuffle: bool,
    repeat: u8,
    jam_companion: bool,
    jam_safe: bool,
    soloist_ready: bool,
    soloist_active: bool,
    playlists_len: usize,
    albums_len: usize,
    artists_len: usize,
    saved_tracks_len: usize,
    presets_len: usize,
    first_playlist_id: String,
}

impl PaletteCacheKey {
    fn from_state(state: &UiState) -> Self {
        Self {
            query: state.command_palette_query.trim().to_owned(),
            is_playing: state.app.playback.status == PlaybackStatus::Playing,
            shuffle: state.app.playback.shuffle,
            repeat: match state.app.playback.repeat {
                RepeatMode::Off => 0,
                RepeatMode::Context => 1,
                RepeatMode::Track => 2,
            },
            jam_companion: state.app.jam.companion_enabled,
            jam_safe: state.app.jam.safe_queue_mode,
            soloist_ready: state.app.soloist.state == spite_soloist::SoloistState::Ready,
            soloist_active: state.app.soloist.is_active,
            playlists_len: state.library.playlists.len(),
            albums_len: state.library.saved_albums.len(),
            artists_len: state.library.followed_artists.len(),
            saved_tracks_len: state.saved_tracks.len(),
            presets_len: preset::all().len(),
            first_playlist_id: state
                .library
                .playlists
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_default(),
        }
    }
}

fn cached_palette_entries(ctx: &egui::Context, state: &UiState) -> Vec<PaletteEntry> {
    let key = PaletteCacheKey::from_state(state);
    let cache_id = Id::unique("cmd_palette_cache");
    if let Some((cached_key, cached_entries)) =
        ctx.data(|d| d.get_temp::<(PaletteCacheKey, Vec<PaletteEntry>)>(cache_id))
        && cached_key == key
    {
        return cached_entries;
    }
    let entries = build_palette_entries(state);
    ctx.data_mut(|d| d.insert_temp(cache_id, (key, entries.clone())));
    entries
}

pub fn draw_command_palette(
    ctx: &egui::Context,
    state: &mut UiState,
    _covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if !state.command_palette_open {
        return;
    }

    let screen = ctx.content_rect();
    let mut close = false;

    // Dimmed backdrop scrim (stays below modal on Order::Middle)
    egui::Area::new(Id::unique("cmd_palette_scrim"))
        .order(Order::Middle)
        .movable(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_rect(screen, Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(130));
            if resp.clicked() {
                close = true;
            }
        });

    let mut chosen_action: Option<PaletteAction> = None;
    let modal_w = (screen.width() - 48.0).clamp(320.0, 580.0);
    let modal_pos = pos2(screen.center().x - modal_w * 0.5, screen.top() + 86.0);
    let app = &preset::active().app;
    let last_h_id = Id::unique("cmd_palette_last_h");
    let last_h = ctx.data(|d| d.get_temp::<f32>(last_h_id).unwrap_or(280.0));

    let area_resp = egui::Area::new(Id::unique("cmd_palette_modal"))
        .order(Order::Foreground)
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
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    let inner_w = modal_w - 26.0;
                    ui.set_width(inner_w);

                    // Top search input row
                    widgets::row_centered(ui, 34.0, |ui| {
                        fonts::inline_icon(ui, icon::SEARCH, 16.0, theme::accent_fg(accent));
                        ui.add_space(4.0);
                        let prev_q = state.command_palette_query.clone();
                        let edit = ui.add_sized(
                            vec2((inner_w - 86.0).max(160.0), 34.0),
                            TextEdit::singleline(&mut state.command_palette_query)
                                .frame(Frame::NONE)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text("Jump to playlists, tracks, themes, actions, or search…")
                                .font(fonts::regular(14.5)),
                        );
                        if state.command_palette_query != prev_q {
                            state.command_palette_selected = 0;
                        }
                        if state.command_palette_focus {
                            edit.request_focus();
                            state.command_palette_focus = false;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            theme::status_pill(ui, "Esc", theme::text_faint());
                        });
                    });

                    // Build (or reuse cached) entries AFTER TextEdit updates query so Enter uses fresh results
                    let entries = cached_palette_entries(ctx, state);
                    if entries.is_empty() {
                        state.command_palette_selected = 0;
                    } else if state.command_palette_selected >= entries.len() {
                        state.command_palette_selected = entries.len() - 1;
                    }

                    let arrow_down =
                        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
                    let arrow_up =
                        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
                    if !entries.is_empty() {
                        if arrow_down {
                            state.command_palette_selected =
                                (state.command_palette_selected + 1) % entries.len();
                        } else if arrow_up {
                            state.command_palette_selected = if state.command_palette_selected == 0
                            {
                                entries.len() - 1
                            } else {
                                state.command_palette_selected - 1
                            };
                        }
                    }
                    let enter_pressed = ctx.input(|i| i.key_pressed(Key::Enter));

                    ui.add_space(8.0);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().left()
                            ..=ui.available_rect_before_wrap().right(),
                        ui.cursor().top(),
                        Stroke::new(1.0, theme::glass(0.08)),
                    );
                    ui.add_space(6.0);

                    if entries.is_empty() {
                        ui.add_space(8.0);
                        ui.label(fonts::rich_regular(
                            "No matching commands or library items.",
                            13.0,
                            theme::text_dim(),
                        ));
                        ui.add_space(8.0);
                    } else {
                        ScrollArea::vertical()
                            .id_salt("cmd_palette_results")
                            .max_height(350.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, entry) in entries.iter().enumerate() {
                                    let selected = idx == state.command_palette_selected;
                                    let (rect, resp) =
                                        ui.allocate_exact_size(vec2(inner_w, 42.0), Sense::click());
                                    if resp.hovered() {
                                        state.command_palette_selected = idx;
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    if ui.is_rect_visible(rect) {
                                        let p = ui.painter();
                                        if selected {
                                            p.rect_filled(
                                                rect,
                                                CornerRadius::same(8),
                                                theme::with_alpha(accent, 0.16),
                                            );
                                            p.rect_stroke(
                                                rect,
                                                CornerRadius::same(8),
                                                Stroke::new(1.0, theme::with_alpha(accent, 0.40)),
                                                StrokeKind::Inside,
                                            );
                                        }
                                        fonts::paint_icon(
                                            p,
                                            pos2(rect.left() + 18.0, rect.center().y),
                                            entry.glyph,
                                            15.5,
                                            if selected {
                                                theme::accent_fg(accent)
                                            } else {
                                                theme::text_dim()
                                            },
                                        );

                                        let text_x = rect.left() + 38.0;
                                        let badge_reserve = 78.0;
                                        let row_text_w =
                                            (rect.right() - text_x - badge_reserve).max(80.0);
                                        let title_font = if selected {
                                            fonts::semibold(13.5)
                                        } else {
                                            fonts::regular(13.5)
                                        };
                                        let t_gal = widgets::truncate_to_width(
                                            p,
                                            &entry.title,
                                            title_font,
                                            theme::text(),
                                            row_text_w,
                                        );
                                        let mut row_clip = p.clone();
                                        row_clip.set_clip_rect(p.clip_rect().intersect(
                                            Rect::from_min_size(
                                                pos2(text_x, rect.top() + 2.0),
                                                vec2(row_text_w, rect.height() - 4.0),
                                            ),
                                        ));
                                        if entry.subtitle.is_empty() {
                                            row_clip.galley(
                                                pos2(
                                                    text_x,
                                                    rect.center().y - t_gal.size().y * 0.5,
                                                ),
                                                t_gal,
                                                theme::text(),
                                            );
                                        } else {
                                            let s_gal = widgets::truncate_to_width(
                                                p,
                                                &entry.subtitle,
                                                fonts::regular(11.5),
                                                theme::text_dim(),
                                                row_text_w,
                                            );
                                            let top = rect.center().y
                                                - (t_gal.size().y + 2.0 + s_gal.size().y) * 0.5;
                                            let t_h = t_gal.size().y;
                                            row_clip.galley(
                                                pos2(text_x, top),
                                                t_gal,
                                                theme::text(),
                                            );
                                            row_clip.galley(
                                                pos2(text_x, top + t_h + 2.0),
                                                s_gal,
                                                theme::text_dim(),
                                            );
                                        }

                                        p.text(
                                            pos2(rect.right() - 10.0, rect.center().y),
                                            egui::Align2::RIGHT_CENTER,
                                            entry.badge,
                                            fonts::mono(10.5),
                                            if selected {
                                                theme::accent_fg(accent)
                                            } else {
                                                theme::text_faint()
                                            },
                                        );
                                    }

                                    if resp.clicked() {
                                        chosen_action = Some(entry.action.clone());
                                    }
                                }
                                ui.add_space(4.0);
                            });
                    }

                    if chosen_action.is_none() && enter_pressed && !entries.is_empty() {
                        chosen_action =
                            Some(entries[state.command_palette_selected].action.clone());
                    }
                });
        });

    ctx.data_mut(|d| d.insert_temp(last_h_id, area_resp.response.rect.height().max(80.0)));

    if let Some(action) = chosen_action {
        execute_palette_action(ctx, state, action, reqs);
        close = true;
    }

    if close {
        state.command_palette_open = false;
    }
}

fn build_palette_entries(state: &UiState) -> Vec<PaletteEntry> {
    let q = state.command_palette_query.trim().to_owned();
    let mut out = Vec::new();

    if !q.is_empty() {
        out.push(PaletteEntry {
            glyph: icon::SEARCH,
            title: format!("Search Spotify for \"{q}\""),
            subtitle: "Search songs, albums, artists & playlists".to_owned(),
            badge: "Search",
            action: PaletteAction::SearchSpotify(q.clone()),
        });
    }

    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let nav_and_actions = [
        (
            icon::HOUSE,
            "Home",
            "Quick playlists, recent picks, top tracks",
            "Navigate",
            PaletteAction::Navigate(Route::Home),
        ),
        (
            icon::COMPASS,
            "Discover",
            "Release radar & ListenBrainz radio",
            "Navigate",
            PaletteAction::Navigate(Route::Discover),
        ),
        (
            icon::LIBRARY,
            "Library",
            "Playlists, Liked Songs, Albums & Artists",
            "Navigate",
            PaletteAction::Navigate(Route::Library),
        ),
        (
            icon::SEARCH,
            "Search Page",
            "Open full catalog search results",
            "Navigate",
            PaletteAction::Navigate(Route::Search),
        ),
        (
            icon::EXPAND,
            "Toggle Now Playing Stage",
            "Immersive shader backdrop & karaoke lyrics (L)",
            "View",
            PaletteAction::ToggleNowPlaying,
        ),
        (
            icon::MINIMIZE_2,
            "Toggle Mini Player",
            "Compact floating mini window (Ctrl+M)",
            "View",
            PaletteAction::ToggleMiniPlayer,
        ),
        (
            icon::SETTINGS,
            "Open Settings Overlay",
            "Themes, playback, Soloist & window options (Ctrl+,)",
            "View",
            PaletteAction::OpenSettingsOverlay,
        ),
        (
            icon::SPARKLES,
            "Check for Updates",
            "Check GitHub Releases for a newer spitefy version",
            "System",
            PaletteAction::CheckForUpdates,
        ),
        (
            icon::TRASH_2,
            "Clear Up Next Queue",
            "Clear user-queued tracks in Spitefy Virtual Queue",
            "Queue",
            PaletteAction::ClearUpNext,
        ),
        (
            icon::PLUS,
            "Save Queue as Playlist",
            "Save current Spotify queue tracks as a new playlist",
            "Queue",
            PaletteAction::SaveQueueAsPlaylist,
        ),
        (
            icon::REPEAT,
            "Sleep Timer: 15 minutes",
            "Pause playback automatically in 15 minutes",
            "Timer",
            PaletteAction::SleepMinutes(15),
        ),
        (
            icon::REPEAT,
            "Sleep Timer: 30 minutes",
            "Pause playback automatically in 30 minutes",
            "Timer",
            PaletteAction::SleepMinutes(30),
        ),
        (
            icon::REPEAT,
            "Sleep Timer: End of Track",
            "Pause playback when the current song finishes",
            "Timer",
            PaletteAction::SleepEndOfTrack,
        ),
        (
            icon::X,
            "Cancel Sleep Timer",
            "Turn off any active sleep timer",
            "Timer",
            PaletteAction::SleepCancel,
        ),
        (
            icon::SPARKLES,
            "Setup Wizard",
            "Spotify Client ID & Soloist configuration",
            "Navigate",
            PaletteAction::Navigate(Route::Setup),
        ),
        (
            if is_playing { icon::PAUSE } else { icon::PLAY },
            if is_playing {
                "Pause Playback"
            } else {
                "Resume Playback"
            },
            "Play or pause active Spotify playback (Space)",
            "Action",
            PaletteAction::PlayPause,
        ),
        (
            icon::SKIP_FORWARD,
            "Next Track",
            "Skip to next track in queue",
            "Action",
            PaletteAction::Next,
        ),
        (
            icon::SKIP_BACK,
            "Previous Track",
            "Go back to previous track",
            "Action",
            PaletteAction::Prev,
        ),
        (
            icon::SHUFFLE,
            "Toggle Shuffle",
            if state.app.playback.shuffle {
                "Currently On"
            } else {
                "Currently Off"
            },
            "Action",
            PaletteAction::ToggleShuffle,
        ),
        (
            icon::REPEAT,
            "Cycle Repeat Mode",
            match state.app.playback.repeat {
                RepeatMode::Off => "Currently Off",
                RepeatMode::Context => "Currently Context",
                RepeatMode::Track => "Currently Track",
            },
            "Action",
            PaletteAction::CycleRepeat,
        ),
        (
            icon::LIST_MUSIC,
            "Open Queue Drawer",
            "Inspect upcoming Connect queue",
            "Drawer",
            PaletteAction::OpenDrawer(DrawerTab::Queue),
        ),
        (
            icon::MIC_VOCAL,
            "Open Lyrics Drawer",
            "Show synced karaoke lyrics side panel",
            "Drawer",
            PaletteAction::OpenDrawer(DrawerTab::Lyrics),
        ),
        (
            icon::MONITOR_SPEAKER,
            "Open Connect Devices Drawer",
            "Switch between Soloist & Spotify Connect devices",
            "Drawer",
            PaletteAction::OpenDrawer(DrawerTab::Devices),
        ),
        (
            icon::HISTORY,
            "Open History Drawer",
            "Inspect locally cached listening history",
            "Drawer",
            PaletteAction::OpenDrawer(DrawerTab::History),
        ),
        (
            icon::USERS,
            "Toggle Jam Companion Mode",
            if state.app.jam.companion_enabled {
                "Currently On · Autoplay paused"
            } else {
                "Currently Off · Enable for shared Jam sessions"
            },
            "Jam",
            PaletteAction::ToggleJamCompanion,
        ),
        (
            icon::LIST_PLUS,
            "Toggle Jam Safe Queue Mode",
            if state.app.jam.safe_queue_mode {
                "Currently On · Track clicks queue safely"
            } else {
                "Currently Off · Track clicks play immediately"
            },
            "Jam",
            PaletteAction::ToggleJamSafeQueue,
        ),
    ];

    for (glyph, title, subtitle, badge, action) in nav_and_actions {
        if widgets::matches_filter(&q, &[title, subtitle, badge]) {
            out.push(PaletteEntry {
                glyph,
                title: title.to_owned(),
                subtitle: subtitle.to_owned(),
                badge,
                action,
            });
        }
    }

    if state.app.soloist.state == spite_soloist::SoloistState::Ready {
        let (title, sub, action) = if state.app.soloist.is_active {
            (
                "Release Local Soloist Speaker",
                "Stop anchoring playback on local spitefy device",
                PaletteAction::DeactivateSoloist,
            )
        } else {
            (
                "Switch Audio to spitefy (Soloist)",
                "Transfer Spotify playback to local spitefy speaker",
                PaletteAction::ActivateSoloist,
            )
        };
        if widgets::matches_filter(&q, &[title, sub, "devices", "soloist", "jam"]) {
            out.push(PaletteEntry {
                glyph: icon::MONITOR_SPEAKER,
                title: title.to_owned(),
                subtitle: sub.to_owned(),
                badge: "Devices",
                action,
            });
        }
    }

    // Local Library items (zero API cost)
    for pl in state
        .library
        .playlists
        .iter()
        .filter(|p| widgets::matches_filter(&q, &[&p.name, "playlist"]))
        .take(6)
    {
        out.push(PaletteEntry {
            glyph: icon::LIST_MUSIC,
            title: pl.name.clone(),
            subtitle: format!("{} tracks", pl.track_count),
            badge: "Playlist",
            action: PaletteAction::OpenPlaylist(pl.id.clone()),
        });
    }

    for alb in state
        .library
        .saved_albums
        .iter()
        .filter(|a| widgets::matches_filter(&q, &[&a.name, &a.artists.join(" "), "album"]))
        .take(4)
    {
        out.push(PaletteEntry {
            glyph: icon::DISC_3,
            title: alb.name.clone(),
            subtitle: alb.artists.join(", "),
            badge: "Album",
            action: PaletteAction::OpenAlbum(alb.id.clone()),
        });
    }

    for art in state
        .library
        .followed_artists
        .iter()
        .filter(|a| widgets::matches_filter(&q, &[&a.name, "artist"]))
        .take(4)
    {
        out.push(PaletteEntry {
            glyph: icon::USER,
            title: art.name.clone(),
            subtitle: "Artist".to_owned(),
            badge: "Artist",
            action: PaletteAction::OpenArtist(art.id.clone()),
        });
    }

    for tr in state
        .saved_tracks
        .iter()
        .filter(|t| widgets::matches_filter(&q, &[&t.name, &t.artist_line(), &t.album_name]))
        .take(5)
    {
        out.push(PaletteEntry {
            glyph: icon::MUSIC,
            title: tr.name.clone(),
            subtitle: tr.artist_line(),
            badge: "Play",
            action: PaletteAction::PlayUri(tr.uri.clone()),
        });
    }

    // Theme preset quick-switcher
    for p in preset::all()
        .iter()
        .filter(|p| widgets::matches_filter(&q, &[&p.name, &p.id, &p.blurb, "theme"]))
        .take(5)
    {
        out.push(PaletteEntry {
            glyph: icon::SPARKLES,
            title: format!("Theme: {}", p.name),
            subtitle: p.blurb.clone(),
            badge: "Theme",
            action: PaletteAction::SetTheme(p.id.clone(), p.name.clone()),
        });
    }

    let genre_cap = if q.is_empty() { 3 } else { 6 };
    for card in spite_discovery::GENRE_BROWSE_CARDS
        .iter()
        .filter(|card| {
            q.is_empty()
                || widgets::matches_filter(
                    &q,
                    &[card.title, card.subtitle, card.tag, "genre", "mix"],
                )
        })
        .take(genre_cap)
    {
        out.push(PaletteEntry {
            glyph: icon::COMPASS,
            title: format!("Genre Mix: {}", card.title),
            subtitle: card.subtitle.to_owned(),
            badge: "Genre",
            action: PaletteAction::LoadGenreMix(card.slug.to_owned(), card.title.to_owned()),
        });
    }

    out.truncate(16);
    out
}

fn execute_palette_action(
    ctx: &egui::Context,
    state: &mut UiState,
    action: PaletteAction,
    reqs: &mut Vec<UiRequest>,
) {
    match action {
        PaletteAction::SearchSpotify(query) => {
            state.now_playing_open = false;
            state.search_input = query.clone();
            state.title_search_input = query.clone();
            state.active_search_query = query.clone();
            state.loading_search = true;
            state.navigate(Route::Search);
            reqs.push(UiRequest::Search(query));
        }
        PaletteAction::Navigate(route) => {
            state.now_playing_open = false;
            match &route {
                Route::Home if !state.home_loaded => {
                    state.loading_home = true;
                    reqs.push(UiRequest::LoadHome(state.top_tracks_range));
                }
                Route::Discover if !state.discover_loaded => {
                    state.loading_discover = true;
                    reqs.push(UiRequest::LoadDiscover {
                        fresh_days: state.fresh_days,
                    });
                }
                Route::Library if !state.library_loaded => {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                _ => {}
            }
            state.navigate(route);
        }
        PaletteAction::ToggleNowPlaying => {
            state.now_playing_open = !state.now_playing_open;
            if state.now_playing_open {
                state.np_opened_at = state.last_frame;
            }
        }
        PaletteAction::ToggleMiniPlayer => {
            mini_player::toggle(ctx, state);
        }
        PaletteAction::OpenSettingsOverlay => {
            state.settings_overlay_open = true;
        }
        PaletteAction::PlayPause => {
            if state.app.playback.status == PlaybackStatus::Playing {
                reqs.push(UiRequest::Pause);
            } else {
                reqs.push(UiRequest::Play);
            }
        }
        PaletteAction::Next => reqs.push(UiRequest::Next),
        PaletteAction::Prev => reqs.push(UiRequest::Prev),
        PaletteAction::ToggleShuffle => {
            reqs.push(UiRequest::SetShuffle(!state.app.playback.shuffle));
        }
        PaletteAction::CycleRepeat => {
            let next = match state.app.playback.repeat {
                RepeatMode::Off => RepeatMode::Context,
                RepeatMode::Context => RepeatMode::Track,
                RepeatMode::Track => RepeatMode::Off,
            };
            reqs.push(UiRequest::SetRepeat(next));
        }
        PaletteAction::OpenDrawer(tab) => {
            state.now_playing_open = false;
            state.drawer_open = true;
            state.drawer_tab = tab;
            if tab == DrawerTab::Queue {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            } else if tab == DrawerTab::Devices {
                reqs.push(UiRequest::RefreshDevices);
            } else if tab == DrawerTab::History {
                state.loading_history = true;
                reqs.push(UiRequest::LoadHistory);
            }
        }
        PaletteAction::ToggleJamCompanion => {
            reqs.push(UiRequest::SetJamCompanion(!state.app.jam.companion_enabled));
        }
        PaletteAction::ToggleJamSafeQueue => {
            let next = !state.app.jam.safe_queue_mode;
            reqs.push(UiRequest::SetJamSafeQueue(next));
            state.set_toast(if next {
                "Jam Safe Queue enabled — track clicks queue instead of interrupting."
            } else {
                "Jam Safe Queue disabled."
            });
        }
        PaletteAction::ActivateSoloist => {
            reqs.push(UiRequest::ActivateSoloist);
        }
        PaletteAction::DeactivateSoloist => {
            reqs.push(UiRequest::DeactivateSoloist);
        }
        PaletteAction::PlayUri(uri) => {
            reqs.push(UiRequest::PlayUri(uri));
        }
        PaletteAction::OpenPlaylist(id) => {
            state.now_playing_open = false;
            state.loading_detail = true;
            state.navigate(Route::Playlist(id.clone()));
            reqs.push(UiRequest::LoadPlaylist(id));
        }
        PaletteAction::OpenAlbum(id) => {
            state.now_playing_open = false;
            state.loading_detail = true;
            state.navigate(Route::Album(id.clone()));
            reqs.push(UiRequest::LoadAlbum(id));
        }
        PaletteAction::OpenArtist(id) => {
            state.now_playing_open = false;
            state.loading_detail = true;
            state.navigate(Route::Artist(id.clone()));
            reqs.push(UiRequest::LoadArtist(id));
        }
        PaletteAction::SetTheme(id, name) => {
            state.app.settings.theme_id = id.clone();
            reqs.push(UiRequest::SetTheme(id));
            state.set_toast(format!("Switched theme to {name}."));
        }
        PaletteAction::LoadGenreMix(slug, title) => {
            state.now_playing_open = false;
            state.made_for_you_loading = true;
            state.pending_genre_mix_slug = Some(slug.clone());
            state.set_toast(format!("Loading {title} mix…"));
            reqs.push(UiRequest::LoadGenreMix {
                slug,
                force_refresh: false,
            });
        }
        PaletteAction::SleepMinutes(mins) => {
            state.sleep_timer.after_current_track = false;
            state.sleep_timer.last_track_uri = None;
            state.sleep_timer.end_time_secs = Some(state.last_frame + (mins * 60) as f64);
            state.set_toast(format!("Sleep timer set for {mins} minutes."));
        }
        PaletteAction::SleepEndOfTrack => {
            state.sleep_timer.end_time_secs = None;
            state.sleep_timer.after_current_track = true;
            state.sleep_timer.last_generation = state.app.playback.generation;
            state.sleep_timer.last_track_uri = state
                .app
                .playback
                .current_track
                .as_ref()
                .map(|t| t.uri.clone());
            state.set_toast("Sleep timer set for end of current track.");
        }
        PaletteAction::SleepCancel => {
            state.sleep_timer.clear();
            state.set_toast("Sleep timer cancelled.");
        }
        PaletteAction::CheckForUpdates => {
            reqs.push(UiRequest::CheckForUpdates { force: true });
        }
        PaletteAction::ClearUpNext => {
            reqs.push(UiRequest::QueueClearUpNext);
        }
        PaletteAction::SaveQueueAsPlaylist => {
            reqs.push(UiRequest::SaveQueueAsPlaylist("Spitefy Queue".to_owned()));
        }
    }
}

pub fn draw_page_filter_bar(ctx: &egui::Context, state: &mut UiState, accent: Color32) {
    if !state.page_filter_open || state.mini_player || state.now_playing_open {
        return;
    }

    let x_off = if state.drawer_open {
        -(super::drawer::DRAWER_W + 20.0)
    } else {
        -28.0
    };
    egui::Area::new(Id::unique("spite_page_filter"))
        .order(Order::Foreground)
        .movable(false)
        .anchor(egui::Align2::RIGHT_TOP, vec2(x_off, titlebar::HEIGHT + 8.0))
        .show(ctx, |ui| {
            widgets::popover_frame(&ctx.global_style())
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    widgets::row_centered(ui, 28.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        fonts::inline_icon(ui, icon::SEARCH, 14.0, theme::accent_fg(accent));
                        let edit = ui.add_sized(
                            vec2(204.0, 28.0),
                            TextEdit::singleline(&mut state.page_filter_query)
                                .frame(Frame::NONE)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text("Filter this page (Esc)")
                                .font(fonts::regular(13.0)),
                        );
                        if state.page_filter_focus {
                            edit.request_focus();
                            state.page_filter_focus = false;
                        }
                        if widgets::ghost_icon_btn(ui, icon::X, 13.0, 24.0, "Close filter (Esc)")
                            .clicked()
                        {
                            state.page_filter_open = false;
                            state.page_filter_query.clear();
                        }
                    });
                });
        });
}

pub fn draw_settings_overlay(
    ctx: &egui::Context,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if !state.settings_overlay_open || state.mini_player {
        return;
    }

    let screen = ctx.content_rect();
    let mut close = false;

    egui::Area::new(Id::unique("settings_overlay_scrim"))
        .order(Order::Middle)
        .movable(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_rect(screen, Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_black_alpha(135));
            if resp.clicked() {
                close = true;
            }
        });

    let modal_w = (screen.width() - 80.0).clamp(520.0, 960.0);
    let modal_h = (screen.height() - 80.0).clamp(400.0, 680.0);
    let modal_rect = Rect::from_center_size(screen.center(), vec2(modal_w, modal_h));
    let app = &preset::active().app;

    egui::Area::new(Id::unique("settings_overlay_modal"))
        .order(Order::Foreground)
        .movable(false)
        .fixed_pos(modal_rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(modal_rect);
            if let Some(glass) = app.glass.menu
                && shader::glass_ready()
            {
                shader::frost(
                    ui.painter(),
                    modal_rect,
                    shader::Frost {
                        look: glass,
                        radius: f32::from(theme::panel_radius()),
                        opacity: 1.0,
                        fade: 0.0,
                    },
                );
            }

            Frame::NONE
                .fill(theme::panel(if theme::light() { 0.94 } else { 0.88 }))
                .stroke(Stroke::new(1.0, theme::glass(0.14)))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    let body_w = (modal_w - 38.0).max(320.0);
                    ui.set_width(body_w);
                    ui.set_height((modal_h - 38.0).max(240.0));

                    widgets::row_centered(ui, 34.0, |ui| {
                        ui.label(fonts::rich_bold("Quick Settings", 18.0, theme::text()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::ghost_icon_btn(ui, icon::X, 15.0, 28.0, "Close (Esc)")
                                .clicked()
                            {
                                close = true;
                            }
                            ui.add_space(4.0);
                            if widgets::secondary_btn(ui, "Open Full Page").clicked() {
                                close = true;
                                state.now_playing_open = false;
                                state.navigate(Route::Settings);
                            }
                        });
                    });

                    ui.add_space(10.0);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().left()
                            ..=ui.available_rect_before_wrap().right(),
                        ui.cursor().top(),
                        Stroke::new(1.0, theme::glass(0.08)),
                    );
                    ui.add_space(10.0);

                    ScrollArea::vertical()
                        .id_salt("settings_overlay_scroll")
                        .max_height((modal_h - 92.0).max(160.0))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            settings::draw_embedded(ui, state, covers, themes_dir, accent, reqs);
                        });
                });
        });

    if close {
        state.settings_overlay_open = false;
    }
}
