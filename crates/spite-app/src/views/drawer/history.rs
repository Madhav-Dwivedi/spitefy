use egui::{Align, Color32, Layout, ScrollArea, Ui, vec2};
use spite_core::PlaybackStatus;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, Route, UiState};
use crate::theme;
use crate::views::widgets;

pub(super) fn draw_history(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 34.0, |ui| {
        ui.label(fonts::rich_semibold(
            "Listening History",
            13.0,
            theme::text_dim(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                state.loading_history = true;
                reqs.push(UiRequest::LoadHistory);
            }
        });
    });
    ui.add_space(6.0);

    if state.loading_history && state.listening_history.is_empty() {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui
                .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                .0;
            widgets::paint_loader(ui, r.center(), 7.0, accent);
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                "Loading listening history…",
                12.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    if state.listening_history.is_empty() {
        ui.label(fonts::rich_regular(
            "No local listening history recorded yet. Tracks played in spitefy appear here.",
            12.5,
            theme::text_faint(),
        ));
        return;
    }

    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let cur_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let entries = state.listening_history.clone();
    let uris: Vec<String> = entries.iter().map(|e| e.track.uri.clone()).collect();

    let row_h = widgets::track_row_height();
    let total_rows = entries.len();
    ScrollArea::vertical()
        .id_salt("drawer_history_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total_rows, |ui, row_range| {
            let w = ui.available_width().max(180.0);
            for idx in row_range {
                let entry = &entries[idx];
                let tr = &entry.track;
                let is_cur = tr.uri == cur_uri;
                let row = widgets::track_row(
                    ui,
                    covers,
                    ("drawer_hist", idx, &tr.uri),
                    w,
                    None,
                    &tr.cover_url,
                    &tr.name,
                    &tr.artist_line(),
                    None,
                    tr.duration_ms,
                    is_cur,
                    is_playing,
                    !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id),
                    accent,
                    false,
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
                            track: tr.clone(),
                            playlist_ctx: None,
                        },
                    );
                }
            }
            if bottom_pad > 0.0 {
                ui.add_space(bottom_pad);
            }
        });
}
