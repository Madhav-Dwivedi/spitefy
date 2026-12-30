use std::path::PathBuf;

use egui::{Color32, Ui, vec2};
use spite_api::{Album, PlayOffset};
use spite_core::{PlaybackStatus, TrackRef, TrackSource};

use super::{format_album_runtime, hero_header, loading_row};
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{home, widgets};

pub fn draw_album(
    ui: &mut Ui,
    album_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(album) = state.album_detail.clone().filter(|a| a.id == album_id) else {
        if state.loading_detail {
            loading_row(ui, "Loading album…", accent);
        } else {
            home::empty_panel(ui, "Album could not be loaded.");
            ui.add_space(10.0);
            if widgets::secondary_btn(ui, "Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadAlbum(album_id.to_owned()));
            }
        }
        return;
    };

    let cover_url = album
        .images
        .first()
        .map(|i| i.url.clone())
        .unwrap_or_default();
    let album_uris: Vec<String> = album
        .tracks
        .as_ref()
        .map(|p| p.items.iter().map(|t| t.uri.clone()).collect())
        .unwrap_or_default();

    draw_album_header(
        ui,
        &album,
        &cover_url,
        &album_uris,
        state,
        covers,
        accent,
        reqs,
    );
    ui.add_space(16.0);
    draw_album_tracks(
        ui,
        &album,
        &cover_url,
        &album_uris,
        state,
        covers,
        accent,
        reqs,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_album_header(
    ui: &mut Ui,
    album: &Album,
    cover_url: &str,
    album_uris: &[String],
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let total_ms: u64 = album
        .tracks
        .as_ref()
        .map(|p| p.items.iter().map(|t| u64::from(t.duration_ms)).sum())
        .unwrap_or(0);
    let runtime_part = if total_ms > 0 {
        format!(" · {}", format_album_runtime(total_ms))
    } else {
        String::new()
    };

    hero_header(ui, covers, cover_url, false, accent, |ui| {
        ui.label(fonts::rich_semibold(
            album.album_type.to_uppercase(),
            11.5,
            theme::text_dim(),
        ));
        ui.label(fonts::rich_bold(&album.name, 30.0, theme::text()));
        widgets::row_wrapped_centered(ui, 22.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            for (i, artist) in album.artists.iter().enumerate() {
                if i > 0 {
                    ui.label(fonts::rich_regular(", ", 14.0, theme::text_dim()));
                }
                if !artist.id.is_empty() {
                    if widgets::link_label(ui, &artist.name, theme::text(), 14.0).clicked() {
                        state.loading_detail = true;
                        state.navigate(Route::Artist(artist.id.clone()));
                        reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                    }
                } else {
                    ui.label(fonts::rich_regular(&artist.name, 14.0, theme::text()));
                }
            }
        });
        ui.label(fonts::rich_regular(
            format!(
                "{} · {} songs{}",
                album.release_date,
                album.total_tracks.max(album_uris.len() as u32),
                runtime_part,
            ),
            12.5,
            theme::text_faint(),
        ));
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::primary_btn(ui, "Play Album", accent).clicked() {
                if album_uris.is_empty() {
                    reqs.push(UiRequest::PlayUri(album.uri.clone()));
                } else {
                    reqs.push(UiRequest::PlayContextWithFallback {
                        context_uri: album.uri.clone(),
                        offset: Some(PlayOffset::Position(0)),
                        fallback_uris: album_uris.to_vec(),
                        start_index: 0,
                    });
                }
            }
            if widgets::secondary_btn(ui, "Shuffle").clicked() && !album_uris.is_empty() {
                let start = widgets::random_index(album_uris.len());
                reqs.push(UiRequest::SetShuffle(true));
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: album.uri.clone(),
                    offset: Some(PlayOffset::Position(start as u32)),
                    fallback_uris: album_uris.to_vec(),
                    start_index: start,
                });
            }
            let save_lbl = if state.album_saved {
                "Saved to Library"
            } else {
                "Save Album"
            };
            if widgets::secondary_btn(ui, save_lbl).clicked() {
                reqs.push(UiRequest::ToggleSaveAlbum(album.id.clone()));
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_album_tracks(
    ui: &mut Ui,
    album: &Album,
    cover_url: &str,
    album_uris: &[String],
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(ref paging) = album.tracks else {
        home::empty_panel(ui, "No track listing available.");
        return;
    };

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let width = ui.available_width();
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };
    let max_disc = paging
        .items
        .iter()
        .map(|st| st.disc_number.max(1))
        .max()
        .unwrap_or(1);
    let mut prev_disc = 0_u32;
    let mut matched_any = false;

    for (idx, st) in paging.items.iter().enumerate() {
        let tr = TrackRef {
            id: st.id.clone(),
            uri: st.uri.clone(),
            name: st.name.clone(),
            artists: st.artists.iter().map(|a| a.name.clone()).collect(),
            artist_ids: st.artists.iter().map(|a| a.id.clone()).collect(),
            album_id: album.id.clone(),
            album_name: album.name.clone(),
            cover_url: cover_url.to_owned(),
            duration_ms: st.duration_ms,
            explicit: st.explicit,
            is_unavailable: st.is_playable == Some(false),
            source: if st.is_local {
                TrackSource::Local(PathBuf::new())
            } else {
                TrackSource::Spotify
            },
        };
        if !widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line()]) {
            continue;
        }
        matched_any = true;
        let disc = st.disc_number.max(1);
        if max_disc > 1 && disc != prev_disc {
            if prev_disc > 0 {
                ui.add_space(10.0);
            }
            widgets::row_centered(ui, 26.0, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new(icon::DISC_3.to_string())
                        .font(fonts::icon_font(13.0))
                        .color(theme::text_dim()),
                );
                ui.label(fonts::rich_semibold(
                    format!("Disc {disc}"),
                    12.5,
                    theme::text_dim(),
                ));
            });
            ui.add_space(4.0);
            prev_disc = disc;
        }

        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::album_track_row(
            ui,
            covers,
            ("alb_tr", &album.id, idx, &tr.uri),
            width,
            if st.track_number > 0 {
                st.track_number as usize
            } else {
                idx + 1
            },
            &tr.name,
            &tr.artist_line(),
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
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: album.uri.clone(),
                    offset: Some(PlayOffset::Position(idx as u32)),
                    fallback_uris: album_uris.to_vec(),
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
        } else if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: tr,
                    playlist_ctx: None,
                },
            );
        }
    }
    if !matched_any && !filter.is_empty() {
        home::empty_panel(ui, &format!("No album tracks match \"{filter}\"."));
    } else if !album.release_date.is_empty() || album.label.as_ref().is_some_and(|l| !l.is_empty())
    {
        ui.add_space(16.0);
        if !album.release_date.is_empty() {
            ui.label(fonts::rich_regular(
                &album.release_date,
                11.5,
                theme::text_faint(),
            ));
        }
        if let Some(ref label) = album.label
            && !label.is_empty()
        {
            ui.label(fonts::rich_regular(label, 11.5, theme::text_faint()));
        }
    }
}
