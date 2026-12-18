//! Search results view with borderless Songs list and Artists/Albums/Playlists shelves.

use egui::{Color32, TextEdit, Ui, vec2};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{Route, UiState};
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

    ui.horizontal(|ui| {
        let edit = ui.add(
            TextEdit::singleline(&mut state.search_input)
                .desired_width(400.0)
                .hint_text("Search tracks, albums, artists, or playlists…"),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (widgets::primary_btn(ui, "Search", accent).clicked() || enter)
            && !state.search_input.trim().is_empty()
        {
            let q = state.search_input.trim().to_owned();
            state.title_search_input = q.clone();
            state.loading_search = true;
            reqs.push(UiRequest::Search(q));
        }
        if state.loading_search {
            ui.add_space(6.0);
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

    if !state.search.tracks.is_empty() {
        widgets::section_heading(ui, "Songs", None);
        ui.add_space(8.0);
        let tracks = state.search.tracks.clone();
        let width = ui.available_width();
        for (idx, tr) in tracks.iter().enumerate() {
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
                tr.uri == current_uri,
                is_saved,
                accent,
                true,
            );
            if row.play {
                reqs.push(UiRequest::PlayUri(tr.uri.clone()));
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
                state.add_to_playlist_uri = Some(tr.uri.clone());
            }
        }
        ui.add_space(24.0);
    }

    if !state.search.artists.is_empty() {
        let artists = state.search.artists.clone();
        widgets::horizontal_shelf(ui, "search_artists", "Artists", None, 224.0, |ui| {
            for artist in &artists {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_art", &artist.id),
                    156.0,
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
                }
            }
        });
        ui.add_space(24.0);
    }

    if !state.search.albums.is_empty() {
        let albums = state.search.albums.clone();
        widgets::horizontal_shelf(ui, "search_albums", "Albums", None, 242.0, |ui| {
            for alb in &albums {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_alb", &alb.id),
                    172.0,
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
                    reqs.push(UiRequest::ToggleSaveAlbum(alb.id.clone()));
                }
            }
        });
        ui.add_space(24.0);
    }

    if !state.search.playlists.is_empty() {
        let pls = state.search.playlists.clone();
        widgets::horizontal_shelf(ui, "search_playlists", "Playlists", None, 238.0, |ui| {
            for pl in &pls {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("search_pl", &pl.id),
                    172.0,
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
                }
            }
        });
    }
}
