use egui::{Align2, Color32, CornerRadius, Id, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use spite_visuals::theme::ThemeTokens;

use super::fonts;
use super::icons::{self, Icon};

pub struct ScrubberResult {
    pub value: u32,
    pub dragging: bool,
    pub committed: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
pub fn scrubber(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: u32,
    max: u32,
    width: f32,
    fill_color: Color32,
    track_color: Color32,
    thumb_color: Color32,
    enabled: bool,
) -> ScrubberResult {
    let hit_h = 18.0;
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(width.max(40.0), hit_h), sense);
    let safe_max = max.max(1);

    let pointer_x = ui.input(|i| i.pointer.interact_pos().map(|p| p.x));
    let mut active_val = value.min(safe_max);
    let mut committed = None;

    if enabled && (resp.dragged() || resp.clicked()) {
        if let Some(px) = pointer_x {
            let frac = ((px - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            active_val = (frac * safe_max as f32).round() as u32;
        }
    }
    if enabled && (resp.drag_stopped() || (resp.clicked() && !resp.dragged())) {
        committed = Some(active_val);
    }

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let hovered_or_drag = enabled && (resp.hovered() || resp.dragged());
        let bar_h = if hovered_or_drag { 5.0 } else { 3.5 };
        let bar_rect = Rect::from_center_size(rect.center(), vec2(rect.width(), bar_h));
        let frac = (active_val as f32 / safe_max as f32).clamp(0.0, 1.0);
        let fill_w = (bar_rect.width() * frac).max(if frac > 0.0 { bar_h } else { 0.0 });
        let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_h));

        let painter = ui.painter();
        painter.rect_filled(bar_rect, CornerRadius::same(3), track_color);
        if fill_w > 0.0 {
            painter.rect_filled(fill_rect, CornerRadius::same(3), fill_color);
        }
        if hovered_or_drag {
            let thumb_x = (bar_rect.left() + bar_rect.width() * frac).clamp(bar_rect.left() + 5.0, bar_rect.right() - 5.0);
            let thumb_pos = pos2(thumb_x, bar_rect.center().y);
            painter.circle_filled(thumb_pos, 5.5, thumb_color);
        }
    }

    let _ = Id::unique(id);
    ScrubberResult {
        value: active_val,
        dragging: enabled && resp.dragged(),
        committed,
    }
}

pub fn icon_btn(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    box_size: Vec2,
    color: Color32,
    hover_fill: Color32,
    active_fill: Option<Color32>,
    rounding: f32,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(box_size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if let Some(active) = active_fill {
            Some(active)
        } else if resp.hovered() {
            Some(hover_fill)
        } else {
            None
        };
        if let Some(fill) = bg {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(rounding.round() as u8), fill);
        }
        let scale_press = if resp.is_pointer_button_down_on() { 0.94 } else { 1.0 };
        icons::paint_icon(ui.painter(), rect.center(), icon_size * scale_press, icon, color);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

pub fn accent_play_btn(ui: &mut Ui, label: &str, tokens: &ThemeTokens) -> egui::Response {
    action_btn(
        ui,
        Some(Icon::Play),
        label,
        tokens.accent,
        tokens.accent_fg,
        Color32::TRANSPARENT,
        36.0,
    )
}

pub fn primary_btn(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    tokens: &ThemeTokens,
) -> egui::Response {
    let top_stroke = if tokens.dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 35)
    } else {
        Color32::TRANSPARENT
    };
    action_btn(
        ui,
        icon,
        label,
        tokens.primary_btn_bg,
        tokens.primary_btn_fg,
        top_stroke,
        34.0,
    )
}

pub fn secondary_btn(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    tokens: &ThemeTokens,
) -> egui::Response {
    action_btn(
        ui,
        icon,
        label,
        tokens.surface,
        tokens.text,
        tokens.border,
        34.0,
    )
}

fn action_btn(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    bg: Color32,
    fg: Color32,
    border: Color32,
    height: f32,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), fonts::semibold(13.0), fg);
    let icon_w = if icon.is_some() { 15.0 + 8.0 } else { 0.0 };
    let total_w = (16.0 * 2.0 + icon_w + galley.size().x).ceil();
    let (rect, resp) = ui.allocate_exact_size(vec2(total_w, height), Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            bg.gamma_multiply(if bg == Color32::TRANSPARENT { 1.0 } else { 0.92 })
        } else {
            bg
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        if border != Color32::TRANSPARENT {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
        }

        let content_x = rect.left() + 16.0;
        let mut cursor_x = content_x;
        if let Some(ic) = icon {
            icons::paint_icon(ui.painter(), pos2(cursor_x + 7.5, rect.center().y), 15.0, ic, fg);
            cursor_x += 15.0 + 8.0;
        }
        let text_pos = pos2(cursor_x, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg);
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn toggle_switch(ui: &mut Ui, checked: &mut bool, tokens: &ThemeTokens) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let anim = ui.ctx().animate_bool(resp.id, *checked);
        let track_col = if *checked {
            tokens.accent
        } else {
            tokens.surface_hover
        };
        ui.painter().rect_filled(rect, CornerRadius::same(10), track_col);
        if !*checked {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(10),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
        }
        let travel = rect.width() - 20.0;
        let thumb_x = rect.left() + 10.0 + travel * anim;
        let thumb_col = if *checked {
            tokens.accent_fg
        } else {
            tokens.text_muted
        };
        ui.painter()
            .circle_filled(pos2(thumb_x, rect.center().y), 7.0, thumb_col);
    }
    resp
}

pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    items: &[(T, &str)],
    active: T,
    tokens: &ThemeTokens,
) -> Option<T> {
    let mut picked = None;
    egui::Frame::NONE
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for &(value, label) in items {
                    let is_active = value == active;
                    let text_col = if is_active {
                        tokens.text
                    } else {
                        tokens.text_muted
                    };
                    let galley = ui.painter().layout_no_wrap(
                        label.to_owned(),
                        fonts::semibold(12.5),
                        text_col,
                    );
                    let size = vec2(galley.size().x + 20.0, 26.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    if ui.is_rect_visible(rect) {
                        if is_active {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(6),
                                tokens.surface_hover,
                            );
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0, tokens.border),
                                egui::StrokeKind::Inside,
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(
                                    tokens.text.r(),
                                    tokens.text.g(),
                                    tokens.text.b(),
                                    10,
                                ),
                            );
                        }
                        ui.painter().galley(
                            pos2(
                                rect.center().x - galley.size().x * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            text_col,
                        );
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() && !is_active {
                        picked = Some(value);
                    }
                }
            });
        });
    picked
}

pub fn keycap(ui: &mut Ui, text: &str, tokens: &ThemeTokens) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        fonts::mono(10.5),
        tokens.text_faint,
    );
    let size = vec2(galley.size().x + 10.0, 18.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(4), tokens.surface);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            fonts::mono(10.5),
            tokens.text_faint,
        );
    }
}

pub fn brand_wordmark(ui: &mut Ui, tokens: &ThemeTokens, size: f32) -> egui::Response {
    let inner = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        icons::icon_widget(ui, size + 2.0, Icon::BrandMark, tokens.accent);
        ui.add(
            egui::Label::new(
                RichText::new("spite-fy")
                    .font(fonts::semibold(size))
                    .color(tokens.text),
            )
            .selectable(false),
        );
    });
    let resp = ui.interact(
        inner.response.rect,
        ui.scope_id().with("brand_wordmark"),
        Sense::click(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
