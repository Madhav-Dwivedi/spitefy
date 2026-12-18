use std::time::Duration;

use egui::{RichText, Stroke, pos2, vec2};
use spite_core::{PlaybackStatus, PlaybackTarget};
use spite_soloist::RepeatMode;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::state::{DrawerTab, Route, UiState};
use crate::theme::{DARK, draw_cover, format_ms};

pub const PLAYER_BAR_HEIGHT: f32 = 84.0;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [pos2(rect.left(), rect.top()), pos2(rect.right(), rect.top())],
        Stroke::new(1.0, DARK.border),
    );

    let snap = state.app.playback.clone();
    let is_playing = snap.status == PlaybackStatus::Playing;
    if is_playing {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    let duration_ms = snap
        .current_track
        .as_ref()
        .map(|t| t.duration_ms)
        .unwrap_or(0);
    let current_ms = if is_playing && snap.position.timestamp_ms > 0 {
        snap.position
            .projected_now(is_playing)
            .min(duration_ms.max(snap.position.position_ms))
    } else {
        snap.position.position_ms
    };

    ui.horizontal_centered(|ui| {
        // Left: current track info
        ui.set_min_height(66.0);
        ui.horizontal(|ui| {
            ui.set_width(270.0);
            let cover_url = snap
                .current_track
                .as_ref()
                .map(|t| t.cover_url.as_str())
                .unwrap_or("");
            let cover_resp = draw_cover(ui, covers, cover_url, 54.0, 6);
            if cover_resp.clicked()
                && let Some(ref tr) = snap.current_track
                && !tr.album_id.is_empty()
            {
                state.loading_detail = true;
                state.navigate(Route::Album(tr.album_id.clone()));
                reqs.push(UiRequest::LoadAlbum(tr.album_id.clone()));
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                if let Some(ref tr) = snap.current_track {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&tr.name)
                                .size(13.5)
                                .color(DARK.text_primary)
                                .strong(),
                        );
                        if !tr.id.is_empty() {
                            let saved = state.saved_track_ids.contains(&tr.id);
                            let heart = if saved { "♥" } else { "♡" };
                            let col = if saved {
                                DARK.accent
                            } else {
                                DARK.text_secondary
                            };
                            if ui.add(egui::Button::new(RichText::new(heart).color(col)).frame(false)).clicked() {
                                reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
                            }
                        }
                    });
                    if let (Some(artist_name), Some(artist_id)) =
                        (tr.artists.first(), tr.artist_ids.first())
                        && !artist_id.is_empty()
                    {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(artist_name)
                                        .size(12.0)
                                        .color(DARK.text_secondary),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            state.loading_detail = true;
                            state.navigate(Route::Artist(artist_id.clone()));
                            reqs.push(UiRequest::LoadArtist(artist_id.clone()));
                        }
                    } else {
                        ui.label(
                            RichText::new(tr.artist_line())
                                .size(12.0)
                                .color(DARK.text_secondary),
                        );
                    }
                    let target_txt = match &snap.target {
                        PlaybackTarget::Soloist => "Playing on Soloist".to_owned(),
                        PlaybackTarget::RemoteConnect { device_name, .. } => {
                            format!("Connect: {device_name}")
                        }
                        PlaybackTarget::Local => "Local Audio".to_owned(),
                        PlaybackTarget::None => "No active device".to_owned(),
                    };
                    ui.label(RichText::new(target_txt).size(10.5).color(DARK.accent));
                } else {
                    ui.label(
                        RichText::new("Nothing Playing")
                            .size(13.0)
                            .color(DARK.text_secondary),
                    );
                    ui.label(
                        RichText::new("Select a track or Connect device")
                            .size(11.5)
                            .color(DARK.text_muted),
                    );
                }
            });
        });

        // Center: transport + seek scrubber
        ui.vertical_centered(|ui| {
            let center_w = (ui.available_width() - 250.0).max(260.0);
            ui.set_width(center_w);
            ui.horizontal(|ui| {
                let controls_w = 220.0;
                ui.add_space(((center_w - controls_w) * 0.5).max(0.0));

                let shuf_col = if snap.shuffle {
                    DARK.accent
                } else {
                    DARK.text_secondary
                };
                if ui
                    .add(egui::Button::new(RichText::new("⇄").color(shuf_col)).small())
                    .on_hover_text("Shuffle")
                    .clicked()
                {
                    reqs.push(UiRequest::SetShuffle(!snap.shuffle));
                }
                if ui.small_button("⏮").on_hover_text("Previous").clicked() {
                    reqs.push(UiRequest::Prev);
                }
                let play_lbl = if is_playing { "⏸" } else { "▶" };
                if ui
                    .add_sized(
                        vec2(34.0, 26.0),
                        egui::Button::new(
                            RichText::new(play_lbl)
                                .color(egui::Color32::from_rgb(10, 12, 12))
                                .strong(),
                        )
                        .fill(DARK.accent),
                    )
                    .on_hover_text(if is_playing { "Pause" } else { "Play" })
                    .clicked()
                {
                    if is_playing {
                        reqs.push(UiRequest::Pause);
                    } else {
                        reqs.push(UiRequest::Play);
                    }
                }
                if ui.small_button("⏭").on_hover_text("Next").clicked() {
                    reqs.push(UiRequest::Next);
                }

                let (rep_lbl, rep_col) = match snap.repeat {
                    RepeatMode::Off => ("↻", DARK.text_secondary),
                    RepeatMode::Context => ("↻", DARK.accent),
                    RepeatMode::Track => ("↻1", DARK.accent),
                };
                if ui
                    .add(egui::Button::new(RichText::new(rep_lbl).color(rep_col)).small())
                    .on_hover_text("Cycle Repeat (Off / Context / Track)")
                    .clicked()
                {
                    let next = match snap.repeat {
                        RepeatMode::Off => RepeatMode::Context,
                        RepeatMode::Context => RepeatMode::Track,
                        RepeatMode::Track => RepeatMode::Off,
                    };
                    reqs.push(UiRequest::SetRepeat(next));
                }
            });

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format_ms(current_ms))
                        .size(11.0)
                        .color(DARK.text_muted),
                );
                let max_ms = duration_ms.max(1);
                let mut pos_val = current_ms.min(max_ms);
                let slider_w = (center_w - 92.0).max(120.0);
                ui.spacing_mut().slider_width = slider_w;
                let resp = ui.add(
                    egui::Slider::new(&mut pos_val, 0..=max_ms)
                        .show_value(false),
                );
                if resp.drag_stopped() {
                    reqs.push(UiRequest::Seek(pos_val));
                }
                ui.label(
                    RichText::new(format_ms(duration_ms))
                        .size(11.0)
                        .color(DARK.text_muted),
                );
            });
        });

        // Right: queue, devices, volume
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            let mut vol = snap.volume;
            ui.spacing_mut().slider_width = 76.0;
            if ui
                .add(egui::Slider::new(&mut vol, 0..=100).show_value(false))
                .changed()
            {
                reqs.push(UiRequest::SetVolume(vol));
            }
            ui.label(RichText::new(format!("{vol}%")).size(11.5).color(DARK.text_secondary));

            let dev_active = state.drawer_open && state.drawer_tab == DrawerTab::Devices;
            if ui
                .selectable_label(dev_active, "Devices")
                .on_hover_text("Spotify Connect & Soloist devices")
                .clicked()
            {
                if dev_active {
                    state.drawer_open = false;
                } else {
                    state.drawer_open = true;
                    state.drawer_tab = DrawerTab::Devices;
                    reqs.push(UiRequest::RefreshDevices);
                }
            }

            let q_active = state.drawer_open && state.drawer_tab == DrawerTab::Queue;
            if ui
                .selectable_label(q_active, "Queue")
                .on_hover_text("Upcoming queue")
                .clicked()
            {
                if q_active {
                    state.drawer_open = false;
                } else {
                    state.drawer_open = true;
                    state.drawer_tab = DrawerTab::Queue;
                    state.loading_queue = true;
                    reqs.push(UiRequest::LoadQueue);
                }
            }
        });
    });
}
