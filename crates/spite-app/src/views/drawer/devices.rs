use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, ScrollArea, Stroke, Ui, vec2,
};
use spite_core::JamRole;

use crate::bridge::UiRequest;
use crate::fonts::{self, icon};
use crate::state::UiState;
use crate::theme;
use crate::views::widgets;

pub(super) fn draw_devices(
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
