//! Right-side Queue / Lyrics / Devices sheet matching `ytm-rs` styling.

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, ScrollArea, Stroke, Ui, vec2};
use spite_core::{PlaybackTarget, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::state::{ContextMenuTarget, DrawerTab, Route, UiState};
use crate::theme;

use super::karaoke::{self, KaraokeState};
use super::widgets;

pub const DRAWER_W: f32 = 360.0;

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    karaoke_state: &mut KaraokeState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let app = &preset::active().app;
    let q_look = &app.queue_look;

    let inner = ui.available_rect_before_wrap();
    Frame::NONE
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            // Tab strip: Queue | Lyrics | Devices + Close X
            widgets::row_centered(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (tab, label) in [
                    (DrawerTab::Queue, "Queue"),
                    (DrawerTab::Lyrics, "Lyrics"),
                    (DrawerTab::Devices, "Devices"),
                ] {
                    if widgets::chip(ui, label, state.drawer_tab == tab, accent).clicked() {
                        state.drawer_tab = tab;
                        if tab == DrawerTab::Queue {
                            state.loading_queue = true;
                            reqs.push(UiRequest::LoadQueue);
                        } else if tab == DrawerTab::Devices {
                            reqs.push(UiRequest::RefreshDevices);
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
                DrawerTab::Queue => draw_queue(ui, state, covers, accent, q_look, reqs),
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
                DrawerTab::Devices => draw_devices(ui, state, accent, reqs),
            }
        });
}

fn draw_queue(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    q_look: &preset::QueueLook,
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

    let row_w = ui.available_width().max(180.0);
    if let Some(cur) = state.app.playback.current_track.clone() {
        let row = widgets::track_row(
            ui,
            covers,
            ("drawer_cur", &cur.uri),
            row_w,
            None,
            &cur.cover_url,
            &cur.name,
            &cur.artist_line(),
            None,
            cur.duration_ms,
            true,
            state.saved_track_ids.contains(&cur.id),
            accent,
            false,
        );
        if row.artist_clicked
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
    ui.label(fonts::rich_semibold("Up Next", 13.0, theme::text_dim()));
    ui.add_space(6.0);

    if state.loading_queue {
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

    let items: Vec<_> = state
        .connect_queue
        .as_ref()
        .map(|q| q.queue.clone())
        .unwrap_or_default();

    if items.is_empty() {
        ui.label(fonts::rich_regular(
            "Queue is empty. Play tracks or add them via the 3-dot menu.",
            12.5,
            theme::text_faint(),
        ));
        return;
    }

    ScrollArea::vertical()
        .id_salt("drawer_queue_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let w = ui.available_width().max(180.0);
            for (idx, track) in items.iter().enumerate() {
                let cover_url = track
                    .album
                    .images
                    .first()
                    .map(|i| i.url.as_str())
                    .unwrap_or("");
                let artists: Vec<&str> = track.artists.iter().map(|a| a.name.as_str()).collect();
                let row = widgets::track_row(
                    ui,
                    covers,
                    ("drawer_q", idx, &track.uri),
                    w,
                    None,
                    cover_url,
                    &track.name,
                    &artists.join(", "),
                    None,
                    track.duration_ms,
                    false,
                    state.saved_track_ids.contains(&track.id),
                    accent,
                    false,
                );
                if row.play {
                    reqs.push(UiRequest::PlayUri(track.uri.clone()));
                } else if row.artist_clicked
                    && let Some(aid) = track.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty())
                {
                    state.loading_detail = true;
                    state.navigate(Route::Artist(aid.clone()));
                    reqs.push(UiRequest::LoadArtist(aid));
                } else if row.menu {
                    let pos = row
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(row.rect.center());
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Track {
                            track: TrackRef::from_api_track(track),
                            playlist_ctx: None,
                        },
                    );
                }
            }
        });
}

fn draw_devices(ui: &mut Ui, state: &UiState, accent: Color32, reqs: &mut Vec<UiRequest>) {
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

    // Local Soloist companion status card
    Frame::NONE
        .fill(theme::glass(0.06))
        .stroke(Stroke::new(1.0, theme::glass(0.10)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            let soloist = &state.app.soloist;
            widgets::row_centered(ui, 24.0, |ui| {
                ui.label(fonts::rich_semibold("Local Soloist Engine", 14.0, theme::text()));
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
            ui.add_space(8.0);
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                if soloist.state == spite_soloist::SoloistState::Ready
                    && state.app.playback.target != PlaybackTarget::Soloist
                    && widgets::primary_btn(ui, "Use Soloist", accent).clicked()
                {
                    reqs.push(UiRequest::ActivateSoloist);
                }
                if soloist.installed && widgets::secondary_btn(ui, "Restart").clicked() {
                    reqs.push(UiRequest::RestartSoloist);
                }
                if !soloist.installed && widgets::primary_btn(ui, "Install", accent).clicked() {
                    reqs.push(UiRequest::InstallOrUpdateSoloist);
                }
            });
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
        ScrollArea::vertical()
            .id_salt("drawer_devices_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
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
                                        widgets::ellipsis(&dev.name, 22),
                                        13.5,
                                        theme::text(),
                                    ));
                                    ui.label(fonts::rich_regular(
                                        &dev.kind,
                                        11.5,
                                        theme::text_dim(),
                                    ));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if is_cur {
                                        theme::status_pill(ui, "Active", accent);
                                    } else if let Some(id) = dev.id.clone()
                                        && widgets::secondary_btn(ui, "Transfer").clicked()
                                    {
                                        reqs.push(UiRequest::TransferDevice {
                                            device_id: id,
                                            play: true,
                                        });
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }
}
