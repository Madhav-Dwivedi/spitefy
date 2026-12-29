//! Right-side Queue / Lyrics / Devices sheet matching `ytm-rs` styling.

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, ScrollArea, Stroke, Ui, vec2,
};
use spite_core::{AutoplayStatus, JamRole, PlaybackStatus, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, SidebarStyle};
use crate::shader;
use crate::state::{ContextMenuTarget, DrawerTab, Route, UiState};
use crate::theme;

use super::karaoke::{self, KaraokeState};
use super::widgets;

pub const DRAWER_W: f32 = 384.0;

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    karaoke_state: &mut KaraokeState,
    accent: Color32,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let app = &preset::active().app;
    let q_look = &app.queue_look;

    let inner = ui.available_rect_before_wrap();
    match app.sidebar {
        SidebarStyle::Solid => {
            ui.painter().rect_filled(inner, 0.0, theme::surface_fill());
        }
        SidebarStyle::Glass | SidebarStyle::Floating => {
            let r_px = if app.sidebar == SidebarStyle::Floating {
                f32::from(theme::panel_radius())
            } else {
                0.0
            };
            let r = if app.sidebar == SidebarStyle::Floating {
                CornerRadius::same(theme::panel_radius())
            } else {
                CornerRadius::ZERO
            };
            if let Some(glass) = app.glass.menu.or(app.glass.bar)
                && shader::glass_ready()
            {
                shader::frost(
                    ui.painter(),
                    inner,
                    shader::Frost {
                        look: glass,
                        radius: r_px,
                        opacity: 1.0,
                        fade: 0.0,
                    },
                );
            }
            let alpha = if theme::light() {
                app.sidebar_alpha.clamp(0.38, 0.72)
            } else {
                app.sidebar_alpha.clamp(0.0, 0.72)
            };
            if alpha > 0.01 {
                ui.painter().rect_filled(inner, r, theme::panel(alpha));
            }
        }
        SidebarStyle::Transparent => {}
    }

    if app.sidebar_border > 0.0 {
        ui.painter().vline(
            inner.left(),
            inner.top() + 8.0..=inner.bottom() - 8.0,
            Stroke::new(1.0, theme::glass(app.sidebar_border)),
        );
    }

    // Universal track drop target on Queue drawer
    if state.track_drag.is_some()
        && state.drawer_tab == DrawerTab::Queue
        && ui.rect_contains_pointer(inner)
    {
        ui.painter().rect_stroke(
            inner.shrink(2.0),
            CornerRadius::same(theme::panel_radius()),
            Stroke::new(2.0, theme::with_alpha(accent, 0.85)),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released())
            && let Some(drag) = state.track_drag.take()
        {
            let count = drag.tracks.len();
            for tr in drag.tracks.into_iter().rev() {
                reqs.push(UiRequest::PlayNext(tr));
            }
            if count > 0 {
                state.set_toast(format!("Added {count} track(s) to Up Next."));
            }
        }
    }

    Frame::NONE
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            // Tab strip: Queue | Lyrics | Devices | History + Close X
            widgets::row_centered(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (tab, label) in [
                    (DrawerTab::Queue, "Queue"),
                    (DrawerTab::Lyrics, "Lyrics"),
                    (DrawerTab::Devices, "Devices"),
                    (DrawerTab::History, "History"),
                ] {
                    if widgets::chip(ui, label, state.drawer_tab == tab, accent).clicked() {
                        state.drawer_tab = tab;
                        if tab == DrawerTab::Queue {
                            state.loading_queue = true;
                            reqs.push(UiRequest::LoadQueue);
                        } else if tab == DrawerTab::Devices {
                            reqs.push(UiRequest::RefreshDevices);
                        } else if tab == DrawerTab::History
                            && !state.history_loaded
                            && !state.loading_history
                        {
                            state.loading_history = true;
                            reqs.push(UiRequest::LoadHistory);
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 28.0, "Close panel").clicked() {
                        state.drawer_open = false;
                    }
                });
            });

            ui.add_space(10.0);
            ui.painter().hline(
                inner.left() + 12.0..=inner.right() - 12.0,
                ui.cursor().top(),
                Stroke::new(1.0, theme::glass(0.08)),
            );
            ui.add_space(10.0);

            match state.drawer_tab {
                DrawerTab::Queue => {
                    draw_queue(ui, state, covers, accent, q_look, bottom_pad, reqs);
                }
                DrawerTab::Lyrics => {
                    karaoke::draw(
                        ui,
                        state,
                        karaoke_state,
                        &preset::active().lyrics,
                        accent,
                        true,
                        !theme::light(),
                        reqs,
                    );
                }
                DrawerTab::Devices => draw_devices(ui, state, accent, bottom_pad, reqs),
                DrawerTab::History => {
                    draw_history(ui, state, covers, accent, bottom_pad, reqs);
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_queue(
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

pub fn play_queue_item(items: &[TrackRef], index: usize) -> UiRequest {
    UiRequest::PlayQueueItem {
        index,
        uris: items[index..].iter().map(|t| t.uri.clone()).collect(),
    }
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

fn draw_devices(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 34.0, |ui| {
        ui.label(fonts::rich_semibold(
            "Playback Routing",
            13.5,
            theme::text_dim(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                reqs.push(UiRequest::RefreshDevices);
            }
        });
    });
    ui.add_space(10.0);

    ScrollArea::vertical()
        .id_salt("drawer_devices_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Local Soloist companion status card
            Frame::NONE
                .fill(theme::glass(0.06))
                .stroke(Stroke::new(1.0, theme::glass(0.10)))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let soloist = &state.app.soloist;
                    widgets::row_centered(ui, 24.0, |ui| {
                        ui.label(fonts::rich_semibold(
                            "Local Soloist Engine",
                            14.0,
                            theme::text(),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (lbl, col) = match soloist.state {
                                spite_soloist::SoloistState::Ready => ("Connected", accent),
                                spite_soloist::SoloistState::Starting
                                | spite_soloist::SoloistState::Downloading
                                | spite_soloist::SoloistState::Updating => {
                                    ("Starting", Color32::from_rgb(240, 185, 65))
                                }
                                spite_soloist::SoloistState::NeedsPairing => {
                                    ("Pair in Spotify", Color32::from_rgb(240, 185, 65))
                                }
                                spite_soloist::SoloistState::Error => {
                                    ("Error", Color32::from_rgb(235, 95, 95))
                                }
                                _ if soloist.installed => ("Stopped", theme::text_faint()),
                                _ => ("Not Installed", Color32::from_rgb(235, 95, 95)),
                            };
                            theme::status_pill(ui, lbl, col);
                        });
                    });
                    ui.add_space(2.0);
                    ui.label(fonts::rich_regular(
                        format!("Device: \"{}\"", soloist.device_name),
                        12.0,
                        theme::text_dim(),
                    ));
                    if !soloist.error.is_empty() {
                        ui.add_space(4.0);
                        ui.label(fonts::rich_regular(
                            &soloist.error,
                            11.5,
                            if soloist.state == spite_soloist::SoloistState::Error {
                                Color32::from_rgb(235, 95, 95)
                            } else {
                                Color32::from_rgb(240, 185, 65)
                            },
                        ));
                    }
                    ui.add_space(8.0);
                    let soloist_busy = matches!(
                        soloist.state,
                        spite_soloist::SoloistState::Downloading
                            | spite_soloist::SoloistState::Updating
                            | spite_soloist::SoloistState::Starting
                    );
                    widgets::row_wrapped_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        if soloist.state == spite_soloist::SoloistState::Ready {
                            if !soloist.is_active {
                                if widgets::primary_btn(ui, "Use Soloist", accent).clicked() {
                                    reqs.push(UiRequest::ActivateSoloist);
                                }
                            } else if widgets::secondary_btn(ui, "Release Speaker").clicked() {
                                reqs.push(UiRequest::DeactivateSoloist);
                            }
                        }
                        ui.add_enabled_ui(!soloist_busy, |ui| {
                            if soloist.installed && widgets::secondary_btn(ui, "Restart").clicked() {
                                reqs.push(UiRequest::RestartSoloist);
                            }
                            if matches!(
                                soloist.state,
                                spite_soloist::SoloistState::NeedsPairing
                                    | spite_soloist::SoloistState::Error
                            ) && widgets::secondary_btn(ui, "Reset Pairing").clicked()
                            {
                                reqs.push(UiRequest::ResetSoloistSession);
                            }
                            if !soloist.installed
                                && widgets::primary_btn(ui, "Install", accent).clicked()
                            {
                                reqs.push(UiRequest::InstallOrUpdateSoloist);
                            }
                        });
                    });
                });

            ui.add_space(10.0);

            // Spotify Jam Companion card
            Frame::NONE
                .fill(theme::glass(0.06))
                .stroke(Stroke::new(1.0, theme::glass(0.10)))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let jam = &state.app.jam;
                    widgets::row_centered(ui, 24.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(icon::USERS.to_string())
                                .font(fonts::icon_font(15.0))
                                .color(if jam.is_active() {
                                    theme::accent_fg(accent)
                                } else {
                                    theme::text_dim()
                                }),
                        );
                        ui.label(fonts::rich_semibold(
                            "Spotify Jam Companion",
                            14.0,
                            theme::text(),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (lbl, col) = match jam.role {
                                JamRole::HostOutput => ("Host Output", accent),
                                JamRole::Participant => {
                                    ("Participant", Color32::from_rgb(240, 185, 65))
                                }
                                JamRole::Inactive => ("Standby", theme::text_dim()),
                            };
                            theme::status_pill(ui, lbl, col);
                        });
                    });

                    ui.add_space(8.0);
                    widgets::row_centered(ui, 26.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let mut comp_on = state.app.jam.companion_enabled;
                        if widgets::toggle_switch(ui, &mut comp_on, accent).changed() {
                            reqs.push(UiRequest::SetJamCompanion(comp_on));
                        }
                        ui.label(fonts::rich_semibold(
                            "Jam Companion Mode",
                            13.0,
                            theme::text(),
                        ));
                    });

                    if state.app.jam.companion_enabled {
                        ui.add_space(6.0);
                        widgets::row_centered(ui, 26.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let mut safe_on = state.app.jam.safe_queue_mode;
                            if widgets::toggle_switch(ui, &mut safe_on, accent).changed() {
                                reqs.push(UiRequest::SetJamSafeQueue(safe_on));
                            }
                            ui.label(fonts::rich_regular(
                                "Queue clicks safely",
                                12.5,
                                theme::text_dim(),
                            ));
                        });
                    }

                    let show_cues = state.app.jam.is_private_session
                        || state.app.jam.smart_shuffle
                        || state.app.jam.disallows.is_restricted_participant()
                        || state.app.jam.local_queued_count > 0;
                    if show_cues {
                        ui.add_space(8.0);
                        widgets::row_wrapped_centered(ui, 24.0, |ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            if state.app.jam.is_private_session {
                                theme::status_pill(ui, "Private Session", theme::text_dim());
                            }
                            if state.app.jam.smart_shuffle {
                                theme::status_pill(ui, "Smart Shuffle", accent);
                            }
                            if state.app.jam.disallows.is_restricted_participant() {
                                theme::status_pill(
                                    ui,
                                    "Host-Controlled",
                                    Color32::from_rgb(240, 185, 65),
                                );
                            }
                            if state.app.jam.local_queued_count > 0 {
                                theme::status_pill(
                                    ui,
                                    &format!("You queued {}", state.app.jam.local_queued_count),
                                    accent,
                                );
                            }
                        });
                    }

                    ui.add_space(10.0);
                    let mut submit_invite = false;
                    widgets::row_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let input_w = (ui.available_width() - 76.0).max(110.0);
                        let resp = widgets::text_input(
                            ui,
                            &mut state.jam_invite_input,
                            input_w,
                            "https://spotify.link/... (Jam invite)",
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            submit_invite = true;
                        }
                        if widgets::secondary_btn(ui, "Join").clicked() {
                            submit_invite = true;
                        }
                    });
                    if submit_invite {
                        let raw = state.jam_invite_input.trim().to_owned();
                        if !raw.is_empty() {
                            reqs.push(UiRequest::OpenJamInviteUrl(raw));
                            state.jam_invite_input.clear();
                        }
                    }

                    ui.add_space(8.0);
                    widgets::row_wrapped_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        if widgets::secondary_btn(ui, "Open Spotify").clicked() {
                            reqs.push(UiRequest::OpenExternalUrl(
                                "https://open.spotify.com/".to_owned(),
                            ));
                        }
                        if state.app.soloist.state == spite_soloist::SoloistState::Ready
                            && !state.app.soloist.is_active
                            && widgets::primary_btn(ui, "Use spitefy Speaker", accent).clicked()
                        {
                            reqs.push(UiRequest::ActivateSoloist);
                        }
                    });

                    ui.add_space(6.0);
                    ui.label(fonts::rich_regular(
                        "Start or join a Jam in Spotify, then pick \"spitefy\" in Connect to play audio here.",
                        11.5,
                        theme::text_faint(),
                    ));
                });

            ui.add_space(14.0);
            ui.label(fonts::rich_semibold(
                "Spotify Connect Devices",
                13.5,
                theme::text_dim(),
            ));
            ui.add_space(6.0);

            if state.app.devices.is_empty() {
                ui.label(fonts::rich_regular(
                    "No active Spotify Connect devices found.",
                    12.5,
                    theme::text_faint(),
                ));
            } else {
                let transfer_disallowed = state.app.jam.disallows.transferring_playback;
                for dev in &state.app.devices {
                    let is_cur = dev.is_active;
                    let fill = if is_cur {
                        theme::with_alpha(accent, 0.14)
                    } else {
                        theme::glass(0.05)
                    };
                    let stroke = if is_cur {
                        theme::with_alpha(accent, 0.50)
                    } else {
                        theme::glass(0.08)
                    };
                    Frame::NONE
                        .fill(fill)
                        .stroke(Stroke::new(1.0, stroke))
                        .corner_radius(CornerRadius::same(theme::panel_radius()))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            widgets::row_centered(ui, 34.0, |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.label(
                                    egui::RichText::new(icon::MONITOR_SPEAKER.to_string())
                                        .font(fonts::icon_font(16.0))
                                        .color(if is_cur {
                                            theme::accent_fg(accent)
                                        } else {
                                            theme::text_dim()
                                        }),
                                );
                                ui.vertical(|ui| {
                                    ui.label(fonts::rich_semibold(
                                        widgets::ellipsis(&dev.name, 20),
                                        13.5,
                                        theme::text(),
                                    ));
                                    let sub = if dev.supports_volume {
                                        if let Some(v) = dev.volume_percent {
                                            format!("{} · Vol {}%", dev.kind, v)
                                        } else {
                                            dev.kind.clone()
                                        }
                                    } else {
                                        dev.kind.clone()
                                    };
                                    ui.label(fonts::rich_regular(sub, 11.5, theme::text_dim()));
                                    if dev.is_private_session || dev.is_restricted {
                                        ui.add_space(3.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if dev.is_private_session {
                                                theme::status_pill(
                                                    ui,
                                                    "Private",
                                                    theme::text_dim(),
                                                );
                                            }
                                            if dev.is_restricted {
                                                theme::status_pill(
                                                    ui,
                                                    "Restricted",
                                                    Color32::from_rgb(240, 185, 65),
                                                );
                                            }
                                        });
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if is_cur {
                                        theme::status_pill(ui, "Active", accent);
                                    } else if let Some(id) = dev.id.clone() {
                                        let blocked = dev.is_restricted || transfer_disallowed;
                                        let resp = ui
                                            .add_enabled_ui(!blocked, |ui| {
                                                widgets::secondary_btn(ui, "Transfer")
                                            })
                                            .inner;
                                        if blocked {
                                            resp.on_disabled_hover_text(
                                                "Transferring playback is disabled by this Jam host or device.",
                                            );
                                        } else if resp.clicked() {
                                            reqs.push(UiRequest::TransferDevice {
                                                device_id: id,
                                                play: true,
                                            });
                                        }
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            }
            if bottom_pad > 0.0 {
                ui.add_space(bottom_pad);
            }
        });
}

fn draw_history(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 34.0, |ui| {
        ui.label(fonts::rich_semibold("Listening History", 13.0, theme::text_dim()));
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
            let r = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover()).0;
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

    ScrollArea::vertical()
        .id_salt("drawer_history_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let w = ui.available_width().max(180.0);
            for (idx, entry) in entries.iter().enumerate() {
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
