//! Search results view with borderless Songs list and Artists/Albums/Playlists shelves.

use std::sync::Arc;

use egui::{Color32, Ui, vec2};
use spite_api::SearchType;
use spite_core::PlaybackStatus;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, TrackSort, UiState};
use crate::theme;
use crate::views::track_table::{TableQuery, TrackList, TrackTable};
use crate::views::{home, widgets};

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    ui.label(fonts::rich_bold("Search", 26.0, theme::text()));
    ui.add_space(10.0);

    draw_search_bar(ui, state, accent, reqs);
    ui.add_space(12.0);

    let typed_q = state.search_input.trim().to_owned();
    if typed_q.is_empty() {
        draw_genre_browse_cards(ui, state, accent, reqs);
        return;
    }

    draw_scope_chips(ui, state, accent);
    ui.add_space(14.0);

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;

    if state.search_scope == 0 || state.search_scope == 1 {
        draw_local_results(
            ui,
            state,
            covers,
            accent,
            &typed_q,
            &current_uri,
            is_playing,
            reqs,
        );
    }

    if state.search_scope == 1 {
        return;
    }

    if !state.app.auth.connected {
        home::empty_panel(ui, "Sign in with Spotify to search the online catalog.");
        return;
    }

    if state.search.query.is_empty() {
        return;
    }
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    if state.search_scope == 0 || state.search_scope == 2 {
        draw_track_results(
            ui,
            state,
            covers,
            accent,
            &filter,
            &current_uri,
            is_playing,
            reqs,
        );
    }

    if matches!(state.search_scope, 0 | 3) {
        let artists: Vec<_> = state
            .search
            .artists
            .iter()
            .filter(|a| widgets::matches_filter(&filter, &[&a.name]))
            .cloned()
            .collect();
        let next_off = state.search.artists_next_offset;
        draw_search_shelf(
            ui,
            state,
            covers,
            accent,
            ShelfSpec {
                id: "search_artists",
                title: "Artists",
                min_card_w: 136.0,
                kind: SearchType::Artist,
                next_offset: next_off,
                more_label: "Load more artists",
                bottom_space: 18.0,
            },
            &artists,
            reqs,
            |ui, state, covers, artist, card_w, reqs| {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_art", &artist.id),
                    card_w,
                    &artist.name,
                    "Artist",
                    &artist.image_url,
                    true,
                    playing_ctx == artist.uri,
                    accent,
                );
                if card.play {
                    reqs.push(UiRequest::PlayUri(artist.uri.clone()));
                } else if card.open {
                    state.loading_detail = true;
                    state.navigate(Route::Artist(artist.id.clone()));
                    reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                } else if card.menu {
                    let pos = menu_pos(ui, card.menu_pos);
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Artist(artist.clone()),
                    );
                }
            },
        );
    }

    if matches!(state.search_scope, 0 | 4) {
        let albums: Vec<_> = state
            .search
            .albums
            .iter()
            .filter(|a| widgets::matches_filter(&filter, &[&a.name, &a.artists.join(" ")]))
            .cloned()
            .collect();
        let next_off = state.search.albums_next_offset;
        draw_search_shelf(
            ui,
            state,
            covers,
            accent,
            ShelfSpec {
                id: "search_albums",
                title: "Albums",
                min_card_w: 148.0,
                kind: SearchType::Album,
                next_offset: next_off,
                more_label: "Load more albums",
                bottom_space: 18.0,
            },
            &albums,
            reqs,
            |ui, state, covers, alb, card_w, reqs| {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_alb", &alb.id),
                    card_w,
                    &alb.name,
                    &alb.artists.join(", "),
                    &alb.cover_url,
                    false,
                    playing_ctx == alb.uri,
                    accent,
                );
                if card.play {
                    reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                } else if card.open {
                    state.loading_detail = true;
                    state.navigate(Route::Album(alb.id.clone()));
                    reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                } else if card.menu {
                    let pos = menu_pos(ui, card.menu_pos);
                    state.open_context_menu(ui.ctx(), pos, ContextMenuTarget::Album(alb.clone()));
                }
            },
        );
    }

    if matches!(state.search_scope, 0 | 5) {
        let pls: Vec<_> = state
            .search
            .playlists
            .iter()
            .filter(|p| widgets::matches_filter(&filter, &[&p.name, &p.owner_name]))
            .cloned()
            .collect();
        let next_off = state.search.playlists_next_offset;
        draw_search_shelf(
            ui,
            state,
            covers,
            accent,
            ShelfSpec {
                id: "search_playlists",
                title: "Playlists",
                min_card_w: 148.0,
                kind: SearchType::Playlist,
                next_offset: next_off,
                more_label: "Load more playlists",
                bottom_space: 0.0,
            },
            &pls,
            reqs,
            |ui, state, covers, pl, card_w, reqs| {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_pl", &pl.id),
                    card_w,
                    &pl.name,
                    &format!("{} tracks", pl.track_count),
                    &pl.cover_url,
                    false,
                    playing_ctx == pl.uri,
                    accent,
                );
                if card.play {
                    reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                } else if card.open {
                    state.loading_detail = true;
                    state.navigate(Route::Playlist(pl.id.clone()));
                    reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                } else if card.menu {
                    let pos = menu_pos(ui, card.menu_pos);
                    state.open_context_menu(ui.ctx(), pos, ContextMenuTarget::Playlist(pl.clone()));
                }
            },
        );
    }
}

struct ShelfSpec<'a> {
    id: &'a str,
    title: &'a str,
    min_card_w: f32,
    kind: SearchType,
    next_offset: Option<u32>,
    more_label: &'a str,
    bottom_space: f32,
}

fn menu_pos(ui: &Ui, pos: Option<egui::Pos2>) -> egui::Pos2 {
    pos.or_else(|| ui.input(|i| i.pointer.latest_pos()))
        .unwrap_or(ui.cursor().min)
}

fn draw_search_bar(ui: &mut Ui, state: &mut UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
    widgets::row_wrapped_centered(ui, 36.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let (edit, cleared) = widgets::text_input_clearable(
            ui,
            &mut state.search_input,
            400.0,
            "Search tracks, albums, artists, or playlists…",
        );
        if edit.changed() {
            state.title_search_input = state.search_input.clone();
            let trimmed = state.search_input.trim();
            if trimmed.is_empty() {
                state.search_debounce_at = None;
                state.active_search_query.clear();
                state.loading_search = false;
                state.search = spite_core::SearchBundle::default();
            } else if state.app.auth.connected {
                state.search_debounce_at = Some(state.last_frame + 0.25);
            }
        }
        if let Some(fire_at) = state.search_debounce_at {
            if state.last_frame >= fire_at {
                state.search_debounce_at = None;
                let q = state.search_input.trim().to_owned();
                if !q.is_empty() && q != state.active_search_query && state.app.auth.connected {
                    state.active_search_query = q.clone();
                    state.loading_search = true;
                    reqs.push(UiRequest::Search(q));
                }
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
        if cleared {
            state.search_input.clear();
            state.title_search_input.clear();
            state.active_search_query.clear();
            state.search_debounce_at = None;
            state.loading_search = false;
            state.search = spite_core::SearchBundle::default();
        }
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (widgets::primary_btn(ui, "Search", accent).clicked() || enter)
            && !state.search_input.trim().is_empty()
        {
            state.search_debounce_at = None;
            let q = state.search_input.trim().to_owned();
            state.title_search_input = q.clone();
            state.active_search_query = q.clone();
            if state.app.auth.connected {
                state.loading_search = true;
                reqs.push(UiRequest::Search(q));
            }
        }
        if state.loading_search {
            ui.add_space(4.0);
            let r = ui
                .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                .0;
            widgets::paint_loader(ui, r.center(), 7.0, accent);
            ui.label(fonts::rich_regular("Searching…", 13.0, theme::text_dim()));
        }
    });
}

fn draw_scope_chips(ui: &mut Ui, state: &mut UiState, accent: Color32) {
    widgets::row_wrapped_centered(ui, 30.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (idx, lbl) in [
            (0u8, "All"),
            (1u8, "Local Files"),
            (2u8, "Songs"),
            (3u8, "Artists"),
            (4u8, "Albums"),
            (5u8, "Playlists"),
        ] {
            if widgets::chip(ui, lbl, state.search_scope == idx, accent).clicked() {
                state.search_scope = idx;
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_local_results(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    typed_q: &str,
    current_uri: &str,
    is_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let matches = TrackTable::cached(
        &mut state.local_search,
        TableQuery {
            list: TrackList::Tracks(Arc::clone(&state.local_tracks)),
            filter: typed_q.to_owned(),
            sort: TrackSort::Default,
            group: None,
            show_unavailable: true,
        },
    );
    let local_hits: Vec<_> = matches
        .rows
        .iter()
        .take(12)
        .map(|row| row.track.clone())
        .collect();
    if local_hits.is_empty() {
        if state.search_scope == 1 {
            home::empty_panel(ui, &format!("No local files match \"{typed_q}\"."));
        }
        return;
    }
    widgets::section_heading(ui, "Local Files", None);
    ui.add_space(8.0);
    let width = ui.available_width();
    for (idx, tr) in local_hits.iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let row = widgets::track_row(
            ui,
            covers,
            ("search_local", idx, &tr.uri),
            width,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &tr.artist_line(),
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            false,
            accent,
            false,
        );
        if row.play {
            if is_cur {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            } else {
                reqs.push(UiRequest::PlayLocalTracks {
                    tracks: local_hits.clone(),
                    start_index: idx,
                });
            }
        } else if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: tr.clone(),
                    playlist_ctx: None,
                },
            );
        }
    }
    ui.add_space(20.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_track_results(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    filter: &str,
    current_uri: &str,
    is_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let tracks: Vec<_> = state
        .search
        .tracks
        .iter()
        .filter(|t| widgets::matches_filter(filter, &[&t.name, &t.artist_line(), &t.album_name]))
        .cloned()
        .collect();
    if tracks.is_empty() {
        return;
    }
    widgets::section_heading(ui, "Songs", None);
    ui.add_space(8.0);
    let width = ui.available_width();
    for (idx, tr) in tracks.iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            ("search_tr", idx, &tr.uri),
            width,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &tr.artist_line(),
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            is_saved,
            accent,
            true,
        );
        if row.play {
            if is_cur {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            } else {
                reqs.push(UiRequest::PlaySearchTrack(tr.clone()));
            }
        } else if row.toggle_save && !tr.id.is_empty() {
            reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
        } else if row.artist_clicked
            && let Some(aid) = tr.artist_ids.first().filter(|s| !s.is_empty())
        {
            state.loading_detail = true;
            state.navigate(Route::Artist(aid.clone()));
            reqs.push(UiRequest::LoadArtist(aid.clone()));
        } else if row.album_clicked && !tr.album_id.is_empty() {
            state.loading_detail = true;
            state.navigate(Route::Album(tr.album_id.clone()));
            reqs.push(UiRequest::LoadAlbum(tr.album_id.clone()));
        } else if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: tr.clone(),
                    playlist_ctx: None,
                },
            );
        }
    }
    if let Some(next_off) = state.search.tracks_next_offset {
        ui.add_space(8.0);
        let lbl = if state.loading_more {
            "Loading more songs…".to_owned()
        } else {
            format!(
                "Load more songs ({} / {})",
                state.search.tracks.len(),
                state.search.tracks_total
            )
        };
        if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
            state.loading_more = true;
            reqs.push(UiRequest::SearchMore {
                query: state.search.query.clone(),
                kind: SearchType::Track,
                offset: next_off,
            });
        }
    }
    ui.add_space(18.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_search_shelf<T>(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    _accent: Color32,
    spec: ShelfSpec<'_>,
    items: &[T],
    reqs: &mut Vec<UiRequest>,
    mut draw_item: impl FnMut(&mut Ui, &mut UiState, &mut CoverCache, &T, f32, &mut Vec<UiRequest>),
) {
    if items.is_empty() {
        return;
    }
    widgets::horizontal_shelf(
        ui,
        spec.id,
        spec.title,
        None,
        spec.min_card_w,
        items,
        |ui, item, card_w| draw_item(ui, state, covers, item, card_w, reqs),
    );
    if let Some(next_off) = spec.next_offset {
        ui.add_space(6.0);
        if widgets::secondary_btn(ui, spec.more_label).clicked() && !state.loading_more {
            state.loading_more = true;
            reqs.push(UiRequest::SearchMore {
                query: state.search.query.clone(),
                kind: spec.kind,
                offset: next_off,
            });
        }
    }
    if spec.bottom_space > 0.0 {
        ui.add_space(spec.bottom_space);
    }
}

fn draw_genre_browse_cards(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::section_heading(ui, "Browse Genres & Moods", None);
    ui.add_space(4.0);
    ui.label(fonts::rich_regular(
        "Click any genre or mood to generate an instant playable mix, or start typing above for live search.",
        13.0,
        theme::text_dim(),
    ));
    ui.add_space(14.0);

    let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 196.0, 12.0);
    let card_h = 94.0;
    for chunk in spite_discovery::GENRE_BROWSE_CARDS.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for card in chunk {
                let base_col =
                    Color32::from_rgb(card.accent_rgb[0], card.accent_rgb[1], card.accent_rgb[2]);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(card_w, card_h), egui::Sense::click());
                let hovered = resp.hovered();
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    let fill = if hovered {
                        theme::with_alpha(base_col, 0.34)
                    } else {
                        theme::with_alpha(base_col, 0.22)
                    };
                    p.rect_filled(rect, egui::CornerRadius::same(12), fill);
                    p.rect_stroke(
                        rect,
                        egui::CornerRadius::same(12),
                        egui::Stroke::new(
                            1.0,
                            theme::with_alpha(base_col, if hovered { 0.72 } else { 0.42 }),
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let title_pos = rect.min + vec2(14.0, 14.0);
                    p.text(
                        title_pos,
                        egui::Align2::LEFT_TOP,
                        card.title,
                        fonts::semibold(15.5),
                        theme::text(),
                    );
                    let sub_pos = rect.min + vec2(14.0, 38.0);
                    p.text(
                        sub_pos,
                        egui::Align2::LEFT_TOP,
                        card.subtitle,
                        fonts::regular(11.5),
                        theme::text_dim(),
                    );
                }
                if resp.clicked() {
                    if !state.app.auth.connected {
                        state.set_toast("Sign in with Spotify to open Genre Mixes.");
                    } else if !state.made_for_you_loading {
                        state.made_for_you_loading = true;
                        state.pending_genre_mix_slug = Some(card.slug.to_owned());
                        state.set_toast(format!("Loading {} mix…", card.title));
                        reqs.push(UiRequest::LoadGenreMix {
                            slug: card.slug.to_owned(),
                            force_refresh: false,
                        });
                    }
                }
            }
        });
        ui.add_space(12.0);
    }

    if state.made_for_you_loading {
        ui.add_space(6.0);
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui
                .allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover())
                .0;
            widgets::paint_loader(ui, r.center(), 6.5, accent);
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                "Building genre mix…",
                12.5,
                theme::text_dim(),
            ));
        });
    }
}
