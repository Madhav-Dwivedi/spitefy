use egui::{Align, Color32, CornerRadius, Layout, Sense, Stroke, Ui, ViewportCommand, pos2, vec2};
use spite_visuals::theme::ThemeTokens;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{AppData, Route, UiAction};

pub const TITLEBAR_HEIGHT: f32 = 44.0;

pub fn draw(ui: &mut Ui, data: &mut AppData, tokens: &ThemeTokens, actions: &mut Vec<UiAction>) {
    let rect = ui.max_rect();
    let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));

    let drag_resp = ui.interact(
        rect,
        ui.scope_id().with("titlebar_drag"),
        Sense::click_and_drag(),
    );
    if drag_resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    }

    ui.painter().line_segment(
        [pos2(rect.left(), rect.bottom()), pos2(rect.right(), rect.bottom())],
        Stroke::new(1.0, tokens.border),
    );

    // Flush Windows caption buttons at top-right (3 x 46px = 138px wide)
    let cap_w = 46.0;
    let cap_h = rect.height() - 1.0;
    let close_rect = egui::Rect::from_min_size(pos2(rect.right() - cap_w, rect.top()), vec2(cap_w, cap_h));
    let max_rect = egui::Rect::from_min_size(pos2(rect.right() - cap_w * 2.0, rect.top()), vec2(cap_w, cap_h));
    let min_rect = egui::Rect::from_min_size(pos2(rect.right() - cap_w * 3.0, rect.top()), vec2(cap_w, cap_h));

    if caption_btn(ui, close_rect, Icon::WinClose, true, tokens).clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
    if caption_btn(
        ui,
        max_rect,
        if is_max { Icon::WinRestore } else { Icon::WinMaximize },
        false,
        tokens,
    )
    .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    }
    if caption_btn(ui, min_rect, Icon::WinMinimize, false, tokens).clicked() {
        actions.push(UiAction::MinimizeWindow);
    }

    let content_rect = egui::Rect::from_min_max(
        pos2(rect.left() + 16.0, rect.top() + 4.0),
        pos2(rect.right() - cap_w * 3.0 - 12.0, rect.bottom() - 4.0),
    );

    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        ui.horizontal_centered(|ui| {
            let brand_resp = controls::brand_wordmark(ui, tokens, 15.0);
            if data.playback.auth_state == "ready" && brand_resp.clicked() {
                actions.push(UiAction::Navigate(Route::Home));
            }
            ui.add_space(16.0);

            let can_back = !data.history_back.is_empty();
            let back_col = if can_back { tokens.text } else { tokens.text_faint };
            let back_resp = controls::icon_btn(
                ui,
                Icon::ChevronLeft,
                15.0,
                vec2(28.0, 28.0),
                back_col,
                if can_back { tokens.surface_hover } else { Color32::TRANSPARENT },
                None,
                8.0,
                "Back",
            );
            if can_back && back_resp.clicked() {
                actions.push(UiAction::Back);
            }

            let can_fwd = !data.history_forward.is_empty();
            let fwd_col = if can_fwd { tokens.text } else { tokens.text_faint };
            let fwd_resp = controls::icon_btn(
                ui,
                Icon::ChevronRight,
                15.0,
                vec2(28.0, 28.0),
                fwd_col,
                if can_fwd { tokens.surface_hover } else { Color32::TRANSPARENT },
                None,
                8.0,
                "Forward",
            );
            if can_fwd && fwd_resp.clicked() {
                actions.push(UiAction::Forward);
            }

            if data.playback.auth_state == "ready" {
                ui.add_space(16.0);
                let search_w = (ui.available_width() - 16.0).clamp(180.0, 360.0);
                let (box_rect, _) = ui.allocate_exact_size(vec2(search_w, 30.0), Sense::hover());

                let mut focus_edit = false;
                if data.focus_search {
                    data.focus_search = false;
                    focus_edit = true;
                }

                ui.painter().rect_filled(box_rect, CornerRadius::same(8), tokens.surface);
                ui.painter().rect_stroke(
                    box_rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0, tokens.border),
                    egui::StrokeKind::Inside,
                );

                icons::paint_icon(
                    ui.painter(),
                    pos2(box_rect.left() + 14.0, box_rect.center().y),
                    14.0,
                    Icon::Search,
                    tokens.text_muted,
                );

                let right_pad = if data.search_query.is_empty() { 54.0 } else { 10.0 };
                let edit_rect = egui::Rect::from_min_max(
                    pos2(box_rect.left() + 26.0, box_rect.top() + 6.0),
                    pos2(box_rect.right() - right_pad, box_rect.bottom() - 4.0),
                );
                let mut edit_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
                let edit = egui::TextEdit::singleline(&mut data.search_query)
                    .hint_text("Search")
                    .font(fonts::regular(13.0))
                    .frame(egui::Frame::NONE)
                    .desired_width(edit_rect.width());
                let resp = edit_ui.add(edit);
                if focus_edit {
                    resp.request_focus();
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let q = data.search_query.trim().to_owned();
                    if !q.is_empty() {
                        actions.push(UiAction::Search(q));
                    }
                }

                if data.search_query.is_empty() {
                    let hint_rect = egui::Rect::from_min_max(
                        pos2(box_rect.right() - 50.0, box_rect.top()),
                        pos2(box_rect.right() - 6.0, box_rect.bottom()),
                    );
                    let mut hint_ui = ui.new_child(egui::UiBuilder::new().max_rect(hint_rect));
                    hint_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        controls::keycap(ui, "Ctrl K", tokens);
                    });
                }
            }
        });
    });
}

fn caption_btn(
    ui: &mut Ui,
    rect: egui::Rect,
    icon: Icon,
    is_close: bool,
    tokens: &ThemeTokens,
) -> egui::Response {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("caption", icon as u8)),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            let hover_bg = if is_close {
                Color32::from_rgb(196, 43, 28)
            } else {
                tokens.surface_hover
            };
            ui.painter().rect_filled(rect, CornerRadius::ZERO, hover_bg);
        }
        let icon_col = if resp.hovered() && is_close {
            Color32::WHITE
        } else {
            tokens.text_muted
        };
        icons::paint_icon(ui.painter(), rect.center(), 13.0, icon, icon_col);
    }
    resp
}
