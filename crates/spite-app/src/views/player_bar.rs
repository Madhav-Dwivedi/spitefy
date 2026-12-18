use std::time::Duration;

use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, pos2, vec2};
use spite_core::PlaybackTarget;
use spite_soloist::RepeatMode;

use crate::bridge::UiRequest;
use crate::controls::{self, cover_box, link_label};
use crate::covers::CoverCache;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{DrawerTab, NowPlayingTab, Route, UiState};
use crate::theme::{ThemeTokens, format_ms};

pub const PLAYER_BAR_HEIGHT: f32 = 80.0;
pub const PLAYER_BAR_FLOATING_HEIGHT: f32 = 90.0;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    floating: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.max_rect();
    let content_rect = if floating {
        let max_capsule_w = 1480.0_f32;
        let side_pad = ((rect.width() - max_capsule_w) * 0.5).max(12.0);
        let capsule = Rect::from_min_max(
            pos2(rect.left() + side_pad, rect.top() + 2.0),
            pos2(rect.right() - side_pad, rect.bottom() - 10.0),
        );
        ui.painter().rect_filled(
            capsule.translate(vec2(0.0, 2.0)),
            CornerRadius::same(14),
            Color32::from_rgba_unmultiplied(0, 0, 0, 68),
        );
        ui.painter()
            .rect_filled(capsule, CornerRadius::same(14), tokens.player_bar_bg);
        ui.painter().rect_stroke(
            capsule,
            CornerRadius::same(14),
            Stroke::new(1.0, tokens.border_strong),
            egui::StrokeKind::Inside,
        );
        capsule.shrink2(vec2(16.0, 8.0))
    } else {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, tokens.player_bar_bg);
        ui.painter().line_segment(
            [pos2(rect.left(), rect.top()), pos2(rect.right(), rect.top())],
            Stroke::new(1.0, tokens.border),
        );
        rect.shrink2(vec2(16.0, 10.0))
    };

    let (current_ms, duration_ms, is_playing) = state.playback_progress();
    if is_playing {
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }

    let snap = state.app.playback.clone();
    let total_w = content_rect.width();
    let side_w = (total_w * 0.27).clamp(180.0, 320.0);
    let center_w = (total_w - side_w * 2.0 - 16.0).max(240.0);

    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.horizontal_centered(|ui| {
            // Left: rounded cover (click opens Now Playing) + title + artist + Heart
            ui.allocate_ui_with_layout(
                vec2(side_w, ui.available_height()),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if let Some(ref track) = snap.current_track {
                        let cov =
                            cover_box(ui, covers, &track.cover_url, vec2(48.0, 48.0), 8, tokens)
                                .interact(Sense::click())
                                .on_hover_text("Open Now Playing");
                        if cov.hovered() {
                            ui.painter().rect_filled(
                                cov.rect,
                                CornerRadius::same(8),
                                Color32::from_rgba_unmultiplied(0, 0, 0, 135),
                            );
                            icons::paint_icon(
                                ui.painter(),
                                cov.rect.center(),
                                16.0,
                                Icon::Expand,
                                Color32::WHITE,
                            );
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if cov.clicked() {
                            state.now_playing_open = true;
                        }

                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.set_max_width((side_w - 98.0).max(60.0));
                            ui.add(
                                egui::Label::new(fonts::rich_semibold(
                                    &track.name,
                                    13.5,
                                    tokens.text,
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                            let artist_line = track.artist_line();
                            if let Some(aid) = track.artist_ids.first().map(String::as_str).filter(|s| !s.is_empty()) {
                                if link_label(ui, &artist_line, tokens.text_muted, 12.0).clicked()
                                {
                                    state.loading_detail = true;
                                    state.navigate(Route::Artist(aid.to_owned()));
                                    reqs.push(UiRequest::LoadArtist(aid.to_owned()));
                                }
                            } else {
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        artist_line,
                                        12.0,
                                        tokens.text_muted,
                                    ))
                                    .selectable(false)
                                    .truncate(),
                                );
                            }
                        });

                        ui.add_space(4.0);
                        if !track.id.is_empty() {
                            let is_saved = state.saved_track_ids.contains(&track.id);
                            if controls::icon_btn(
                                ui,
                                if is_saved {
                                    Icon::HeartFilled
                                } else {
                                    Icon::Heart
                                },
                                15.0,
                                vec2(28.0, 28.0),
                                if is_saved {
                                    tokens.accent
                                } else {
                                    tokens.text_muted
                                },
                                tokens.surface_hover,
                                None,
                                6.0,
                                if is_saved {
                                    "Remove from Liked Songs"
                                } else {
                                    "Save to Liked Songs"
                                },
                            )
                            .clicked()
                            {
                                reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                            }
                        }
                    } else {
                        ui.label(fonts::rich_regular(
                            "Nothing queued",
                            12.5,
                            tokens.text_faint,
                        ));
                    }
                },
            );

            // Center: transport buttons + precision scrubber with tabular mono timestamps
            ui.allocate_ui_with_layout(
                vec2(center_w, ui.available_height()),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let shuf = snap.shuffle;
                        if controls::icon_btn(
                            ui,
                            Icon::Shuffle,
                            15.0,
                            vec2(30.0, 30.0),
                            if shuf {
                                tokens.accent
                            } else {
                                tokens.text_muted
                            },
                            tokens.surface_hover,
                            None,
                            6.0,
                            "Shuffle",
                        )
                        .clicked()
                        {
                            reqs.push(UiRequest::SetShuffle(!shuf));
                        }

                        if controls::icon_btn(
                            ui,
                            Icon::SkipBack,
                            16.0,
                            vec2(30.0, 30.0),
                            tokens.text,
                            tokens.surface_hover,
                            None,
                            6.0,
                            "Previous",
                        )
                        .clicked()
                        {
                            reqs.push(UiRequest::Prev);
                        }

                        // Off-white circular play/pause button
                        let (play_rect, play_resp) =
                            ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                        if ui.is_rect_visible(play_rect) {
                            let fill = if play_resp.hovered() {
                                Color32::WHITE
                            } else {
                                tokens.primary_btn_bg
                            };
                            ui.painter().circle_filled(play_rect.center(), 16.5, fill);
                            icons::paint_icon(
                                ui.painter(),
                                play_rect.center(),
                                15.0,
                                if is_playing { Icon::Pause } else { Icon::Play },
                                tokens.primary_btn_fg,
                            );
                        }
                        if play_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if play_resp.clicked() {
                            if is_playing {
                                reqs.push(UiRequest::Pause);
                            } else {
                                reqs.push(UiRequest::Play);
                            }
                        }

                        if controls::icon_btn(
                            ui,
                            Icon::SkipForward,
                            16.0,
                            vec2(30.0, 30.0),
                            tokens.text,
                            tokens.surface_hover,
                            None,
                            6.0,
                            "Next",
                        )
                        .clicked()
                        {
                            reqs.push(UiRequest::Next);
                        }

                        let (rep_icon, rep_col) = match snap.repeat {
                            RepeatMode::Track => (Icon::RepeatOne, tokens.accent),
                            RepeatMode::Context => (Icon::Repeat, tokens.accent),
                            RepeatMode::Off => (Icon::Repeat, tokens.text_muted),
                        };
                        if controls::icon_btn(
                            ui,
                            rep_icon,
                            15.0,
                            vec2(30.0, 30.0),
                            rep_col,
                            tokens.surface_hover,
                            None,
                            6.0,
                            "Repeat",
                        )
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
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let scrub_w = (center_w - 92.0).max(120.0);
                        ui.label(fonts::rich_mono(
                            format_ms(current_ms),
                            11.0,
                            tokens.text_faint,
                        ));
                        let scrub = controls::scrubber(
                            ui,
                            "player_bar_seek",
                            current_ms,
                            duration_ms.max(1),
                            scrub_w,
                            tokens.accent,
                            tokens.surface_hover,
                            tokens.text,
                            snap.current_track.is_some() && duration_ms > 0,
                        );
                        if let Some(seek_to) = scrub.committed {
                            reqs.push(UiRequest::Seek(seek_to));
                        }
                        ui.label(fonts::rich_mono(
                            format_ms(duration_ms),
                            11.0,
                            tokens.text_faint,
                        ));
                    });
                },
            );

            // Right: Lyrics stage button, Queue drawer, Devices, Volume scrubber, Fullscreen Expand
            ui.allocate_ui_with_layout(
                vec2(side_w, ui.available_height()),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    if controls::icon_btn(
                        ui,
                        Icon::Expand,
                        15.0,
                        vec2(28.0, 28.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        6.0,
                        "Open Now Playing",
                    )
                    .clicked()
                    {
                        state.now_playing_open = true;
                    }

                    let dev_active = state.drawer_open && state.drawer_tab == DrawerTab::Devices;
                    let dev_tip = match &snap.target {
                        PlaybackTarget::Soloist => "Audio output: Spotify Soloist".to_owned(),
                        PlaybackTarget::RemoteConnect { device_name, .. } => {
                            format!("Audio output: {device_name}")
                        }
                        PlaybackTarget::Local => "Audio output: Local".to_owned(),
                        PlaybackTarget::None => "Select playback device".to_owned(),
                    };
                    if controls::icon_btn(
                        ui,
                        Icon::Devices,
                        15.0,
                        vec2(28.0, 28.0),
                        if dev_active || snap.target == PlaybackTarget::Soloist {
                            tokens.accent
                        } else {
                            tokens.text_muted
                        },
                        tokens.surface_hover,
                        dev_active.then_some(tokens.surface),
                        6.0,
                        &dev_tip,
                    )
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
                    if controls::icon_btn(
                        ui,
                        Icon::Queue,
                        15.0,
                        vec2(28.0, 28.0),
                        if q_active {
                            tokens.accent
                        } else {
                            tokens.text_muted
                        },
                        tokens.surface_hover,
                        q_active.then_some(tokens.surface),
                        6.0,
                        "Queue",
                    )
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

                    if controls::icon_btn(
                        ui,
                        Icon::Lyrics,
                        15.0,
                        vec2(28.0, 28.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        6.0,
                        "Synced Lyrics (L)",
                    )
                    .clicked()
                    {
                        state.now_playing_tab = NowPlayingTab::Lyrics;
                        state.now_playing_open = true;
                    }

                    let vol = state.app.settings.volume;
                    let vol_res = controls::scrubber(
                        ui,
                        "player_bar_vol",
                        u32::from(vol),
                        100,
                        (side_w - 172.0).clamp(52.0, 88.0),
                        tokens.text,
                        tokens.surface_hover,
                        tokens.text,
                        true,
                    );
                    if vol_res.dragging || vol_res.committed.is_some() {
                        let next_vol = vol_res.committed.unwrap_or(vol_res.value).min(100) as u8;
                        if next_vol != vol {
                            state.app.settings.volume = next_vol;
                            reqs.push(UiRequest::SetVolume(next_vol));
                        }
                    }

                    let vol_icon = if vol == 0 {
                        Icon::VolumeMute
                    } else if vol < 50 {
                        Icon::VolumeLow
                    } else {
                        Icon::VolumeHigh
                    };
                    if controls::icon_btn(
                        ui,
                        vol_icon,
                        15.0,
                        vec2(26.0, 26.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        6.0,
                        if vol == 0 { "Unmute" } else { "Mute" },
                    )
                    .clicked()
                    {
                        if vol == 0 {
                            let restore = state.volume_muted_restore.take().unwrap_or(75);
                            state.app.settings.volume = restore;
                            reqs.push(UiRequest::SetVolume(restore));
                        } else {
                            state.volume_muted_restore = Some(vol);
                            state.app.settings.volume = 0;
                            reqs.push(UiRequest::SetVolume(0));
                        }
                    }
                },
            );
        });
    });
}
