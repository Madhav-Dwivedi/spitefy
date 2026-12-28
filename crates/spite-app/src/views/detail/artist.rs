use egui::{Color32, Ui, vec2};
use spite_core::{ArtistDetail, PlaybackStatus, TrackRef};

use super::{hero_header, loading_row};
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{discover, home, widgets};

pub fn draw_artist(
    ui: &mut Ui,
    artist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(detail) = state
        .artist_detail
        .clone()
        .filter(|d| d.artist.id == artist_id)
    else {
        if state.loading_detail {
            loading_row(ui, "Loading artist…", accent);
        } else {
            home::empty_panel(ui, "Artist could not be loaded.");
            ui.add_space(10.0);
            if widgets::secondary_btn(ui, "Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadArtist(artist_id.to_owned()));
            }
        }
        return;
    };

    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    draw_artist_header(ui, &detail, state, covers, accent, reqs);
    ui.add_space(22.0);
    draw_artist_top_tracks(ui, &detail, &filter, state, covers, accent, reqs);
    ui.add_space(24.0);
    draw_artist_releases(ui, &detail, &filter, state, covers, accent, reqs);
    if !detail.similar_artists.is_empty() {
        ui.add_space(24.0);
        draw_similar_artists(ui, &detail, state, covers, accent, reqs);
    }
}

fn draw_artist_header(
    ui: &mut Ui,
    detail: &ArtistDetail,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    hero_header(ui, covers, &detail.artist.image_url, true, accent, |ui| {
        ui.label(fonts::rich_semibold("ARTIST", 11.5, theme::text_dim()));
        ui.label(fonts::rich_bold(&detail.artist.name, 32.0, theme::text()));
        if !detail.artist.genres.is_empty() {
            ui.label(fonts::rich_regular(
                detail.artist.genres.join(" · "),
                13.0,
                theme::text_dim(),
            ));
        }
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::primary_btn(ui, "Play Artist", accent).clicked() {
                reqs.push(UiRequest::PlayUri(detail.artist.uri.clone()));
            }
            let follow_lbl = if detail.following {
                "Following"
            } else {
                "Follow"
            };
            if widgets::secondary_btn(ui, follow_lbl).clicked() {
                reqs.push(UiRequest::ToggleFollowArtist(detail.artist.id.clone()));
            }
            if widgets::secondary_btn(ui, "Artist Radio").clicked() {
                discover::start_radio(
                    state,
                    spite_discovery::RadioSeed::Artist {
                        name: detail.artist.name.clone(),
                    },
                    false,
                    reqs,
                );
            }
        });
    });
}

fn draw_artist_top_tracks(
    ui: &mut Ui,
    detail: &ArtistDetail,
    filter: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::section_heading(ui, "Popular Tracks", None);
    ui.add_space(8.0);

    if detail.top_tracks.is_empty() {
        home::empty_panel(ui, "No top tracks found for this artist.");
        return;
    }

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let width = ui.available_width();
    let filtered_tracks: Vec<&TrackRef> = detail
        .top_tracks
        .iter()
        .filter(|tr| {
            widgets::matches_filter(filter, &[&tr.name, &tr.artist_line(), &tr.album_name])
        })
        .collect();
    if filtered_tracks.is_empty() {
        home::empty_panel(ui, &format!("No tracks match \"{filter}\"."));
        return;
    }

    let uris: Vec<String> = filtered_tracks.iter().map(|tr| tr.uri.clone()).collect();
    for (idx, tr) in filtered_tracks.iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            ("art_tr", &detail.artist.id, idx, &tr.uri),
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
                    track: (*tr).clone(),
                    playlist_ctx: None,
                },
            );
        }
    }
}

fn draw_artist_releases(
    ui: &mut Ui,
    detail: &ArtistDetail,
    filter: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::section_heading(ui, "Releases", None);
    ui.add_space(10.0);

    if detail.albums.is_empty() {
        home::empty_panel(ui, "No releases returned.");
        return;
    }

    let filtered_albs: Vec<_> = detail
        .albums
        .iter()
        .filter(|a| widgets::matches_filter(filter, &[&a.name, &a.release_date]))
        .collect();
    if filtered_albs.is_empty() {
        home::empty_panel(ui, &format!("No releases match \"{filter}\"."));
        return;
    }

    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 168.0, 14.0);
    for chunk in filtered_albs.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            for alb in chunk {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("art_alb", &alb.id),
                    card_w,
                    &alb.name,
                    &alb.release_date,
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
                        ContextMenuTarget::Album((*alb).clone()),
                    );
                }
            }
        });
        ui.add_space(14.0);
    }
}

fn draw_similar_artists(
    ui: &mut Ui,
    detail: &ArtistDetail,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    ui.label(fonts::rich_semibold("Fans Also Like", 18.0, theme::text()));
    ui.add_space(10.0);

    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 160.0, 14.0);
    for chunk in detail.similar_artists.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            for art in chunk {
                let card = widgets::media_card(
                    ui,
                    covers,
                    ("sim_art", &art.id),
                    card_w,
                    &art.name,
                    "Artist",
                    &art.image_url,
                    true,
                    playing_ctx == art.uri,
                    accent,
                );
                if card.play {
                    reqs.push(UiRequest::PlayUri(art.uri.clone()));
                } else if card.open {
                    state.loading_detail = true;
                    state.navigate(Route::Artist(art.id.clone()));
                    reqs.push(UiRequest::LoadArtist(art.id.clone()));
                } else if card.menu {
                    let pos = card
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(ui.cursor().min);
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Artist(art.clone()),
                    );
                }
            }
        });
        ui.add_space(14.0);
    }
}
