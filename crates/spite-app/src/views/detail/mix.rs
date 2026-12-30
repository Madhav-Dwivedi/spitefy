use egui::{Color32, Ui, vec2};
use spite_core::{PersonalMix, PlaybackStatus};

use super::{format_album_runtime, hero_header, loading_row};
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::{home, widgets};

pub fn draw_mix(
    ui: &mut Ui,
    mix_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let mix = state
        .active_mix
        .as_ref()
        .filter(|m| m.id == mix_id)
        .cloned()
        .or_else(|| {
            state
                .home
                .made_for_you
                .iter()
                .chain(state.discover.made_for_you.iter())
                .find(|m| m.id == mix_id)
                .cloned()
        });
    let Some(mix) = mix else {
        if state.made_for_you_loading {
            loading_row(ui, "Building personalized mix…", accent);
        } else {
            home::empty_panel(ui, "Personalized mix is not loaded yet.");
            ui.add_space(10.0);
            if widgets::primary_btn(ui, "Build Mixes", accent).clicked() {
                state.made_for_you_loading = true;
                reqs.push(UiRequest::LoadMadeForYou {
                    force_refresh: false,
                });
            }
        }
        return;
    };

    let uris: Vec<String> = mix.tracks.iter().map(|t| t.uri.clone()).collect();
    draw_mix_header(ui, &mix, &uris, state, covers, accent, reqs);
    ui.add_space(18.0);
    draw_mix_tracks(ui, &mix, &uris, state, covers, accent, reqs);
}

fn draw_mix_header(
    ui: &mut Ui,
    mix: &PersonalMix,
    uris: &[String],
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let cover_url = mix.cover_urls.first().map(String::as_str).unwrap_or("");
    let total_ms: u64 = mix.tracks.iter().map(|t| u64::from(t.duration_ms)).sum();
    let runtime_part = if total_ms > 0 {
        format!(" · {}", format_album_runtime(total_ms))
    } else {
        String::new()
    };

    hero_header(ui, covers, cover_url, false, accent, |ui| {
        ui.label(fonts::rich_semibold(
            "MADE FOR YOU",
            11.5,
            theme::text_dim(),
        ));
        ui.label(fonts::rich_bold(&mix.title, 30.0, theme::text()));
        if !mix.subtitle.is_empty() {
            ui.label(fonts::rich_regular(&mix.subtitle, 13.5, theme::text_dim()));
        }
        if !mix.description.is_empty() {
            ui.label(fonts::rich_regular(
                &mix.description,
                12.5,
                theme::text_faint(),
            ));
        }
        ui.label(fonts::rich_regular(
            format!("{} songs{}", mix.tracks.len(), runtime_part),
            12.5,
            theme::text_faint(),
        ));
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if !uris.is_empty() && widgets::primary_btn(ui, "Play Mix", accent).clicked() {
                reqs.push(UiRequest::PlayTrackList {
                    uris: uris.to_vec(),
                    start_index: 0,
                });
            }
            if !uris.is_empty() && widgets::secondary_btn(ui, "Shuffle").clicked() {
                reqs.push(UiRequest::SetShuffle(true));
                reqs.push(UiRequest::PlayTrackList {
                    uris: uris.to_vec(),
                    start_index: widgets::random_index(uris.len()),
                });
            }
            if state.app.auth.connected
                && !uris.is_empty()
                && widgets::secondary_btn(ui, "Save as Spotify Playlist").clicked()
            {
                reqs.push(UiRequest::SaveRadioAsPlaylist {
                    name: mix.title.clone(),
                    description: (!mix.description.is_empty()).then(|| mix.description.clone()),
                    uris: uris.to_vec(),
                });
            }
            if widgets::secondary_btn(ui, "Refresh Mixes").clicked() {
                state.made_for_you_loading = true;
                reqs.push(UiRequest::LoadMadeForYou {
                    force_refresh: true,
                });
            }
        });
    });
}

fn draw_mix_tracks(
    ui: &mut Ui,
    mix: &PersonalMix,
    uris: &[String],
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if mix.tracks.is_empty() {
        home::empty_panel(ui, "No playable tracks matched this personal mix yet.");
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
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };
    let mut matched_any = false;

    for (idx, tr) in mix.tracks.iter().enumerate() {
        if !widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line(), &tr.album_name]) {
            continue;
        }
        matched_any = true;
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            ("mix_tr", &mix.id, idx, &tr.uri),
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
                    uris: uris.to_vec(),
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
    if !matched_any && !filter.is_empty() {
        home::empty_panel(ui, &format!("No mix tracks match \"{filter}\"."));
    }
}
