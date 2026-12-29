use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, ScrollArea, Stroke, Ui, vec2};
use spite_core::{AutoplayStatus, PlaybackStatus, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::state::{ContextMenuTarget, DrawerTab, Route, UiState};
use crate::theme;
use crate::views::widgets;

use super::play_queue_item;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_queue(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    q_look: &preset::QueueLook,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 34.0, |ui| {
        ui.label(fonts::rich_semibold("Now Playing", 13.0, theme::text_dim()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            }
        });
    });
    ui.add_space(6.0);

    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let row_w = ui.available_width().max(180.0);
    if let Some(cur) = state.app.playback.current_track.clone() {
        let cur_title = if cur.name.trim().is_empty() {
            "Loading track…"
        } else {
            cur.name.as_str()
        };
        let row = widgets::track_row(
            ui,
            covers,
            ("drawer_cur", &cur.uri),
            row_w,
            None,
            &cur.cover_url,
            cur_title,
            &cur.artist_line(),
            None,
            cur.duration_ms,
            true,
            is_playing,
            state.saved_track_ids.contains(&cur.id),
            accent,
            false,
        );
        if row.play {
            if is_playing {
                reqs.push(UiRequest::Pause);
            } else {
                reqs.push(UiRequest::Play);
            }
        } else if row.artist_clicked
            && let Some(aid) = cur.artist_ids.first().filter(|s| !s.is_empty())
        {
            state.loading_detail = true;
            state.navigate(Route::Artist(aid.clone()));
            reqs.push(UiRequest::LoadArtist(aid.clone()));
        }
        if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: cur,
                    playlist_ctx: None,
                },
            );
        }
    } else {
        ui.label(fonts::rich_regular(
            "Nothing playing right now",
            13.0,
            theme::text_faint(),
        ));
    }

    ui.add_space(12.0 + q_look.current_gap);

    widgets::row_centered(ui, 30.0, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut enabled = state.app.settings.autoplay_enabled;
        if widgets::toggle_switch(ui, &mut enabled, accent).changed() {
            state.app.settings.autoplay_enabled = enabled;
            reqs.push(UiRequest::SetAutoplayEnabled(enabled));
        }
        ui.label(fonts::rich_semibold("Autoplay", 13.0, theme::text()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (lbl, col) = autoplay_status_badge(&state.app.autoplay, accent);
            theme::status_pill(ui, &lbl, col);
        });
    });

    ui.add_space(8.0);
    if state.app.jam.is_active() {
        Frame::NONE
            .fill(theme::with_alpha(accent, 0.10))
            .stroke(Stroke::new(1.0, theme::with_alpha(accent, 0.30)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                widgets::row_centered(ui, 22.0, |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(icon::USERS.to_string())
                            .font(fonts::icon_font(13.5))
                            .color(theme::accent_fg(accent)),
                    );
                    ui.label(fonts::rich_semibold(
                        "Jam Shared Queue · Autoplay paused",
                        11.5,
                        theme::text(),
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::link_label(ui, "Devices", theme::accent_fg(accent), 11.5)
                            .clicked()
                        {
                            state.drawer_tab = DrawerTab::Devices;
                            reqs.push(UiRequest::RefreshDevices);
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }
    let items: Vec<TrackRef> = if !state.app.queue.upcoming.is_empty() {
        state.app.queue.upcoming.clone()
    } else if let Some(cq) = state
        .connect_queue
        .as_ref()
        .filter(|q| !q.queue.is_empty())
    {
        cq.queue.iter().map(TrackRef::from_api_track).collect()
    } else {
        Vec::new()
    };

    let virtual_count = state.app.queue.virtual_up_next_count;
    widgets::row_centered(ui, 28.0, |ui| {
        ui.label(fonts::rich_semibold(
            if items.is_empty() {
                "Up Next".to_owned()
            } else {
                format!("Up Next ({})", items.len())
            },
            13.0,
            theme::text_dim(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if !items.is_empty() && widgets::secondary_btn(ui, "Save Playlist").clicked() {
                reqs.push(UiRequest::SaveQueueAsPlaylist("Spitefy Queue".to_owned()));
            }
            if virtual_count > 0 && widgets::secondary_btn(ui, "Clear").clicked() {
                reqs.push(UiRequest::QueueClearUpNext);
            }
        });
    });
    ui.add_space(6.0);

    if state.loading_queue && items.is_empty() {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 7.0, accent);
            ui.add_space(4.0);
            ui.label(fonts::rich_regular(
                "Loading Connect queue…",
                12.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    if items.is_empty() {
        ui.label(fonts::rich_regular(
            "Queue is empty. Play tracks or add them via the 3-dot menu.",
            12.5,
            theme::text_faint(),
        ));
        return;
    }

    let lookahead_count = state.app.queue.context_lookahead_count;
    let lookahead_start = if lookahead_count > 0 && lookahead_count <= items.len() {
        Some(items.len() - lookahead_count)
    } else {
        None
    };

    let autoplay_uris = state.app.queue.autoplay_uris.clone();
    let external_uris = state.app.jam.external_queued_uris.clone();
    let local_uris = state.app.queue.local_queued_uris.clone();
    let jam_active = state.app.jam.is_active();
    ScrollArea::vertical()
        .id_salt("drawer_queue_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let w = ui.available_width().max(180.0);
            for (idx, tr) in items.iter().enumerate() {
                if lookahead_start == Some(idx) {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    ui.label(fonts::rich_semibold(
                        "Next from Playlist / Album",
                        12.0,
                        theme::text_faint(),
                    ));
                    ui.add_space(4.0);
                }
                let is_virtual_editable = idx < virtual_count;
                let badge = if spite_core::is_local_uri(&tr.uri) {
                    Some(("Local", theme::text_dim()))
                } else if autoplay_uris.iter().any(|u| u == &tr.uri) {
                    Some(("Autoplay", accent))
                } else if external_uris.iter().any(|u| u == &tr.uri) {
                    Some(("Jam", accent))
                } else if jam_active && local_uris.iter().any(|u| u == &tr.uri) {
                    Some(("You", theme::text_dim()))
                } else {
                    None
                };
                let title = if tr.name.trim().is_empty() {
                    "Loading track…"
                } else {
                    tr.name.as_str()
                };
                let row = if is_virtual_editable {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let r = widgets::track_row(
                            ui,
                            covers,
                            ("drawer_q", idx, &tr.uri),
                            (w - 78.0).max(140.0),
                            None,
                            &tr.cover_url,
                            title,
                            &tr.artist_line(),
                            None,
                            tr.duration_ms,
                            false,
                            is_playing,
                            !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id),
                            accent,
                            false,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::ghost_icon_btn(ui, icon::X, 12.0, 22.0, "Remove").clicked()
                            {
                                reqs.push(UiRequest::QueueRemove(idx));
                            }
                            if idx + 1 < virtual_count
                                && widgets::ghost_icon_btn(
                                    ui,
                                    icon::CHEVRON_DOWN,
                                    12.0,
                                    22.0,
                                    "Move down",
                                )
                                .clicked()
                            {
                                reqs.push(UiRequest::QueueReorder {
                                    from: idx,
                                    to: idx + 1,
                                });
                            }
                            if idx > 0
                                && widgets::ghost_icon_btn(
                                    ui,
                                    icon::CHEVRON_UP,
                                    12.0,
                                    22.0,
                                    "Move up",
                                )
                                .clicked()
                            {
                                reqs.push(UiRequest::QueueReorder {
                                    from: idx,
                                    to: idx - 1,
                                });
                            }
                        });
                        r
                    })
                    .inner
                } else if let Some((badge_lbl, badge_col)) = badge {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let r = widgets::track_row(
                            ui,
                            covers,
                            ("drawer_q", idx, &tr.uri),
                            (w - 72.0).max(150.0),
                            None,
                            &tr.cover_url,
                            title,
                            &tr.artist_line(),
                            None,
                            tr.duration_ms,
                            false,
                            is_playing,
                            !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id),
                            accent,
                            false,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            theme::status_pill(ui, badge_lbl, badge_col);
                        });
                        r
                    })
                    .inner
                } else {
                    widgets::track_row(
                        ui,
                        covers,
                        ("drawer_q", idx, &tr.uri),
                        w,
                        None,
                        &tr.cover_url,
                        title,
                        &tr.artist_line(),
                        None,
                        tr.duration_ms,
                        false,
                        is_playing,
                        !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id),
                        accent,
                        false,
                    )
                };
                if row.play {
                    reqs.push(play_queue_item(&items, idx));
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


fn autoplay_status_badge(ap: &spite_core::AutoplayState, accent: Color32) -> (String, Color32) {
    match ap.status {
        AutoplayStatus::Disabled => ("Off".to_owned(), theme::text_faint()),
        AutoplayStatus::Suppressed => (
            "Paused (End of track)".to_owned(),
            Color32::from_rgb(240, 185, 65),
        ),
        AutoplayStatus::JamPaused => (
            "Paused (Jam)".to_owned(),
            Color32::from_rgb(240, 185, 65),
        ),
        AutoplayStatus::QuotaLimited => {
            ("Quota Paused".to_owned(), Color32::from_rgb(235, 95, 95))
        }
        AutoplayStatus::Buffering => ("Buffering…".to_owned(), accent),
        AutoplayStatus::Idle => {
            if !ap.enabled {
                ("Off".to_owned(), theme::text_faint())
            } else if ap.queued_count > 0 {
                (format!("Active · {} queued", ap.queued_count), accent)
            } else {
                ("Ready".to_owned(), theme::text_dim())
            }
        }
    }
}
