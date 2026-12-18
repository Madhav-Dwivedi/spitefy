//! Search results view with borderless Songs list and Artists/Albums/Playlists shelves.

use egui::{Color32, Ui, vec2};
use spite_api::SearchType;
use spite_core::PlaybackStatus;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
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
        }
        if cleared {
            state.search_input.clear();
            state.title_search_input.clear();
            state.active_search_query.clear();
            state.loading_search = false;
            state.search = spite_core::SearchBundle::default();
        }
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (widgets::primary_btn(ui, "Search", accent).clicked() || enter)
            && !state.search_input.trim().is_empty()
        {
            let q = state.search_input.trim().to_owned();
            state.title_search_input = q.clone();
            state.active_search_query = q.clone();
            state.loading_search = true;
            reqs.push(UiRequest::Search(q));
        }
        if state.loading_search {
            ui.add_space(4.0);
            let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 7.0, accent);
            ui.label(fonts::rich_regular("Searching…", 13.0, theme::text_dim()));
        }
    });
    ui.add_space(18.0);

    if !state.app.auth.connected {
        home::empty_panel(ui, "Sign in with Spotify to search the catalog.");
        return;
    }

    if state.search.query.is_empty() {
        home::empty_panel(
            ui,
            "Type a query above or press Ctrl+K to search Spotify songs, artists, albums, and playlists.",
        );
        return;
    }

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    let tracks: Vec<_> = state
        .search
        .tracks
        .iter()
        .filter(|t| widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name]))
        .cloned()
        .collect();
    if !tracks.is_empty() {
        widgets::section_heading(ui, "Songs", None);
        ui.add_space(8.0);
        let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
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
                    if is_playing {
                        reqs.push(UiRequest::Pause);
                    } else {
                        reqs.push(UiRequest::Play);
                    }
                } else {
                    reqs.push(UiRequest::PlayTrackList {
                        uris: uris.clone(),
                        start_index: idx,
                    });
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
                format!("Load more songs ({} / {})", state.search.tracks.len(), state.search.tracks_total)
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

    let artists: Vec<_> = state
        .search
        .artists
        .iter()
        .filter(|a| widgets::matches_filter(&filter, &[&a.name]))
        .cloned()
        .collect();
    if !artists.is_empty() {
        widgets::horizontal_shelf(ui, "search_artists", "Artists", None, 180.0, |ui| {
            for artist in &artists {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_art", &artist.id),
                    136.0,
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
                    let pos = card
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(ui.cursor().min);
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Artist(artist.clone()),
                    );
                }
            }
        });
        if let Some(next_off) = state.search.artists_next_offset {
            ui.add_space(6.0);
            if widgets::secondary_btn(ui, "Load more artists").clicked() && !state.loading_more {
                state.loading_more = true;
                reqs.push(UiRequest::SearchMore {
                    query: state.search.query.clone(),
                    kind: SearchType::Artist,
                    offset: next_off,
                });
            }
        }
        ui.add_space(18.0);
    }

    let albums: Vec<_> = state
        .search
        .albums
        .iter()
        .filter(|a| widgets::matches_filter(&filter, &[&a.name, &a.artists.join(" ")]))
        .cloned()
        .collect();
    if !albums.is_empty() {
        widgets::horizontal_shelf(ui, "search_albums", "Albums", None, 192.0, |ui| {
            for alb in &albums {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_alb", &alb.id),
                    148.0,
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
                    let pos = card
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(ui.cursor().min);
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Album(alb.clone()),
                    );
                }
            }
        });
        if let Some(next_off) = state.search.albums_next_offset {
            ui.add_space(6.0);
            if widgets::secondary_btn(ui, "Load more albums").clicked() && !state.loading_more {
                state.loading_more = true;
                reqs.push(UiRequest::SearchMore {
                    query: state.search.query.clone(),
                    kind: SearchType::Album,
                    offset: next_off,
                });
            }
        }
        ui.add_space(18.0);
    }

    let pls: Vec<_> = state
        .search
        .playlists
        .iter()
        .filter(|p| widgets::matches_filter(&filter, &[&p.name, &p.owner_name]))
        .cloned()
        .collect();
    if !pls.is_empty() {
        widgets::horizontal_shelf(ui, "search_playlists", "Playlists", None, 192.0, |ui| {
            for pl in &pls {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_pl", &pl.id),
                    148.0,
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
                    let pos = card
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(ui.cursor().min);
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Playlist(pl.clone()),
                    );
                }
            }
        });
        if let Some(next_off) = state.search.playlists_next_offset {
            ui.add_space(6.0);
            if widgets::secondary_btn(ui, "Load more playlists").clicked() && !state.loading_more {
                state.loading_more = true;
                reqs.push(UiRequest::SearchMore {
                    query: state.search.query.clone(),
                    kind: SearchType::Playlist,
                    offset: next_off,
                });
            }
        }
    }
}
