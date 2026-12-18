//! Library view with responsive card grids, Liked Songs table, and playlist pinning.

use egui::{Color32, Ui, vec2};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, LibraryTab, Route, UiState};
use crate::theme;
use crate::views::{arrive, home, widgets};

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 36.0, |ui| {
        ui.label(fonts::rich_bold("Your Library", 26.0, theme::text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().interact_size.y = 34.0;
            if state.app.auth.connected {
                if widgets::secondary_btn(ui, "Refresh").clicked() {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                if widgets::primary_btn(ui, "+ New Playlist", accent).clicked() {
                    state.new_playlist_name.clear();
                    state.new_playlist_desc.clear();
                    state.new_playlist_public = false;
                    state.create_playlist_open = true;
                }
            }
        });
    });
    ui.add_space(12.0);

    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (tab, label) in [
            (LibraryTab::Playlists, "Playlists"),
            (LibraryTab::SavedTracks, "Liked Songs"),
            (LibraryTab::SavedAlbums, "Albums"),
            (LibraryTab::FollowedArtists, "Artists"),
        ] {
            if widgets::chip(ui, label, state.library_tab == tab, accent).clicked() {
                state.library_tab = tab;
            }
        }
    });
    ui.add_space(16.0);

    if !state.app.auth.connected {
        home::empty_panel(ui, "Sign in with Spotify to browse and manage your library.");
        return;
    }

    if state.loading_library && !state.library_loaded {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Loading your library…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    let now = state.last_frame;
    let entered = state.page_changed_secs;
    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    match state.library_tab {
        LibraryTab::Playlists => {
            if state.library.playlists.is_empty() {
                home::empty_panel(ui, "No playlists found in your library.");
                return;
            }
            let pls: Vec<_> = state
                .library
                .playlists
                .iter()
                .filter(|p| widgets::matches_filter(&filter, &[&p.name, &p.owner_name]))
                .cloned()
                .collect();
            if pls.is_empty() {
                home::empty_panel(ui, &format!("No playlists match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 168.0, 14.0);
            for (row_idx, chunk) in pls.chunks(cols).enumerate() {
                let _ = arrive::step(ui, entered, now, row_idx);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for pl in chunk {
                        let pinned = state.is_pinned(&pl.id);
                        let sub = if pinned {
                            format!("Pinned · {} tracks", pl.track_count)
                        } else {
                            format!("{} tracks", pl.track_count)
                        };
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_pl", &pl.id),
                            card_w,
                            &pl.name,
                            &sub,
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
                ui.add_space(14.0);
            }
        }
        LibraryTab::SavedTracks => {
            if state.library.saved_tracks.is_empty() {
                home::empty_panel(ui, "No liked songs found.");
                return;
            }
            let tracks: Vec<_> = state
                .library
                .saved_tracks
                .iter()
                .filter(|t| {
                    widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
                })
                .cloned()
                .collect();
            if tracks.is_empty() {
                home::empty_panel(ui, &format!("No liked songs match \"{filter}\"."));
                return;
            }
            let width = ui.available_width();
            for (idx, tr) in tracks.iter().enumerate() {
                let row = widgets::track_row(
                    ui,
                    covers,
                    ("lib_tr", idx, &tr.uri),
                    width,
                    Some(idx),
                    &tr.cover_url,
                    &tr.name,
                    &tr.artist_line(),
                    (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                    tr.duration_ms,
                    tr.uri == current_uri,
                    state.saved_track_ids.contains(&tr.id),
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
        }
        LibraryTab::SavedAlbums => {
            if state.library.saved_albums.is_empty() {
                home::empty_panel(ui, "No saved albums found.");
                return;
            }
            let albums: Vec<_> = state
                .library
                .saved_albums
                .iter()
                .filter(|a| widgets::matches_filter(&filter, &[&a.name, &a.artists.join(" ")]))
                .cloned()
                .collect();
            if albums.is_empty() {
                home::empty_panel(ui, &format!("No saved albums match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 168.0, 14.0);
            for chunk in albums.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for alb in chunk {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_alb", &alb.id),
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
                ui.add_space(14.0);
            }
        }
        LibraryTab::FollowedArtists => {
            if state.library.followed_artists.is_empty() {
                home::empty_panel(ui, "No followed artists found.");
                return;
            }
            let artists: Vec<_> = state
                .library
                .followed_artists
                .iter()
                .filter(|a| widgets::matches_filter(&filter, &[&a.name]))
                .cloned()
                .collect();
            if artists.is_empty() {
                home::empty_panel(ui, &format!("No followed artists match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 156.0, 14.0);
            for chunk in artists.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for artist in chunk {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_art", &artist.id),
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
                ui.add_space(14.0);
            }
        }
    }
}
