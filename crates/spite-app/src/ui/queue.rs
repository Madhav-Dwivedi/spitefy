use egui::{Align, CornerRadius, Layout, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use spite_visuals::preset::LyricsThemeConfig;
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::karaoke::{self, KaraokeState};
use super::state::{AppData, RightDrawerTab, UiAction, cover_box, format_ms, link_label};

#[allow(clippy::too_many_arguments)]
pub fn draw_drawer(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    karaoke_state: &mut KaraokeState,
    lyrics_cfg: &LyricsThemeConfig,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if let Some(tab) = controls::segmented_control(
            ui,
            &[
                (RightDrawerTab::Queue, "Queue"),
                (RightDrawerTab::Lyrics, "Lyrics"),
            ],
            data.right_drawer_tab,
            tokens,
        ) {
            actions.push(UiAction::SetRightDrawerTab(tab));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::WinClose,
                14.0,
                vec2(28.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                8.0,
                "Close",
            )
            .clicked()
            {
                actions.push(UiAction::ToggleQueueDrawer);
            }
        });
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);

    match data.right_drawer_tab {
        RightDrawerTab::Queue => draw(ui, data, covers, tokens, actions),
        RightDrawerTab::Lyrics => karaoke::draw(
            ui,
            data,
            karaoke_state,
            lyrics_cfg,
            tokens,
            true,
            false,
            actions,
        ),
    }
}

pub fn draw(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let Some(current_idx) = data.playback.current_index else {
        if data.saved_queues.is_empty() {
            ui.label(fonts::rich_regular("Nothing in the queue", 13.0, tokens.text_muted));
            return;
        }
        ui.label(fonts::rich_semibold("Recent sessions", 12.0, tokens.text_faint));
        ui.add_space(6.0);
        ScrollArea::vertical()
            .id_salt("queue_recent_sessions")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for (i, entry) in data.saved_queues.iter().enumerate() {
                    let cover = if !entry.cover_url.is_empty() {
                        entry.cover_url.as_str()
                    } else {
                        entry
                            .tracks
                            .get(entry.current_index)
                            .map_or("", |t| t.cover_url.as_str())
                    };
                    let width = ui.available_width();
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
                    if ui.is_rect_visible(rect) {
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(8), tokens.surface);
                        }
                        let inner = rect.shrink2(vec2(8.0, 4.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                        child.horizontal_centered(|ui| {
                            cover_box(ui, covers, cover, vec2(40.0, 40.0), 6.0, tokens);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.set_max_width((ui.available_width() - 32.0).max(40.0));
                                let title = if entry.title.is_empty() {
                                    "Saved session"
                                } else {
                                    entry.title.as_str()
                                };
                                ui.add(
                                    egui::Label::new(fonts::rich_semibold(title, 13.0, tokens.text))
                                        .selectable(false)
                                        .truncate(),
                                );
                                let tn = entry.current_index.saturating_add(1).min(entry.tracks.len());
                                ui.add(
                                    egui::Label::new(fonts::rich_regular(
                                        format!("Track {tn}/{} · {}", entry.tracks.len(), format_ms(entry.position_ms)),
                                        11.5,
                                        tokens.text_muted,
                                    ))
                                    .selectable(false)
                                    .truncate(),
                                );
                            });
                        });
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        actions.push(UiAction::ResumeSavedQueue(i));
                    }
                }
            });
        return;
    };

    ScrollArea::vertical()
        .id_salt("queue_drawer")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if let Some(current) = data.playback.queue.get(current_idx) {
                ui.label(fonts::rich_semibold("Now playing", 12.0, tokens.text_faint));
                ui.add_space(4.0);
                queue_row(ui, current, true, covers, tokens);
                ui.add_space(16.0);
            }

            let upcoming_indices: Vec<usize> = if !data.playback.upcoming.is_empty() {
                data.playback.upcoming.iter().copied().collect()
            } else {
                Vec::new()
            };

            if !upcoming_indices.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_semibold(
                        format!("Up next · {}", upcoming_indices.len()),
                        12.0,
                        tokens.text_faint,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if link_label(ui, "Clear", tokens.text_muted, 11.5).clicked() {
                            actions.push(UiAction::ClearUpcoming);
                        }
                    });
                });
                ui.add_space(4.0);
                for (row_pos, idx) in upcoming_indices.into_iter().take(200).enumerate() {
                    if let Some(track) = data.playback.queue.get(idx) {
                        let outcome = upcoming_queue_row(ui, row_pos, track, covers, tokens);
                        if outcome.remove {
                            actions.push(UiAction::RemoveQueueItem {
                                expected_revision: data.playback.queue_revision,
                                index: idx,
                            });
                        } else if outcome.play {
                            actions.push(UiAction::PlayExistingQueueRow {
                                expected_revision: data.playback.queue_revision,
                                index: idx,
                            });
                        }
                    }
                }
            }
        });
}

struct QueueRowOutcome {
    play: bool,
    remove: bool,
}

fn upcoming_queue_row(
    ui: &mut Ui,
    row_pos: usize,
    track: &spite_engine::types::Track,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
) -> QueueRowOutcome {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    let mut play = false;
    let mut remove = false;

    if ui.is_rect_visible(rect) {
        let hot = resp.hovered()
            || ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
        if hot {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface);
        }

        let inner = rect.shrink2(vec2(10.0, 4.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.horizontal_centered(|ui| {
            cover_box(ui, covers, &track.cover_url, vec2(40.0, 40.0), 6.0, tokens);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.set_max_width((ui.available_width() - 48.0).max(40.0));
                ui.add(
                    egui::Label::new(fonts::rich_semibold(&track.name, 13.0, tokens.text))
                        .selectable(false)
                        .truncate(),
                );
                ui.add(
                    egui::Label::new(fonts::rich_regular(
                        track.artist_names.join(", "),
                        11.5,
                        tokens.text_muted,
                    ))
                    .selectable(false)
                    .truncate(),
                );
            });
            if !hot {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(fonts::rich_mono(
                        format_ms(track.duration_ms),
                        11.5,
                        tokens.text_faint,
                    ));
                });
            }
        });

        if hot {
            let rm_rect = Rect::from_center_size(
                pos2(rect.right() - 20.0, rect.center().y),
                vec2(24.0, 24.0),
            );
            let rm_resp = ui.interact(
                rm_rect,
                ui.scope_id().with(("queue_rm", row_pos, &track.uri)),
                Sense::click(),
            );
            if rm_resp.hovered() {
                ui.painter()
                    .rect_filled(rm_rect, CornerRadius::same(6), tokens.surface_hover);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            icons::paint_icon(
                ui.painter(),
                rm_rect.center(),
                10.5,
                Icon::WinClose,
                tokens.text_muted,
            );
            if rm_resp.clicked() {
                remove = true;
            }
        }
    }

    resp.context_menu(|ui| {
        if ui.button("Play now").clicked() {
            play = true;
            ui.close();
        }
        if ui.button("Remove from queue").clicked() {
            remove = true;
            ui.close();
        }
    });

    if resp.hovered() && !remove {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() && !remove {
        play = true;
    }

    QueueRowOutcome { play, remove }
}

fn queue_row(
    ui: &mut Ui,
    track: &spite_engine::types::Track,
    is_current: bool,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if is_current {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
            let bar = egui::Rect::from_min_size(
                pos2(rect.left() + 1.0, rect.top() + 8.0),
                vec2(3.0, rect.height() - 16.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), tokens.accent);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface);
        }

        let inner = rect.shrink2(vec2(10.0, 4.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.horizontal_centered(|ui| {
            cover_box(ui, covers, &track.cover_url, vec2(40.0, 40.0), 6.0, tokens);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.set_max_width((ui.available_width() - 48.0).max(40.0));
                ui.add(
                    egui::Label::new(fonts::rich_semibold(
                        &track.name,
                        13.0,
                        if is_current { tokens.accent } else { tokens.text },
                    ))
                    .selectable(false)
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(fonts::rich_regular(
                        track.artist_names.join(", "),
                        11.5,
                        tokens.text_muted,
                    ))
                    .selectable(false)
                    .truncate(),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(fonts::rich_mono(
                    format_ms(track.duration_ms),
                    11.5,
                    tokens.text_faint,
                ));
            });
        });
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}
