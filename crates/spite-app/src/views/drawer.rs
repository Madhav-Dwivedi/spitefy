use egui::{CornerRadius, ScrollArea, Sense, Stroke, pos2, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::controls::{self, cover_box};
use crate::covers::CoverCache;
use crate::fonts;
use crate::icons::Icon;
use crate::state::{DrawerTab, UiState};
use crate::theme::{ThemePreset, ThemeTokens, status_pill};

use super::karaoke::{self, KaraokeState};

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    preset: &ThemePreset,
    tokens: &ThemeTokens,
    karaoke_state: &mut KaraokeState,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [pos2(rect.left(), rect.top()), pos2(rect.left(), rect.bottom())],
        Stroke::new(1.0, tokens.border),
    );

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (tab, label) in [
            (DrawerTab::Queue, "Queue"),
            (DrawerTab::Lyrics, "Lyrics"),
            (DrawerTab::Devices, "Devices"),
        ] {
            if controls::pill_tab(ui, label, state.drawer_tab == tab, tokens).clicked() {
                state.drawer_tab = tab;
                match tab {
                    DrawerTab::Queue => {
                        state.loading_queue = true;
                        reqs.push(UiRequest::LoadQueue);
                    }
                    DrawerTab::Devices => reqs.push(UiRequest::RefreshDevices),
                    DrawerTab::Lyrics => {}
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::WinClose,
                13.0,
                vec2(26.0, 26.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Close drawer",
            )
            .clicked()
            {
                state.drawer_open = false;
            }
        });
    });

    ui.add_space(10.0);

    match state.drawer_tab {
        DrawerTab::Queue => draw_queue(ui, state, covers, tokens, reqs),
        DrawerTab::Lyrics => {
            karaoke::draw(
                ui,
                state,
                karaoke_state,
                &preset.lyrics,
                tokens,
                true,
                false,
                reqs,
            );
        }
        DrawerTab::Devices => draw_devices(ui, state, tokens, reqs),
    }
}

fn draw_queue(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold("Upcoming Queue", 13.5, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::Refresh,
                13.5,
                vec2(26.0, 26.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Refresh queue",
            )
            .clicked()
            {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            }
        });
    });
    ui.add_space(6.0);

    if state.loading_queue && state.connect_queue.is_none() {
        ui.spinner();
        return;
    }

    let Some(ref q) = state.connect_queue.clone() else {
        controls::empty_box(ui, "Click refresh to inspect the active playback queue.", tokens);
        return;
    };

    ScrollArea::vertical()
        .id_salt("drawer_queue_scroll")
        .show(ui, |ui| {
            if let Some(ref cur) = q.currently_playing {
                ui.label(fonts::rich_semibold("Now Playing", 11.5, tokens.text_faint));
                ui.add_space(4.0);
                let cur_ref = spite_core::TrackRef::from_api_track(cur);
                queue_item_row(ui, &cur_ref, covers, tokens, true, reqs);
                ui.add_space(12.0);
            }
            ui.label(fonts::rich_semibold(
                format!("Next ({})", q.queue.len()),
                11.5,
                tokens.text_faint,
            ));
            ui.add_space(4.0);
            if q.queue.is_empty() {
                ui.label(fonts::rich_regular(
                    "Queue is empty.",
                    12.0,
                    tokens.text_muted,
                ));
            } else {
                for item in &q.queue {
                    let item_ref = spite_core::TrackRef::from_api_track(item);
                    queue_item_row(ui, &item_ref, covers, tokens, false, reqs);
                }
            }
        });
}

fn queue_item_row(
    ui: &mut egui::Ui,
    track: &spite_core::TrackRef,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    active: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    if ui.is_rect_visible(r) {
        if active {
            ui.painter()
                .rect_filled(r, CornerRadius::same(8), tokens.surface);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(r, CornerRadius::same(8), tokens.surface_hover);
        }
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 5.0))), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            cover_box(ui, covers, &track.cover_url, vec2(36.0, 36.0), 6, tokens);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(
                    egui::Label::new(fonts::rich_semibold(
                        &track.name,
                        12.5,
                        if active { tokens.accent } else { tokens.text },
                    ))
                    .selectable(false)
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(fonts::rich_regular(
                        track.artist_line(),
                        11.5,
                        tokens.text_muted,
                    ))
                    .selectable(false)
                    .truncate(),
                );
            });
        });
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() && !track.uri.is_empty() {
        reqs.push(UiRequest::PlayUri(track.uri.clone()));
    }
}

fn draw_devices(
    ui: &mut egui::Ui,
    state: &mut UiState,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold("Playback Devices", 13.5, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::Refresh,
                13.5,
                vec2(26.0, 26.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Refresh devices",
            )
            .clicked()
            {
                reqs.push(UiRequest::RefreshDevices);
            }
        });
    });
    ui.add_space(8.0);

    controls::card_frame(ui, tokens, |ui| {
        ui.horizontal(|ui| {
            ui.label(fonts::rich_semibold(
                format!("Soloist · {}", state.app.soloist.device_name),
                13.0,
                tokens.text,
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (lbl, col) = match state.app.soloist.state {
                    SoloistState::Ready if state.app.soloist.is_active => {
                        ("Active", tokens.success)
                    }
                    SoloistState::Ready => ("Ready", tokens.accent),
                    SoloistState::NeedsPairing => ("Needs Pair", tokens.warning),
                    SoloistState::Error => ("Error", tokens.danger),
                    SoloistState::Off => ("Off", tokens.text_muted),
                    _ => ("Starting", tokens.warning),
                };
                status_pill(ui, lbl, col);
            });
        });
        ui.add_space(6.0);
        match state.app.soloist.state {
            SoloistState::Ready if !state.app.soloist.is_active => {
                if controls::primary_btn(ui, "Activate Soloist", tokens).clicked() {
                    reqs.push(UiRequest::ActivateSoloist);
                }
            }
            SoloistState::NeedsPairing => {
                ui.label(fonts::rich_regular(
                    format!(
                        "Open any official Spotify app once and pick \"{}\" in Connect devices to finish pairing.",
                        state.app.soloist.device_name
                    ),
                    12.0,
                    tokens.warning,
                ));
            }
            SoloistState::Off | SoloistState::SetupRequired
                if controls::secondary_btn(ui, "Enable Soloist", tokens).clicked() =>
            {
                reqs.push(UiRequest::SetSoloistEnabled(true));
            }
            _ => {}
        }
    });

    ui.add_space(12.0);
    ui.label(fonts::rich_semibold(
        "Spotify Connect Devices",
        11.5,
        tokens.text_faint,
    ));
    ui.add_space(6.0);

    let devs = state.app.devices.clone();
    if devs.is_empty() {
        ui.label(fonts::rich_regular(
            "No active Spotify Connect devices found.",
            12.0,
            tokens.text_muted,
        ));
        return;
    }

    ScrollArea::vertical()
        .id_salt("drawer_devices_scroll")
        .show(ui, |ui| {
            for dev in devs {
                let Some(id) = dev.id.clone() else { continue };
                controls::card_frame(ui, tokens, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(fonts::rich_semibold(
                                &dev.name,
                                13.0,
                                if dev.is_active {
                                    tokens.accent
                                } else {
                                    tokens.text
                                },
                            ));
                            ui.label(fonts::rich_regular(
                                &dev.kind,
                                11.5,
                                tokens.text_faint,
                            ));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if dev.is_active {
                                status_pill(ui, "Active", tokens.accent);
                            } else if controls::secondary_btn(ui, "Transfer", tokens).clicked() {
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
