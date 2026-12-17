use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, RightDrawerTab, Route, UiAction, cover_box, format_ms, link_label};

pub const PLAYER_BAR_HEIGHT: f32 = 80.0;
pub const PLAYER_BAR_FLOATING_HEIGHT: f32 = 90.0;

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    right_drawer_open: bool,
    dsp_active: bool,
    floating: bool,
    actions: &mut Vec<UiAction>,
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
            Color32::from_rgba_unmultiplied(0, 0, 0, if tokens.dark { 64 } else { 20 }),
        );
        ui.painter()
            .rect_filled(capsule, CornerRadius::same(14), tokens.player_bar_bg);
        ui.painter().rect_stroke(
            capsule,
            CornerRadius::same(14),
            Stroke::new(1.0, tokens.border),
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

    let total_w = content_rect.width();
    let side_w = (total_w * 0.27).clamp(180.0, 320.0);
    let center_w = (total_w - side_w * 2.0 - 16.0).max(240.0);

    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.horizontal_centered(|ui| {
            // Left: cover (click opens Now Playing), title, artist, Like toggle
            ui.allocate_ui_with_layout(
                vec2(side_w, ui.available_height()),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if let Some(track) = data.current_track().cloned() {
                        let cover_resp =
                            cover_box(ui, covers, &track.cover_url, vec2(48.0, 48.0), 8.0, tokens)
                                .interact(Sense::click())
                                .on_hover_text("Open Now Playing");
                        if cover_resp.hovered() {
                            ui.painter().rect_filled(
                                cover_resp.rect,
                                CornerRadius::same(8),
                                Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                            );
                            icons::paint_icon(
                                ui.painter(),
                                cover_resp.rect.center(),
                                16.0,
                                Icon::Expand,
                                Color32::WHITE,
                            );
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if cover_resp.clicked() {
                            actions.push(UiAction::OpenNowPlaying);
                        }

                        ui.add_space(12.0);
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
                            let artist_line = track.artist_names.join(", ");
                            if !track.artist_id.is_empty() {
                                if link_label(ui, &artist_line, tokens.text_muted, 12.0).clicked() {
                                    actions.push(UiAction::Navigate(Route::Artist(
                                        track.artist_id.clone(),
                                    )));
                                }
                            } else {
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        artist_line,
                                        12.0,
                                        tokens.text_muted,
                                    ))
                                    .truncate(),
                                );
                            }
                        });

                        ui.add_space(4.0);
                        let is_saved = data.saved_uris.get(&track.uri).copied().unwrap_or(false);
                        let heart_icon = if is_saved {
                            Icon::HeartFilled
                        } else {
                            Icon::Heart
                        };
                        let heart_color = if is_saved {
                            tokens.accent
                        } else if data.personal_api.connected {
                            tokens.text_muted
                        } else {
                            tokens.text_faint
                        };
                        let tip = if data.personal_api.connected {
                            if is_saved {
                                "Remove from Liked Songs"
                            } else {
                                "Save to Liked Songs"
                            }
                        } else {
                            "Connect Spotify Developer Client ID in Settings"
                        };
                        if controls::icon_btn(
                            ui,
                            heart_icon,
                            16.0,
                            vec2(28.0, 28.0),
                            heart_color,
                            tokens.surface_hover,
                            None,
                            8.0,
                            tip,
                        )
                        .clicked()
                        {
                            if data.personal_api.connected {
                                actions.push(UiAction::ToggleSaved {
                                    uri: track.uri.clone(),
                                    saved: !is_saved,
                                });
                            } else {
                                actions.push(UiAction::Navigate(Route::Settings));
                            }
                        }
                    } else {
                        ui.label(fonts::rich_regular("Nothing queued", 13.0, tokens.text_faint));
                    }
                },
            );

            // Center: transport controls (explicitly centered) + custom scrubber
            ui.allocate_ui_with_layout(
                vec2(center_w, ui.available_height()),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let (row_rect, _) = ui.allocate_exact_size(vec2(center_w, 36.0), Sense::hover());
                    let transport_rect = Rect::from_center_size(row_rect.center(), vec2(188.0, 36.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(transport_rect), |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let shuf_col = if data.playback.shuffle {
                                tokens.accent
                            } else {
                                tokens.text_muted
                            };
                            if controls::icon_btn(
                                ui,
                                Icon::Shuffle,
                                15.0,
                                vec2(30.0, 30.0),
                                shuf_col,
                                tokens.surface_hover,
                                None,
                                8.0,
                                "Shuffle",
                            )
                            .clicked()
                            {
                                actions.push(UiAction::SetShuffle(!data.playback.shuffle));
                            }

                            if controls::icon_btn(
                                ui,
                                Icon::SkipBack,
                                16.0,
                                vec2(30.0, 30.0),
                                tokens.text,
                                tokens.surface_hover,
                                None,
                                8.0,
                                "Previous",
                            )
                            .clicked()
                            {
                                actions.push(UiAction::Previous);
                            }

                            let (play_rect, play_resp) =
                                ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
                            if ui.is_rect_visible(play_rect) {
                                let bg = if play_resp.hovered() {
                                    tokens.primary_btn_bg.gamma_multiply(0.92)
                                } else {
                                    tokens.primary_btn_bg
                                };
                                ui.painter().circle_filled(play_rect.center(), 18.0, bg);
                                if data.playback.buffering && data.playback.playing {
                                    ui.painter().circle_stroke(
                                        play_rect.center(),
                                        8.0,
                                        Stroke::new(2.0, tokens.primary_btn_fg),
                                    );
                                } else {
                                    let icon = if data.playback.playing {
                                        Icon::Pause
                                    } else {
                                        Icon::Play
                                    };
                                    icons::paint_icon(
                                        ui.painter(),
                                        play_rect.center(),
                                        16.0,
                                        icon,
                                        tokens.primary_btn_fg,
                                    );
                                }
                            }
                            if play_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if play_resp.clicked() {
                                actions.push(UiAction::TogglePlayPause);
                            }

                            if controls::icon_btn(
                                ui,
                                Icon::SkipForward,
                                16.0,
                                vec2(30.0, 30.0),
                                tokens.text,
                                tokens.surface_hover,
                                None,
                                8.0,
                                "Next",
                            )
                            .clicked()
                            {
                                actions.push(UiAction::Next);
                            }

                            let (rep_icon, rep_col, rep_tip) = match data.playback.repeat.as_str() {
                                "track" => (Icon::RepeatOne, tokens.accent, "Repeat track"),
                                "context" => (Icon::Repeat, tokens.accent, "Repeat context"),
                                _ => (Icon::Repeat, tokens.text_muted, "Repeat off"),
                            };
                            if controls::icon_btn(
                                ui,
                                rep_icon,
                                15.0,
                                vec2(30.0, 30.0),
                                rep_col,
                                tokens.surface_hover,
                                None,
                                8.0,
                                rep_tip,
                            )
                            .clicked()
                            {
                                actions.push(UiAction::CycleRepeat);
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let duration = data.display_duration_ms();
                        let pos = data.display_position_ms();
                        ui.label(fonts::rich_mono(format_ms(pos), 11.5, tokens.text_muted));

                        let scrub_w = (ui.available_width() - 48.0).max(80.0);
                        let res = controls::scrubber(
                            ui,
                            "player_bar_seek",
                            pos,
                            duration,
                            scrub_w,
                            tokens.accent,
                            tokens.surface_hover,
                            tokens.text,
                            data.current_track().is_some() && duration > 0,
                        );
                        if res.dragging {
                            data.drag_seek_ms = Some(res.value);
                        }
                        if let Some(target) = res.committed {
                            data.drag_seek_ms = None;
                            actions.push(UiAction::Seek(target));
                        }

                        ui.label(fonts::rich_mono(format_ms(duration), 11.5, tokens.text_muted));
                    });
                },
            );

            // Right: Now Playing expand, Mini Player, Lyrics, Queue, Connect Devices, Volume
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if controls::icon_btn(
                    ui,
                    Icon::Expand,
                    16.0,
                    vec2(30.0, 30.0),
                    tokens.text_muted,
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Now Playing",
                )
                .clicked()
                {
                    actions.push(UiAction::OpenNowPlaying);
                }

                if controls::icon_btn(
                    ui,
                    Icon::MiniPlayer,
                    16.0,
                    vec2(30.0, 30.0),
                    tokens.text_muted,
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Mini Player (Ctrl+M)",
                )
                .clicked()
                {
                    actions.push(UiAction::ToggleMiniPlayer);
                }

                let lyrics_active =
                    right_drawer_open && data.right_drawer_tab == RightDrawerTab::Lyrics;
                if controls::icon_btn(
                    ui,
                    Icon::Lyrics,
                    16.0,
                    vec2(30.0, 30.0),
                    if lyrics_active {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Lyrics",
                )
                .clicked()
                {
                    if lyrics_active {
                        actions.push(UiAction::ToggleQueueDrawer);
                    } else {
                        actions.push(UiAction::SetRightDrawerTab(RightDrawerTab::Lyrics));
                        if !right_drawer_open {
                            actions.push(UiAction::ToggleQueueDrawer);
                        }
                    }
                }

                let queue_active =
                    right_drawer_open && data.right_drawer_tab == RightDrawerTab::Queue;
                if controls::icon_btn(
                    ui,
                    Icon::Queue,
                    16.0,
                    vec2(30.0, 30.0),
                    if queue_active {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Queue",
                )
                .clicked()
                {
                    if queue_active {
                        actions.push(UiAction::ToggleQueueDrawer);
                    } else {
                        actions.push(UiAction::SetRightDrawerTab(RightDrawerTab::Queue));
                        if !right_drawer_open {
                            actions.push(UiAction::ToggleQueueDrawer);
                        }
                    }
                }

                if controls::icon_btn(
                    ui,
                    Icon::Sliders,
                    16.0,
                    vec2(30.0, 30.0),
                    if data.dsp_popover_open || dsp_active {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Audio & DSP",
                )
                .clicked()
                {
                    actions.push(UiAction::ToggleDspPopover);
                }

                if controls::icon_btn(
                    ui,
                    Icon::Devices,
                    16.0,
                    vec2(30.0, 30.0),
                    if data.devices_popover_open {
                        tokens.accent
                    } else {
                        tokens.text_muted
                    },
                    tokens.surface_hover,
                    None,
                    8.0,
                    "Spotify Connect devices",
                )
                .clicked()
                {
                    actions.push(UiAction::ToggleDevicesPopover);
                }

                ui.add_space(6.0);
                let vol_res = controls::scrubber(
                    ui,
                    "player_bar_volume",
                    u32::from(data.volume),
                    100,
                    88.0,
                    tokens.text,
                    tokens.surface_hover,
                    tokens.text,
                    true,
                );
                if vol_res.dragging || vol_res.committed.is_some() {
                    let v = vol_res.committed.unwrap_or(vol_res.value).min(100) as u8;
                    if v != data.volume {
                        actions.push(UiAction::SetVolume(v));
                    }
                }

                let vol_icon = if data.volume == 0 {
                    Icon::VolumeMute
                } else if data.volume < 45 {
                    Icon::VolumeLow
                } else {
                    Icon::VolumeHigh
                };
                if controls::icon_btn(
                    ui,
                    vol_icon,
                    16.0,
                    vec2(28.0, 28.0),
                    tokens.text_muted,
                    tokens.surface_hover,
                    None,
                    8.0,
                    if data.volume == 0 { "Unmute" } else { "Mute" },
                )
                .clicked()
                {
                    actions.push(UiAction::ToggleMute);
                }
            });
        });
    });
}
