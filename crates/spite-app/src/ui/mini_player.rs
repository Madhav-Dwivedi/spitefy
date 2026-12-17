use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, Ui, ViewportCommand, pos2, vec2};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, UiAction, cover_box, format_ms};

pub const MINI_SIZE: egui::Vec2 = vec2(436.0, 122.0);
pub const MINI_MIN_SIZE: egui::Vec2 = vec2(360.0, 108.0);

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let rect = ui.max_rect();
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, tokens.window_bg);

    if let Some((_, art)) = &data.active_art {
        let wash = Color32::from_rgba_unmultiplied(
            art.accent.r(),
            art.accent.g(),
            art.accent.b(),
            if tokens.dark { 26 } else { 14 },
        );
        ui.painter().rect_filled(rect, CornerRadius::ZERO, wash);
    }

    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, tokens.border),
        egui::StrokeKind::Inside,
    );

    let drag_resp = ui.interact(
        rect,
        ui.scope_id().with("mini_player_drag"),
        Sense::click_and_drag(),
    );
    if drag_resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        actions.push(UiAction::ToggleMiniPlayer);
    }

    let inner = rect.shrink2(vec2(12.0, 10.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;

        // Top row: cover + track info & live lyric + transport + restore/close
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 68.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                if let Some(track) = data.current_track().cloned() {
                    let art_resp =
                        cover_box(ui, covers, &track.cover_url, vec2(62.0, 62.0), 8.0, tokens)
                            .interact(Sense::click())
                            .on_hover_text("Restore full window (Ctrl+M)");
                    if art_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if art_resp.clicked() {
                        actions.push(UiAction::ToggleMiniPlayer);
                    }

                    ui.add_space(10.0);

                    let right_controls_w = 166.0;
                    let text_w = (ui.available_width() - right_controls_w).max(80.0);
                    ui.allocate_ui_with_layout(
                        vec2(text_w, 64.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(fonts::rich_semibold(&track.name, 13.5, tokens.text))
                                    .selectable(false)
                                    .truncate(),
                            );
                            ui.add(
                                egui::Label::new(fonts::rich_regular(
                                    track.artist_names.join(", "),
                                    12.0,
                                    tokens.text_muted,
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                            if let Some(lyric) = data.active_lyric_line_text() {
                                ui.add(
                                    egui::Label::new(fonts::rich_semibold(
                                        lyric,
                                        11.5,
                                        tokens.accent,
                                    ))
                                    .selectable(false)
                                    .truncate(),
                                );
                            } else {
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        "Mini player · Ctrl+M",
                                        11.0,
                                        tokens.text_faint,
                                    ))
                                    .selectable(false)
                                    .truncate(),
                                );
                            }
                        },
                    );
                } else {
                    ui.label(fonts::rich_regular("Nothing queued", 13.0, tokens.text_muted));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if controls::icon_btn(
                        ui,
                        Icon::WinClose,
                        12.0,
                        vec2(24.0, 24.0),
                        tokens.text_muted,
                        Color32::from_rgb(196, 43, 28),
                        None,
                        6.0,
                        "Close",
                    )
                    .clicked()
                    {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                    if controls::icon_btn(
                        ui,
                        Icon::Expand,
                        13.0,
                        vec2(24.0, 24.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        6.0,
                        "Restore full window (Ctrl+M)",
                    )
                    .clicked()
                    {
                        actions.push(UiAction::ToggleMiniPlayer);
                    }

                    ui.add_space(4.0);
                    if controls::icon_btn(
                        ui,
                        Icon::SkipForward,
                        15.0,
                        vec2(28.0, 28.0),
                        tokens.text,
                        tokens.surface_hover,
                        None,
                        7.0,
                        "Next",
                    )
                    .clicked()
                    {
                        actions.push(UiAction::Next);
                    }

                    let (play_rect, play_resp) =
                        ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                    if ui.is_rect_visible(play_rect) {
                        let bg = if play_resp.hovered() {
                            tokens.primary_btn_bg.gamma_multiply(0.92)
                        } else {
                            tokens.primary_btn_bg
                        };
                        ui.painter().circle_filled(play_rect.center(), 16.0, bg);
                        let icon = if data.playback.playing {
                            Icon::Pause
                        } else {
                            Icon::Play
                        };
                        icons::paint_icon(
                            ui.painter(),
                            play_rect.center(),
                            14.0,
                            icon,
                            tokens.primary_btn_fg,
                        );
                    }
                    if play_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if play_resp.clicked() {
                        actions.push(UiAction::TogglePlayPause);
                    }

                    if controls::icon_btn(
                        ui,
                        Icon::SkipBack,
                        15.0,
                        vec2(28.0, 28.0),
                        tokens.text,
                        tokens.surface_hover,
                        None,
                        7.0,
                        "Previous",
                    )
                    .clicked()
                    {
                        actions.push(UiAction::Previous);
                    }
                });
            },
        );

        // Bottom row: time + scrubber
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let duration = data.display_duration_ms();
            let pos = data.display_position_ms();
            ui.label(fonts::rich_mono(format_ms(pos), 10.5, tokens.text_muted));

            let scrub_w = (ui.available_width() - 44.0).max(80.0);
            let res = controls::scrubber(
                ui,
                "mini_player_seek",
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

            let time_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 16.0));
            ui.allocate_ui_with_layout(
                time_rect.size(),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.label(fonts::rich_mono(format_ms(duration), 10.5, tokens.text_muted));
                },
            );
            let _ = pos2(0.0, 0.0);
        });
    });
}
