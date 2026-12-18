//! Home view matching `ytm-rs` borderless shelf and Quick Picks rhythm.

use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui, vec2};
use spite_api::TimeRange;
use spite_core::{AlbumSummary, PlaylistSummary, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{arrive, widgets};

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let now = state.last_frame;
    let entered = state.page_changed_secs;

    // Header row
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(fonts::rich_bold("Home", 26.0, theme::text()));
            if state.app.auth.connected {
                let who = state
                    .app
                    .auth
                    .display_name
                    .as_deref()
                    .or(state.app.auth.user_id.as_deref())
                    .unwrap_or("Spotify Listener");
                ui.label(fonts::rich_regular(
                    format!("Welcome back, {who}"),
                    13.0,
                    theme::text_dim(),
                ));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.app.auth.connected {
                if widgets::secondary_btn(ui, "Refresh").clicked() {
                    state.loading_home = true;
                    reqs.push(UiRequest::LoadHome);
                }
            } else if widgets::primary_btn(ui, "Open Setup", accent).clicked() {
                state.navigate(Route::Setup);
            }
        });
    });
    ui.add_space(16.0);

    if !state.app.auth.connected {
        empty_panel(
            ui,
            "You are not signed in to Spotify yet. Open Setup Wizard or Settings to connect your Spotify Personal-tier app.",
        );
        return;
    }

    if state.loading_home && !state.home_loaded {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Loading your Spotify dashboard…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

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

    // Section 0: Quick Playlists shelf
    let a0 = arrive::step(ui, entered, now, 0);
    if a0.alpha > 0.01 {
        let pls: Vec<PlaylistSummary> = state.home.quick_playlists.iter().take(12).cloned().collect();
        if pls.is_empty() {
            widgets::section_heading(ui, "Quick Playlists", None);
            ui.add_space(8.0);
            empty_panel(ui, "No playlists yet. Create one in Library!");
        } else {
            widgets::horizontal_shelf(
                ui,
                "home_quick_playlists",
                "Quick Playlists",
                Some("Jump back in"),
                238.0,
                |ui| {
                    for pl in &pls {
                        let is_playing = playing_ctx == pl.uri;
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("home_pl", &pl.id),
                            172.0,
                            &pl.name,
                            &format!("{} tracks", pl.track_count),
                            &pl.cover_url,
                            false,
                            is_playing,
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
                },
            );
        }
    }
    ui.add_space(24.0);

    // Section 1: Quick Picks / Recently Played (multi-column track grid)
    let a1 = arrive::step(ui, entered, now, 1);
    if a1.alpha > 0.01 {
        widgets::section_heading(
            ui,
            "Quick Picks",
            Some("Recently played on Spotify"),
        );
        ui.add_space(10.0);
        let recent = state.home.recently_played.clone();
        if recent.is_empty() {
            empty_panel(ui, "No recently played tracks yet.");
        } else {
            let filtered: Vec<TrackRef> = recent
                .into_iter()
                .filter(|t| {
                    widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
                })
                .collect();
            if filtered.is_empty() {
                empty_panel(ui, &format!("No Quick Picks match \"{filter}\"."));
            } else {
                draw_track_columns(
                    ui,
                    &filtered,
                    8,
                    "home_recent",
                    &current_uri,
                    state,
                    covers,
                    accent,
                    reqs,
                );
            }
        }
    }
    ui.add_space(24.0);

    // Section 2: Top Tracks with range chips
    let a2 = arrive::step(ui, entered, now, 2);
    if a2.alpha > 0.01 {
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            widgets::section_heading(ui, "Your Top Tracks", None);
            ui.add_space(4.0);
            for (range, label) in [
                (TimeRange::ShortTerm, "4 Weeks"),
                (TimeRange::MediumTerm, "6 Months"),
                (TimeRange::LongTerm, "All Time"),
            ] {
                if widgets::chip(ui, label, state.top_tracks_range == range, accent).clicked() {
                    state.top_tracks_range = range;
                    reqs.push(UiRequest::LoadTopTracks(range));
                }
            }
        });
        ui.add_space(10.0);
        let top_tracks = state.home.top_tracks.clone();
        if top_tracks.is_empty() {
            empty_panel(ui, "No top tracks returned for this range.");
        } else {
            let filtered: Vec<TrackRef> = top_tracks
                .into_iter()
                .filter(|t| {
                    widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
                })
                .collect();
            if filtered.is_empty() {
                empty_panel(ui, &format!("No Top Tracks match \"{filter}\"."));
            } else {
                draw_track_columns(
                    ui,
                    &filtered,
                    10,
                    "home_top",
                    &current_uri,
                    state,
                    covers,
                    accent,
                    reqs,
                );
            }
        }
    }
    ui.add_space(24.0);

    // Section 3: Saved Albums shelf
    let a3 = arrive::step(ui, entered, now, 3);
    if a3.alpha > 0.01 {
        let albums: Vec<AlbumSummary> = state.home.saved_albums.iter().take(12).cloned().collect();
        if !albums.is_empty() {
            widgets::horizontal_shelf(
                ui,
                "home_saved_albums",
                "Saved Albums",
                Some("From your library"),
                242.0,
                |ui| {
                    for alb in &albums {
                        let is_playing = playing_ctx == alb.uri;
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("home_alb", &alb.id),
                            172.0,
                            &alb.name,
                            &alb.artists.join(", "),
                            &alb.cover_url,
                            false,
                            is_playing,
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
                },
            );
            ui.add_space(24.0);
        }
    }

    // Section 4: Top Artists circular shelf
    let a4 = arrive::step(ui, entered, now, 4);
    if a4.alpha > 0.01 && !state.home.top_artists.is_empty() {
        let artists = state.home.top_artists.clone();
        widgets::horizontal_shelf(
            ui,
            "home_top_artists",
            "Top Artists",
            Some("Your heavy rotation"),
            224.0,
            |ui| {
                for artist in artists.iter().take(12) {
                    let is_playing = playing_ctx == artist.uri;
                    let card = widgets::media_card(
                        ui,
                        covers,
                        ("home_art", &artist.id),
                        156.0,
                        &artist.name,
                        "Artist",
                        &artist.image_url,
                        true,
                        is_playing,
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
            },
        );
        ui.add_space(16.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_track_columns(
    ui: &mut Ui,
    tracks: &[TrackRef],
    limit: usize,
    salt: &str,
    current_uri: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let items: Vec<&TrackRef> = tracks.iter().take(limit).collect();
    let avail = ui.available_width();
    let cols = if avail >= 920.0 && items.len() >= 4 { 2 } else { 1 };
    if cols == 1 {
        for (idx, tr) in items.iter().enumerate() {
            handle_track_row(ui, tr, idx, salt, avail, current_uri, state, covers, accent, reqs);
        }
    } else {
        let gap = 16.0;
        let col_w = ((avail - gap) * 0.5).max(320.0);
        let half = items.len().div_ceil(2);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(col_w);
                for (idx, tr) in items[..half].iter().enumerate() {
                    handle_track_row(ui, tr, idx, salt, col_w, current_uri, state, covers, accent, reqs);
                }
            });
            ui.vertical(|ui| {
                ui.set_width(col_w);
                for (offset, tr) in items[half..].iter().enumerate() {
                    handle_track_row(
                        ui,
                        tr,
                        half + offset,
                        salt,
                        col_w,
                        current_uri,
                        state,
                        covers,
                        accent,
                        reqs,
                    );
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_track_row(
    ui: &mut Ui,
    tr: &TrackRef,
    idx: usize,
    salt: &str,
    width: f32,
    current_uri: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let is_cur = tr.uri == current_uri;
    let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
    let row = widgets::track_row(
        ui,
        covers,
        (salt, idx, &tr.uri),
        width,
        Some(idx),
        &tr.cover_url,
        &tr.name,
        &tr.artist_line(),
        (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
        tr.duration_ms,
        is_cur,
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

pub fn empty_panel(ui: &mut Ui, message: &str) {
    Frame::NONE
        .fill(theme::glass(0.04))
        .stroke(Stroke::new(1.0, theme::glass(0.08)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.label(fonts::rich_regular(message, 13.5, theme::text_dim()));
        });
}
