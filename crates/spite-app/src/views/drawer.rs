use egui::{CornerRadius, Margin, RichText, Stroke, pos2};
use spite_core::TrackRef;
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{DrawerTab, UiState};
use crate::theme::{DARK, accent_button, draw_cover, format_ms, status_pill};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [pos2(rect.left(), rect.top()), pos2(rect.left(), rect.bottom())],
        Stroke::new(1.0, DARK.border),
    );

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui
            .selectable_label(state.drawer_tab == DrawerTab::Queue, "Queue")
            .clicked()
        {
            state.drawer_tab = DrawerTab::Queue;
            state.loading_queue = true;
            reqs.push(UiRequest::LoadQueue);
        }
        if ui
            .selectable_label(state.drawer_tab == DrawerTab::Devices, "Devices")
            .clicked()
        {
            state.drawer_tab = DrawerTab::Devices;
            reqs.push(UiRequest::RefreshDevices);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("✕").clicked() {
                state.drawer_open = false;
            }
        });
    });
    ui.separator();

    match state.drawer_tab {
        DrawerTab::Queue => draw_queue(ui, state, covers, reqs),
        DrawerTab::Devices => draw_devices(ui, state, reqs),
    }
}

fn draw_queue(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Playback Queue").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Refresh").clicked() && state.app.auth.connected {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            }
        });
    });
    ui.add_space(6.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        if !state.app.queue.upcoming.is_empty() {
            ui.label(
                RichText::new("Soloist Upcoming Queue")
                    .size(12.0)
                    .color(DARK.text_muted),
            );
            ui.add_space(4.0);
            let list = state.app.queue.upcoming.clone();
            for tr in list {
                compact_track(ui, &tr, covers, reqs);
            }
            return;
        }

        if let Some(ref cq) = state.connect_queue {
            if let Some(ref now) = cq.currently_playing {
                ui.label(RichText::new("Now Playing").size(12.0).color(DARK.accent));
                let tr = TrackRef::from_api_track(now);
                compact_track(ui, &tr, covers, reqs);
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(format!("Up Next ({})", cq.queue.len()))
                    .size(12.0)
                    .color(DARK.text_muted),
            );
            ui.add_space(4.0);
            let items: Vec<TrackRef> = cq.queue.iter().map(TrackRef::from_api_track).collect();
            for tr in items {
                compact_track(ui, &tr, covers, reqs);
            }
        } else if state.loading_queue {
            ui.label(RichText::new("Loading queue…").color(DARK.text_muted));
        } else {
            ui.label(
                RichText::new("No active queue items yet. Play something or refresh.")
                    .color(DARK.text_secondary),
            );
        }
    });
}

fn compact_track(
    ui: &mut egui::Ui,
    tr: &TrackRef,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    egui::Frame::NONE
        .fill(DARK.surface)
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                draw_cover(ui, covers, &tr.cover_url, 32.0, 4);
                ui.vertical(|ui| {
                    ui.set_max_width(155.0);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(&tr.name)
                                    .size(12.5)
                                    .color(DARK.text_primary)
                                    .strong(),
                            )
                            .frame(false)
                            .truncate(),
                        )
                        .clicked()
                        && !tr.uri.is_empty()
                    {
                        reqs.push(UiRequest::PlayUri(tr.uri.clone()));
                    }
                    ui.label(
                        RichText::new(tr.artist_line())
                            .size(11.0)
                            .color(DARK.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format_ms(tr.duration_ms))
                            .size(11.0)
                            .color(DARK.text_muted),
                    );
                });
            });
        });
    ui.add_space(4.0);
}

fn draw_devices(ui: &mut egui::Ui, state: &mut UiState, reqs: &mut Vec<UiRequest>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Playback Devices").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Refresh").clicked() && state.app.auth.connected {
                reqs.push(UiRequest::RefreshDevices);
                reqs.push(UiRequest::RefreshConnectState);
            }
        });
    });
    ui.add_space(6.0);

    // Local Soloist card
    egui::Frame::NONE
        .fill(DARK.surface)
        .stroke(Stroke::new(1.0, DARK.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("This PC (Spotify Soloist)").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (lbl, col) = match state.app.soloist.state {
                        SoloistState::Ready if state.app.soloist.is_active => {
                            ("Active", DARK.accent)
                        }
                        SoloistState::Ready => ("Ready", DARK.accent),
                        SoloistState::NeedsPairing => ("Needs Pairing", DARK.warning),
                        SoloistState::Error => ("Error", DARK.danger),
                        _ => ("Off", DARK.text_muted),
                    };
                    status_pill(ui, lbl, col);
                });
            });
            ui.add_space(4.0);
            match state.app.soloist.state {
                SoloistState::Ready if !state.app.soloist.is_active => {
                    if accent_button(ui, "Activate Soloist").clicked() {
                        reqs.push(UiRequest::ActivateSoloist);
                    }
                }
                SoloistState::NeedsPairing => {
                    ui.label(
                        RichText::new(format!(
                            "Open any official Spotify app once and pick \"{}\" in Connect devices to finish pairing.",
                            state.app.soloist.device_name
                        ))
                        .size(11.5)
                        .color(DARK.warning),
                    );
                }
                SoloistState::Off | SoloistState::SetupRequired
                    if ui.small_button("Enable Soloist").clicked() =>
                {
                    reqs.push(UiRequest::SetSoloistEnabled(true));
                }
                _ => {}
            }
        });

    ui.add_space(10.0);
    ui.label(
        RichText::new("Spotify Connect Devices")
            .size(12.0)
            .color(DARK.text_muted),
    );
    ui.add_space(4.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        if state.app.devices.is_empty() {
            ui.label(
                RichText::new("No active Spotify Connect devices found.")
                    .size(12.0)
                    .color(DARK.text_secondary),
            );
            return;
        }
        let devs = state.app.devices.clone();
        for d in devs {
            egui::Frame::NONE
                .fill(DARK.surface)
                .stroke(Stroke::new(
                    1.0,
                    if d.is_active { DARK.accent } else { DARK.border },
                ))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&d.name).strong());
                            ui.label(
                                RichText::new(&d.kind)
                                    .size(11.5)
                                    .color(DARK.text_secondary),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if d.is_active {
                                status_pill(ui, "Active", DARK.accent);
                            } else if let Some(id) = d.id {
                                if ui.small_button("Transfer").clicked() {
                                    reqs.push(UiRequest::TransferDevice {
                                        device_id: id,
                                        play: true,
                                    });
                                }
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
    });
}
