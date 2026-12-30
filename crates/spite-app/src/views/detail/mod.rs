//! Detail views for Playlists, Albums, Artists, and Made For You mixes matching `ytm-rs` hero headers.

mod album;
mod artist;
mod mix;
mod playlist;

use egui::{Color32, CornerRadius, Frame, Margin, Rect, Ui, pos2, vec2};

use crate::covers::CoverCache;
use crate::fonts;
use crate::preset;
use crate::theme;
use crate::views::widgets;

pub use album::draw_album;
pub use artist::draw_artist;
pub use mix::draw_mix;
pub use playlist::draw_playlist;

pub(super) fn hero_header(
    ui: &mut Ui,
    covers: &mut CoverCache,
    art_url: &str,
    circle: bool,
    accent: Color32,
    body: impl FnOnce(&mut Ui),
) {
    let gradient_amt = preset::active()
        .app
        .header_gradient
        .map_or(0.08, |[a, b]| a.max(b));
    let frame = Frame::NONE
        .fill(theme::with_alpha(
            accent,
            gradient_amt.clamp(0.0, 0.25) * 0.45,
        ))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18));

    frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let art_dim = 176.0;
            let (rect, resp) = ui.allocate_exact_size(vec2(art_dim, art_dim), egui::Sense::hover());
            let hv = theme::anim_bool(ui.ctx(), resp.id.with("art_h"), resp.hovered(), 0.14);
            if let Some([y_off, _, a]) = preset::active().app.header_art_shadow {
                let r = if circle {
                    CornerRadius::same(255)
                } else {
                    CornerRadius::same(theme::card_radius().clamp(0.0, 255.0) as u8)
                };
                ui.painter().rect_filled(
                    rect.translate(vec2(0.0, y_off * 0.4)).expand(2.0),
                    r,
                    theme::shade(a * 0.45),
                );
            }
            let art_rect =
                Rect::from_min_size(pos2(rect.left(), rect.top()), vec2(art_dim, art_dim));
            widgets::paint_cover(
                ui,
                covers,
                art_url,
                art_rect,
                theme::card_radius(),
                circle,
                hv,
                (preset::active().app.header_art_hover - 1.0).max(0.0),
                0.0,
                Color32::WHITE,
            );
            ui.add_space(20.0);
            ui.vertical(body);
        });
    });
}

pub(super) fn loading_row(ui: &mut Ui, msg: &str, accent: Color32) {
    widgets::row_centered(ui, 24.0, |ui| {
        let r = ui
            .allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover())
            .0;
        widgets::paint_loader(ui, r.center(), 8.0, accent);
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(msg, 13.5, theme::text_dim()));
    });
}

pub(super) fn format_album_runtime(total_ms: u64) -> String {
    let total_secs = total_ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours} hr {mins} min")
    } else if mins > 0 {
        format!("{mins} min {secs} sec")
    } else {
        format!("{secs} sec")
    }
}
