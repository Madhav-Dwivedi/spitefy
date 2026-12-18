use egui::{Color32, CornerRadius, Margin, Stroke, Vec2, pos2, vec2};

use crate::covers::CoverCache;

#[derive(Clone, Copy)]
pub struct ThemeTokens {
    pub window_bg: Color32,
    pub sidebar_bg: Color32,
    pub player_bg: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub danger: Color32,
    pub warning: Color32,
}

pub const DARK: ThemeTokens = ThemeTokens {
    window_bg: Color32::from_rgb(14, 14, 17),
    sidebar_bg: Color32::from_rgb(19, 19, 24),
    player_bg: Color32::from_rgb(20, 20, 26),
    surface: Color32::from_rgb(26, 26, 34),
    surface_hover: Color32::from_rgb(35, 35, 46),
    border: Color32::from_rgb(44, 44, 58),
    accent: Color32::from_rgb(29, 185, 84),
    accent_hover: Color32::from_rgb(30, 215, 96),
    text_primary: Color32::from_rgb(242, 242, 245),
    text_secondary: Color32::from_rgb(160, 160, 176),
    text_muted: Color32::from_rgb(108, 108, 124),
    danger: Color32::from_rgb(229, 83, 75),
    warning: Color32::from_rgb(217, 155, 38),
};

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = DARK.surface;
    visuals.panel_fill = DARK.window_bg;
    visuals.faint_bg_color = DARK.surface;
    visuals.extreme_bg_color = DARK.sidebar_bg;
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0, DARK.border);

    visuals.widgets.noninteractive.bg_fill = DARK.surface;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, DARK.text_secondary);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, DARK.border);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = DARK.surface;
    visuals.widgets.inactive.weak_bg_fill = DARK.surface;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, DARK.text_primary);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, DARK.border);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = DARK.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = DARK.surface_hover;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, DARK.text_primary);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(72, 72, 92));
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = Color32::from_rgb(44, 44, 58);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, DARK.text_primary);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, DARK.accent);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = DARK.accent.gamma_multiply(0.32);
    visuals.selection.stroke = Stroke::new(1.0, DARK.accent);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(14);
    ctx.set_global_style(style);
}

pub fn format_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn draw_cover(
    ui: &mut egui::Ui,
    covers: &mut CoverCache,
    url: &str,
    size: f32,
    rounding: u8,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if let Some(tex) = covers.get(ui.ctx(), url) {
            egui::Image::new((tex.id(), rect.size()))
                .corner_radius(CornerRadius::same(rounding))
                .paint_at(ui, rect);
        } else {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(rounding), DARK.surface_hover);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "♪",
                egui::FontId::proportional((size * 0.38).clamp(12.0, 36.0)),
                DARK.text_muted,
            );
        }
    }
    resp
}

pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(11.0)
                    .color(color)
                    .strong(),
            );
        });
}

/// Official circular Spotify attribution mark per Spotify Design Guidelines.
pub fn draw_spotify_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    let r = size * 0.5;
    painter.circle_filled(center, r, DARK.accent);

    let stroke = Stroke::new((size * 0.11).max(1.3), Color32::from_rgb(12, 12, 14));
    for (y_off, half_w, arc) in [
        (-r * 0.24, r * 0.52, r * 0.12),
        (r * 0.02, r * 0.44, r * 0.10),
        (r * 0.26, r * 0.34, r * 0.08),
    ] {
        let p0 = pos2(center.x - half_w, center.y + y_off + arc * 0.35);
        let p1 = pos2(center.x - half_w * 0.3, center.y + y_off - arc * 0.55);
        let p2 = pos2(center.x + half_w * 0.35, center.y + y_off - arc * 0.45);
        let p3 = pos2(center.x + half_w, center.y + y_off + arc * 0.4);
        painter.add(egui::Shape::line(vec![p0, p1, p2, p3], stroke));
    }
}

pub fn accent_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(Color32::from_rgb(10, 12, 12))
            .strong(),
    )
    .fill(DARK.accent);
    ui.add(btn)
}
