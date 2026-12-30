mod cards;
mod controls;
mod rows;

pub use cards::*;
pub use controls::*;
pub use rows::*;

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, pos2, vec2,
};

use crate::fonts::{self, icon};
use crate::preset;
use crate::theme;

#[allow(dead_code)]
#[derive(Clone, Copy, Default)]
pub struct CardResponse {
    pub open: bool,
    pub play: bool,
    pub menu: bool,
    pub menu_pos: Option<Pos2>,
    pub hovered: bool,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct RowResponse {
    pub play: bool,
    pub artist_clicked: bool,
    pub album_clicked: bool,
    pub toggle_save: bool,
    pub menu: bool,
    pub menu_pos: Option<Pos2>,
    pub drag_started: bool,
    pub dragging: bool,
    pub hovered: bool,
    pub rect: Rect,
}

impl Default for RowResponse {
    fn default() -> Self {
        Self {
            play: false,
            artist_clicked: false,
            album_clicked: false,
            toggle_save: false,
            menu: false,
            menu_pos: None,
            drag_started: false,
            dragging: false,
            hovered: false,
            rect: Rect::NOTHING,
        }
    }
}

pub fn matches_filter(query: &str, fields: &[&str]) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    fields.iter().any(|f| f.to_lowercase().contains(&q))
}

/// Where shuffled playback starts. Without it, "Shuffle" would always begin with track 1.
pub fn random_index(len: usize) -> usize {
    let nanos = std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.subsec_nanos() / 100);
    nanos as usize % len.max(1)
}

pub fn named(resp: Response, name: &str) -> Response {
    let text = name.to_owned();
    resp.on_hover_text(text)
}

/// Computes `(columns, item_width)` for responsive grids.
pub fn grid_metrics(available_w: f32, min_card_w: f32, gap: f32) -> (usize, f32) {
    let cols = ((available_w + gap) / (min_card_w + gap)).floor().max(1.0) as usize;
    let total_gap = gap * (cols.saturating_sub(1) as f32);
    let card_w = ((available_w - total_gap) / cols as f32).max(120.0);
    (cols, card_w)
}

pub fn truncate_to_width(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    if max_w <= 8.0 || text.is_empty() {
        return painter.layout_no_wrap(text.to_owned(), font, color);
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

pub fn row_centered<R>(ui: &mut Ui, min_h: f32, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    control_row(ui, min_h, false, add_contents)
}

pub fn row_wrapped_centered<R>(
    ui: &mut Ui,
    min_h: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    control_row(ui, min_h, true, add_contents)
}

// Give the row its actual height before the first widget is positioned.
// A nested horizontal layout otherwise starts at the parent's interaction height.
fn control_row<R>(
    ui: &mut Ui,
    min_h: f32,
    wrap: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let init = vec2(ui.available_size_before_wrap().x.max(1.0), min_h);
    ui.allocate_ui_with_layout(
        init,
        Layout::left_to_right(Align::Center).with_main_wrap(wrap),
        |ui| {
            ui.set_min_height(min_h);
            ui.spacing_mut().interact_size.y = min_h;
            add_contents(ui)
        },
    )
    .inner
}

pub fn text_input(ui: &mut Ui, value: &mut String, width: f32, hint: &str) -> Response {
    text_input_inner(ui, value, width, hint, false, false).0
}

pub fn text_input_clearable(
    ui: &mut Ui,
    value: &mut String,
    width: f32,
    hint: &str,
) -> (Response, bool) {
    text_input_inner(ui, value, width, hint, false, true)
}

pub fn text_input_password(ui: &mut Ui, value: &mut String, width: f32, hint: &str) -> Response {
    text_input_inner(ui, value, width, hint, true, false).0
}

fn text_input_inner(
    ui: &mut Ui,
    value: &mut String,
    width: f32,
    hint: &str,
    password: bool,
    clearable: bool,
) -> (Response, bool) {
    let p = preset::active();
    let r_px = p
        .app
        .input
        .map_or(p.chrome.radius, |i| i.radius)
        .clamp(6.0, 20.0) as u8;
    let fill_a = p.app.input.map_or(0.08, |i| i.fill.max(0.07));
    let w = width.max(60.0);
    let (rect, box_resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
    let te_id = box_resp.id.with("edit");
    let focused = ui.ctx().memory(|m| m.has_focus(te_id));
    let hovered = ui.rect_contains_pointer(rect);
    let hv = theme::anim_bool(ui.ctx(), box_resp.id.with("h"), hovered || focused, 0.12);

    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(r_px),
            theme::glass(fill_a + 0.02 * hv),
        );
    }

    let mut cleared = false;
    let show_clear = clearable && !value.is_empty();
    let clear_reserve = if show_clear {
        22.0 + ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let inner_rect = rect.shrink2(vec2(12.0, 6.0));
    let edit_rect = Rect::from_min_max(
        inner_rect.min,
        pos2(
            (inner_rect.right() - clear_reserve).max(inner_rect.left() + 40.0),
            inner_rect.bottom(),
        ),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().interact_size.y = edit_rect.height();
    let mut te = egui::TextEdit::singleline(value)
        .id(te_id)
        .frame(Frame::NONE)
        .align(egui::Align2::LEFT_CENTER)
        .hint_text(hint)
        .font(fonts::regular(13.5))
        .desired_width(edit_rect.width());
    if password {
        te = te.password(true);
    }
    let resp = child.add_sized(edit_rect.size(), te);

    if show_clear && ghost_icon_btn(&mut child, icon::X, 13.5, 22.0, "Clear search").clicked() {
        value.clear();
        cleared = true;
    }

    if ui.is_rect_visible(rect) {
        let now_focused = focused || resp.has_focus();
        let stroke_a = if now_focused {
            0.32
        } else if theme::light() {
            0.16 + 0.08 * hv
        } else {
            0.10 + 0.08 * hv
        };
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(r_px),
            Stroke::new(1.0, theme::glass(stroke_a)),
            StrokeKind::Inside,
        );
    }
    (resp, cleared)
}

pub fn section_heading(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    let app = &preset::active().app;
    let title_font = fonts::weighted(app.heading_weight, app.heading_px);
    let title_col = theme::text();
    let title_gal = ui
        .painter()
        .layout_no_wrap(title.to_owned(), title_font, title_col);

    let sub_col = theme::text_dim();
    let sub_gal = subtitle.filter(|s| !s.is_empty()).map(|sub| {
        ui.painter()
            .layout_no_wrap(sub.to_owned(), fonts::regular(13.0), sub_col)
    });

    let gap = if sub_gal.is_some() { 10.0 } else { 0.0 };
    let total_w = title_gal.size().x + sub_gal.as_ref().map_or(0.0, |g| gap + g.size().x);
    let total_h = title_gal
        .size()
        .y
        .max(sub_gal.as_ref().map_or(0.0, |g| g.size().y));
    let (rect, _) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // Use the shaped baseline of each font, including theme-specific metrics.
        let baseline = |g: &egui::Galley| {
            g.rows
                .first()
                .and_then(|row| row.glyphs.first().map(|glyph| row.pos.y + glyph.pos.y))
                .unwrap_or(g.size().y)
        };
        let title_pos = rect.min;
        let title_baseline = title_pos.y + baseline(&title_gal);
        let title_w = title_gal.size().x;
        p.galley(title_pos, title_gal, title_col);
        if let Some(sub) = sub_gal {
            let sub_y = title_baseline - baseline(&sub);
            p.galley(pos2(rect.left() + title_w + gap, sub_y), sub, sub_col);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{matches_filter, song_grid_col_metrics};

    #[test]
    fn matches_filter_handles_empty_and_case_insensitive() {
        assert!(matches_filter("", &["Midnight Drift", "Lana Del Rey"]));
        assert!(matches_filter("   ", &["Midnight Drift"]));
        assert!(matches_filter("drift", &["Midnight Drift", "Lana Del Rey"]));
        assert!(matches_filter("LANA", &["Midnight Drift", "Lana Del Rey"]));
        assert!(!matches_filter("daft", &["Midnight Drift", "Lana Del Rey"]));
    }

    #[test]
    fn song_grid_col_metrics_scales_across_widths() {
        let (cols_1280, w_1280) = song_grid_col_metrics(996.0, 14.0);
        assert_eq!(cols_1280, 3);
        assert!((w_1280 - 322.666).abs() < 1.0);

        let (cols_1600, w_1600) = song_grid_col_metrics(1320.0, 14.0);
        assert_eq!(cols_1600, 4);
        assert!((w_1600 - 319.5).abs() < 1.0);

        let (cols_medium, w_medium) = song_grid_col_metrics(680.0, 14.0);
        assert_eq!(cols_medium, 2);
        assert!((w_medium - 333.0).abs() < 1.0);

        let (cols_narrow, w_narrow) = song_grid_col_metrics(450.0, 14.0);
        assert_eq!(cols_narrow, 1);
        assert!((w_narrow - 450.0).abs() < 1.0);
    }
}
