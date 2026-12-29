use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::fonts;
use crate::preset::{self, ChipStyle};
use crate::theme;

use super::{row_wrapped_centered, truncate_to_width};

pub fn chip(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    let app = &preset::active().app;
    let look = &app.chip_look;
    let h = look.height.max(28.0);
    let r = app.chip_radius.unwrap_or(h * 0.5).clamp(0.0, 28.0) as u8;
    let w = if selected {
        look.selected_weight.unwrap_or(look.weight)
    } else {
        look.weight
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::weighted(w, 13.0), theme::text());
    let desired = vec2((galley.size().x + 26.0).max(52.0), h);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hv = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let draw_rect = rect.translate(vec2(0.0, -look.hover_lift * hv));
        let (fill, stroke, text_col) = match (app.chip, selected) {
            (ChipStyle::Accent, true) => {
                let f = if !look.selected_fill.is_empty() {
                    preset::paint(&look.selected_fill, accent)
                } else {
                    accent
                };
                (
                    theme::with_alpha(f, look.selected_alpha),
                    Stroke::NONE,
                    theme::on_fill(f),
                )
            }
            (_, true) => {
                let f = if !look.selected_fill.is_empty() {
                    preset::paint(&look.selected_fill, accent)
                } else if theme::light() {
                    Color32::from_gray(22)
                } else {
                    Color32::WHITE
                };
                let tc = if !look.selected_text.is_empty() {
                    preset::paint(&look.selected_text, accent)
                } else {
                    theme::on_fill(f)
                };
                (theme::with_alpha(f, look.selected_alpha), Stroke::NONE, tc)
            }
            (ChipStyle::Outline, false) => (
                theme::glass(0.04 + 0.06 * hv),
                Stroke::new(1.0, theme::glass(look.border.max(0.18))),
                theme::text(),
            ),
            (ChipStyle::Ghost, false) => (
                theme::glass(0.08 * hv),
                Stroke::NONE,
                theme::lerp_color(theme::text_dim(), theme::text(), hv),
            ),
            (_, false) => {
                let base_a = look.fill.unwrap_or(0.09);
                let hov_a = look.hover.unwrap_or(0.07);
                (
                    theme::glass(base_a + hov_a * hv),
                    if look.border > 0.0 {
                        Stroke::new(1.0, theme::glass(look.border))
                    } else {
                        Stroke::NONE
                    },
                    theme::text(),
                )
            }
        };
        p.rect_filled(draw_rect, CornerRadius::same(r), fill);
        if stroke != Stroke::NONE {
            p.rect_stroke(draw_rect, CornerRadius::same(r), stroke, StrokeKind::Inside);
        }
        let g = p.layout_no_wrap(label.to_owned(), fonts::weighted(w, 13.0), text_col);
        p.galley(draw_rect.center() - g.size() * 0.5, g, text_col);
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn primary_btn(ui: &mut Ui, label: &str, accent: Color32) -> Response {
    let fg = theme::on_fill(accent);
    let r = CornerRadius::same(preset::active().chrome.radius.clamp(6.0, 28.0) as u8);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(13.5), fg);
    let (rect, resp) = ui.allocate_exact_size(
        vec2((galley.size().x + 30.0).max(76.0), 34.0),
        Sense::click(),
    );
    let hv = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if ui.is_rect_visible(rect) {
        let fill = theme::lerp_color(accent, Color32::WHITE, 0.08 * hv);
        ui.painter().rect_filled(rect, r, fill);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn secondary_btn(ui: &mut Ui, label: &str) -> Response {
    let fg = theme::text();
    let r = CornerRadius::same(preset::active().chrome.radius.clamp(6.0, 28.0) as u8);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(
        vec2((galley.size().x + 26.0).max(68.0), 34.0),
        Sense::click(),
    );
    let hv = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if ui.is_rect_visible(rect) {
        let ctrl = &preset::active().app.controls;
        ui.painter().rect_filled(
            rect,
            r,
            theme::glass(ctrl.button_fill + ctrl.button_hover * hv),
        );
        let outline = if ctrl.ghost_outline > 0.0 {
            ctrl.ghost_outline
        } else if theme::light() {
            0.14
        } else {
            0.0
        };
        if outline > 0.0 {
            ui.painter().rect_stroke(
                rect,
                r,
                Stroke::new(1.0, theme::glass(outline)),
                StrokeKind::Inside,
            );
        }
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, fg);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn ghost_icon_btn(ui: &mut Ui, glyph: char, glyph_px: f32, box_px: f32, tip: &str) -> Response {
    ghost_icon_btn_colored(ui, glyph, glyph_px, box_px, theme::text_dim(), theme::text(), tip)
}

pub fn ghost_icon_btn_colored(
    ui: &mut Ui,
    glyph: char,
    glyph_px: f32,
    box_px: f32,
    idle_col: Color32,
    hover_col: Color32,
    tip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(box_px, box_px), Sense::click());
    let hv = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.1);
    if ui.is_rect_visible(rect) {
        if hv > 0.01 {
            ui.painter().circle_filled(
                rect.center(),
                box_px * 0.48,
                theme::glass(0.11 * hv * theme::hover_k()),
            );
        }
        let col = theme::lerp_color(idle_col, hover_col, hv);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph.to_string(),
            fonts::icon_font(glyph_px),
            col,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if !tip.is_empty() {
        resp.on_hover_text(tip)
    } else {
        resp
    }
}

pub fn link_label(ui: &mut Ui, text: &str, color: Color32, size: f32) -> Response {
    let max_w = ui.available_width();
    let galley = if max_w > 24.0 && max_w.is_finite() {
        truncate_to_width(ui.painter(), text, fonts::regular(size), color, max_w)
    } else {
        ui.painter()
            .layout_no_wrap(text.to_owned(), fonts::regular(size), color)
    };
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(0.0, 2.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let (draw_gal, draw_col) = if hovered {
            let hc = theme::text();
            let hg = if max_w > 24.0 && max_w.is_finite() {
                truncate_to_width(ui.painter(), text, fonts::regular(size), hc, max_w)
            } else {
                ui.painter()
                    .layout_no_wrap(text.to_owned(), fonts::regular(size), hc)
            };
            (hg, hc)
        } else {
            (galley, color)
        };
        ui.painter().galley(rect.min, draw_gal, draw_col);
        if hovered {
            ui.painter().hline(
                rect.left()..=rect.right(),
                rect.bottom() - 1.0,
                Stroke::new(1.0, draw_col),
            );
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn sort_tracks<T>(
    items: &mut [T],
    sort: crate::state::TrackSort,
    key_fn: impl Fn(&T) -> (&str, &str, &str, u32),
) {
    use crate::state::TrackSort;
    match sort {
        TrackSort::Default => {}
        TrackSort::Title => items.sort_by(|a, b| {
            key_fn(a)
                .0
                .to_lowercase()
                .cmp(&key_fn(b).0.to_lowercase())
        }),
        TrackSort::Artist => items.sort_by(|a, b| {
            key_fn(a)
                .1
                .to_lowercase()
                .cmp(&key_fn(b).1.to_lowercase())
        }),
        TrackSort::Album => items.sort_by(|a, b| {
            key_fn(a)
                .2
                .to_lowercase()
                .cmp(&key_fn(b).2.to_lowercase())
        }),
        TrackSort::Duration => items.sort_by_key(|t| key_fn(t).3),
    }
}

pub fn track_sort_chips(ui: &mut Ui, sort: &mut crate::state::TrackSort, accent: Color32) {
    use crate::state::TrackSort;
    row_wrapped_centered(ui, 30.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.label(fonts::rich_regular("Sort:", 12.0, theme::text_dim()));
        for s in TrackSort::ALL {
            if chip(ui, s.label(), *sort == s, accent).clicked() {
                *sort = s;
            }
        }
    });
}

pub fn ellipsis(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Interactive pill slider/scrubber with optional thumb and time tooltip support.
#[allow(clippy::too_many_arguments)]
pub fn scrubber(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value_ms: u32,
    max_ms: u32,
    width: f32,
    height: f32,
    track_col: Color32,
    fill_col: Color32,
    thumb_col: Color32,
    thumb_px: f32,
    enabled: bool,
) -> ScrubberResult {
    let id = Id::unique(&id_salt);
    let hit_h = height.max(16.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width.max(40.0), hit_h), Sense::click_and_drag());
    let drag_id = id.with("drag_f");
    let max_f = max_ms.max(1) as f32;
    let mut frac = if enabled && (resp.dragged() || resp.drag_stopped()) {
        ui.data(|d| d.get_temp::<f32>(drag_id))
            .unwrap_or_else(|| (value_ms as f32 / max_f).clamp(0.0, 1.0))
    } else {
        (value_ms as f32 / max_f).clamp(0.0, 1.0)
    };
    let mut committed = None;

    if enabled && (resp.dragged() || resp.clicked() || resp.drag_stopped()) {
        if let Some(pos) = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
        {
            frac = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        }
        if resp.clicked() || resp.drag_stopped() {
            committed = Some((frac * max_f).round() as u32);
            ui.data_mut(|d| d.remove_temp::<f32>(drag_id));
        } else if resp.dragged() {
            ui.data_mut(|d| d.insert_temp(drag_id, frac));
        }
    }

    let hover_frac = resp
        .hover_pos()
        .map(|p| ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0));
    let hv = theme::anim_bool(ui.ctx(), id.with("h"), resp.hovered() || resp.dragged(), 0.12);

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let line_h = height + 2.0 * hv;
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), line_h));
        let bar_r = CornerRadius::same((line_h * 0.5).ceil() as u8);
        p.rect_filled(bar, bar_r, track_col);
        let fill_w = (bar.width() * frac).max(if frac > 0.0 { 2.0 } else { 0.0 });
        p.rect_filled(
            Rect::from_min_size(bar.min, vec2(fill_w, bar.height())),
            bar_r,
            fill_col,
        );
        if enabled && thumb_px > 0.0 && (hv > 0.05 || thumb_px >= 6.0) {
            let r = thumb_px * (0.42 + 0.18 * hv);
            let thumb_x = (bar.left() + fill_w).clamp(bar.left() + r, (bar.right() - r).max(bar.left() + r));
            p.circle_filled(pos2(thumb_x, bar.center().y), r, thumb_col);
        }
    }

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    ScrubberResult {
        value_ms: (frac * max_f).round() as u32,
        committed,
        hover_ms: hover_frac.map(|f| (f * max_f).round() as u32),
        hover_x: resp.hover_pos().map(|p| p.x),
        rect,
    }
}

#[allow(dead_code)]
pub struct ScrubberResult {
    pub value_ms: u32,
    pub committed: Option<u32>,
    pub hover_ms: Option<u32>,
    pub hover_x: Option<f32>,
    pub rect: Rect,
}

/// Morphing circular spinner / loader ring.
pub fn paint_loader(ui: &Ui, center: Pos2, radius: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let p = ui.painter();
    let start = t * 3.8;
    let sweep = 2.0 + (t * 2.5).sin() * 1.1;
    let mut pts = Vec::with_capacity(20);
    for i in 0..=18 {
        let a = start + sweep * (i as f32 / 18.0);
        pts.push(pos2(center.x + radius * a.cos(), center.y + radius * a.sin()));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
    ui.ctx().request_repaint();
}

/// Toggle switch styled by `preset::active().app.toggle_look`.
pub fn toggle_switch(ui: &mut Ui, on: &mut bool, accent: Color32) -> Response {
    let look = &preset::active().app.toggle_look;
    let size = look.size.map_or(vec2(40.0, 22.0), |s| vec2(s[0], s[1]));
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = theme::anim_bool(ui.ctx(), resp.id.with("on"), *on, 0.16);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = CornerRadius::same((size.y * 0.5).ceil() as u8);
        let fill = theme::lerp_color(
            theme::glass(if theme::light() { 0.24 } else { 0.18 }),
            accent,
            t,
        );
        p.rect_filled(rect, r, fill);
        if look.outline || (*on && look.on_outline) || (theme::light() && !*on) {
            p.rect_stroke(
                rect,
                r,
                Stroke::new(1.0, theme::glass(if theme::light() { 0.18 } else { 0.24 })),
                StrokeKind::Inside,
            );
        }
        let knob_d = look.knob.unwrap_or(size.y - 6.0);
        let pad = (size.y - knob_d) * 0.5;
        let x = egui::lerp(rect.left() + pad + knob_d * 0.5..=rect.right() - pad - knob_d * 0.5, t);
        let off_knob = if theme::light() {
            Color32::WHITE
        } else {
            Color32::from_gray(230)
        };
        let knob_col = theme::lerp_color(off_knob, theme::on_fill(accent), t);
        p.circle_filled(pos2(x, rect.center().y), knob_d * 0.5, knob_col);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// Frosted or solid container helper for popovers and panels.
pub fn popover_frame(ui_style: &egui::Style) -> Frame {
    Frame::NONE
        .fill(theme::menu_fill_solid())
        .stroke(Stroke::new(
            1.0,
            theme::glass(preset::active().app.menu_border.max(0.10)),
        ))
        .corner_radius(CornerRadius::same(theme::menu_radius()))
        .inner_margin(Margin::same(8))
        .shadow(ui_style.visuals.popup_shadow)
}
