//! Shared data-driven widgets matching `ytm-rs` visual language (cards, horizontal
//! shelves, borderless track rows, pill chips, frosted popovers, and buttons).

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Id, Image, Layout, Margin, Pos2, Rect,
    Response, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, ChipStyle};
use crate::shader;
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
    ui.horizontal(|ui| {
        ui.set_min_height(min_h);
        ui.spacing_mut().interact_size.y = min_h;
        ui.with_layout(Layout::left_to_right(Align::Center), add_contents)
            .inner
    })
    .inner
}

pub fn row_wrapped_centered<R>(
    ui: &mut Ui,
    min_h: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let init = vec2(ui.available_size_before_wrap().x.max(1.0), min_h);
    ui.allocate_ui_with_layout(
        init,
        Layout::left_to_right(Align::Center).with_main_wrap(true),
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
        ui.painter()
            .rect_filled(rect, CornerRadius::same(r_px), theme::glass(fill_a + 0.02 * hv));
    }

    let mut cleared = false;
    let show_clear = clearable && !value.is_empty();
    let clear_reserve = if show_clear { 26.0 } else { 0.0 };
    let inner_rect = rect.shrink2(vec2(12.0, 6.0));
    let edit_rect = Rect::from_min_max(
        inner_rect.min,
        pos2((inner_rect.right() - clear_reserve).max(inner_rect.left() + 40.0), inner_rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let mut te = egui::TextEdit::singleline(value)
        .id(te_id)
        .frame(Frame::NONE)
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
    let sub_gal = subtitle
        .filter(|s| !s.is_empty())
        .map(|sub| {
            ui.painter()
                .layout_no_wrap(sub.to_owned(), fonts::regular(13.0), sub_col)
        });

    let gap = if sub_gal.is_some() { 10.0 } else { 0.0 };
    let total_w = title_gal.size().x + sub_gal.as_ref().map_or(0.0, |g| gap + g.size().x);
    let total_h = title_gal.size().y.max(sub_gal.as_ref().map_or(0.0, |g| g.size().y));
    let (rect, _) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let title_pos = rect.min;
        let title_h = title_gal.size().y;
        let title_w = title_gal.size().x;
        p.galley(title_pos, title_gal, title_col);
        if let Some(sub) = sub_gal {
            // Align typographic baselines (~78% down the font box across sizes).
            let sub_y = title_pos.y + (title_h - sub.size().y) * 0.78;
            p.galley(pos2(rect.left() + title_w + gap, sub_y), sub, sub_col);
        }
    }
}

/// Paints rounded or circular art (or themed placeholder) with smooth hover zoom & dim.
#[allow(clippy::too_many_arguments)]
pub fn paint_cover(
    ui: &Ui,
    covers: &mut CoverCache,
    url: &str,
    rect: Rect,
    radius: f32,
    circle: bool,
    hover_t: f32,
    zoom_amt: f32,
    dim_amt: f32,
    tint: Color32,
) {
    let painter = ui.painter();
    let r = if circle {
        CornerRadius::same(255)
    } else {
        CornerRadius::same(radius.clamp(0.0, 255.0) as u8)
    };
    let img_rect = if zoom_amt > 0.0 && hover_t > 0.001 {
        rect.expand(rect.width().min(rect.height()) * (zoom_amt * 0.5 * hover_t))
    } else {
        rect
    };

    if let Some(tex) = covers.get(ui.ctx(), url) {
        let mut clipped = painter.clone();
        clipped.set_clip_rect(painter.clip_rect().intersect(rect));
        Image::new(tex)
            .fit_to_exact_size(img_rect.size())
            .corner_radius(r)
            .tint(tint)
            .paint_at(ui, img_rect);
    } else {
        painter.rect_filled(rect, r, theme::glass(0.08));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon::MUSIC.to_string(),
            fonts::icon_font((rect.width().min(rect.height()) * 0.34).clamp(14.0, 36.0)),
            theme::text_faint(),
        );
    }

    if dim_amt > 0.0 && hover_t > 0.001 {
        painter.rect_filled(rect, r, theme::shade((dim_amt * hover_t).clamp(0.0, 0.85)));
    }
}

/// Paints a card matching `ytm-rs` presets (hover lift, shadow, image zoom, bottom-right/center Play, 3-dot menu).
#[allow(clippy::too_many_arguments)]
pub fn media_card(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    title: &str,
    subtitle: &str,
    art_url: &str,
    circle: bool,
    is_playing: bool,
    accent: Color32,
) -> CardResponse {
    let app = &preset::active().app;
    let look = &app.card_look;
    let radius = theme::card_radius();
    let pad = 5.0;
    let art_dim = (width - pad * 2.0).max(64.0);
    let card_h = pad + art_dim + 6.0 + 18.0 + if subtitle.is_empty() { 2.0 } else { 16.0 } + 4.0;

    let id = ui.make_persistent_id(&id_salt);
    let (alloc_rect, resp) = ui.allocate_exact_size(vec2(width, card_h), Sense::click());
    let hover_raw = resp.hovered()
        || ui.rect_contains_pointer(alloc_rect);
    let h = theme::anim_bool(ui.ctx(), id.with("h"), hover_raw, 0.14);
    let lift = look.lift_px * h;
    let rect = alloc_rect.translate(vec2(0.0, -lift));

    let mut out = CardResponse {
        hovered: hover_raw,
        ..Default::default()
    };

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let card_r = CornerRadius::same((radius + 6.0).clamp(0.0, 36.0) as u8);

        if let Some([y_off, blur, a]) = look.shadow
            && (h > 0.01 || look.shadow_rest)
        {
            let sa = if look.shadow_rest { a } else { a * h };
            p.rect_filled(
                rect.translate(vec2(0.0, y_off * 0.5)).expand(blur * 0.06),
                card_r,
                theme::shade(sa * 0.35),
            );
        }

        if app.card_fill > 0.0 || h > 0.01 {
            let fill_a = app.card_fill + 0.055 * h * theme::hover_k();
            p.rect_filled(rect, card_r, theme::glass(fill_a));
        }
        if app.card_stroke > 0.0 {
            p.rect_stroke(
                rect,
                card_r,
                Stroke::new(1.0, theme::glass(app.card_stroke)),
                StrokeKind::Inside,
            );
        }

        let art_rect = Rect::from_min_size(
            pos2(rect.left() + pad, rect.top() + pad),
            vec2(art_dim, art_dim),
        );
        paint_cover(
            ui,
            covers,
            art_url,
            art_rect,
            radius,
            circle,
            h,
            look.image_zoom,
            look.image_dim,
            Color32::WHITE,
        );

        if look.image_outline > 0.0 {
            let r = if circle {
                CornerRadius::same(255)
            } else {
                CornerRadius::same(radius.clamp(0.0, 255.0) as u8)
            };
            p.rect_stroke(
                art_rect,
                r,
                Stroke::new(1.0, theme::glass(look.image_outline)),
                StrokeKind::Inside,
            );
        }

        // Play button overlay on hover or active playing card
        let play_vis = if is_playing { 1.0 } else { h };
        if play_vis > 0.02 {
            let btn_sz = (look.play_px * (0.9 + 0.1 * play_vis)).min(art_dim * 0.45);
            let center = if look.play_center {
                art_rect.center()
            } else {
                pos2(
                    art_rect.right() - btn_sz * 0.5 - 10.0,
                    art_rect.bottom() - btn_sz * 0.5 - 10.0,
                )
            };
            let play_rect = Rect::from_center_size(center, vec2(btn_sz, btn_sz));
            let play_resp = ui.interact(play_rect, id.with("play"), Sense::click());
            let ph = theme::anim_bool(ui.ctx(), id.with("ph"), play_resp.hovered(), 0.1);
            let scale = 1.0 + (look.play_hover_scale - 1.0) * ph;
            let draw_r = Rect::from_center_size(center, vec2(btn_sz * scale, btn_sz * scale));

            if let Some(glass) = app.glass.card_play
                && shader::glass_ready()
                && !look.play_bare
            {
                shader::frost(
                    p,
                    draw_r,
                    shader::Frost {
                        look: glass,
                        radius: draw_r.width() * 0.5,
                        opacity: play_vis,
                        fade: 0.0,
                    },
                );
            }

            if !look.play_bare {
                let fill = if !look.play_color.is_empty() {
                    preset::paint(&look.play_color, accent)
                } else if (look.play_hover_accent && ph > 0.1) || is_playing {
                    accent
                } else {
                    theme::shade(
                        look.play_hover_alpha
                            .filter(|_| ph > 0.1)
                            .unwrap_or(look.play_alpha)
                            .max(0.55),
                    )
                };
                p.circle_filled(
                    draw_r.center(),
                    draw_r.width() * 0.5,
                    theme::with_alpha(fill, play_vis),
                );
                if look.play_ring > 0.0 {
                    p.circle_stroke(
                        draw_r.center(),
                        draw_r.width() * 0.5,
                        Stroke::new(look.play_ring, theme::glass(0.28 * play_vis)),
                    );
                }
            }

            let glyph_col = if !look.play_glyph_color.is_empty() {
                preset::paint(&look.play_glyph_color, accent)
            } else if is_playing || (look.play_hover_accent && ph > 0.1) || look.play_color == "accent" {
                theme::on_fill(accent)
            } else {
                Color32::WHITE
            };
            let glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
            p.text(
                draw_r.center() + vec2(if is_playing { 0.0 } else { 1.0 }, 0.0),
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                fonts::icon_font((look.play_glyph_px * 1.45).clamp(13.0, 22.0)),
                theme::with_alpha(glyph_col, play_vis),
            );
            if play_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if play_resp.clicked() {
                out.play = true;
            }
        }

        // Top-right 3-dot overflow menu button on hover
        if h > 0.08 {
            let menu_r = Rect::from_center_size(
                pos2(art_rect.right() - 18.0, art_rect.top() + 18.0),
                vec2(26.0, 26.0),
            );
            let menu_resp = ui.interact(menu_r, id.with("menu"), Sense::click());
            let mh = theme::anim_bool(ui.ctx(), id.with("mh"), menu_resp.hovered(), 0.1);
            p.circle_filled(
                menu_r.center(),
                13.0,
                theme::shade((0.55 + 0.2 * mh) * h),
            );
            p.text(
                menu_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::ELLIPSIS_VERTICAL.to_string(),
                fonts::icon_font(14.0),
                Color32::WHITE.gamma_multiply(h),
            );
            if menu_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if menu_resp.clicked() {
                out.menu = true;
                out.menu_pos = Some(menu_r.center());
            }
        }

        // Card title & subtitle
        let text_left = rect.left() + pad + 2.0;
        let text_w = (art_dim - 4.0).max(40.0);
        let title_col = if is_playing {
            if theme::light() {
                theme::deepen(accent, theme::bg(), 3.2)
            } else {
                accent
            }
        } else {
            theme::text()
        };
        let title_galley = truncate_to_width(
            p,
            title,
            fonts::weighted(look.title_weight, look.title_px),
            title_col,
            text_w,
        );
        let title_h = title_galley.size().y;
        let title_pos = pos2(text_left, art_rect.bottom() + 6.0);
        let mut text_clip = p.clone();
        text_clip.set_clip_rect(p.clip_rect().intersect(Rect::from_min_size(
            pos2(text_left, art_rect.bottom() + 3.0),
            vec2(text_w, (rect.bottom() - art_rect.bottom()).max(20.0)),
        )));
        text_clip.galley(title_pos, title_galley, title_col);

        if !subtitle.is_empty() {
            let sub_col = theme::with_alpha(theme::text_dim(), look.subtitle_alpha);
            let sub_galley = truncate_to_width(p, subtitle, fonts::regular(12.0), sub_col, text_w);
            text_clip.galley(
                pos2(text_left, title_pos.y + title_h + 2.0),
                sub_galley,
                sub_col,
            );
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() && !out.play && !out.menu {
        out.open = true;
    }
    if resp.secondary_clicked() {
        out.menu = true;
        out.menu_pos = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .or(Some(rect.center()));
    }
    out
}

/// Horizontal scrolling shelf with hover left/right scroll buttons, matching `ytm-rs`.
pub fn horizontal_shelf(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    subtitle: Option<&str>,
    height: f32,
    add_contents: impl FnOnce(&mut Ui),
) {
    let salt = Id::unique(id);
    let offset_id = salt.with("scroll_x");
    let last_x = ui.data(|d| d.get_temp::<f32>(offset_id).unwrap_or(0.0));
    let mut pending_x: Option<f32> = None;

    ui.horizontal(|ui| {
        section_heading(ui, title, subtitle);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let btn_right = ghost_icon_btn(ui, icon::CHEVRON_RIGHT, 16.0, 28.0, "Scroll right");
            let btn_left = ghost_icon_btn(ui, icon::CHEVRON_LEFT, 16.0, 28.0, "Scroll left");
            if btn_right.clicked() {
                pending_x = Some(last_x + 380.0);
            }
            if btn_left.clicked() {
                pending_x = Some((last_x - 380.0).max(0.0));
            }
        });
    });
    ui.add_space(6.0);

    let mut area = ScrollArea::horizontal()
        .id_salt(salt.with("area"))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(target) = pending_x {
        area = area.horizontal_scroll_offset(target);
    }

    let scroll = area.show(ui, |ui| {
        ui.set_min_height(height + 10.0);
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            add_contents(ui);
        });
    });

    let clamped = scroll.state.clamped_offset().x.max(0.0);
    ui.data_mut(|d| d.insert_temp(offset_id, clamped));
}

/// Computes `(visible_cols, col_width)` for `ytm-rs`-style multi-column compact song grids.
pub fn song_grid_col_metrics(available_w: f32, gap: f32) -> (usize, f32) {
    let avail = available_w.max(240.0);
    let visible_cols = (((avail + gap) / (290.0 + gap)).floor() as usize).clamp(1, 4);
    let col_w = ((avail - gap * (visible_cols.saturating_sub(1) as f32)) / visible_cols as f32)
        .max(220.0);
    (visible_cols, col_w)
}

/// `ytm-rs`-style horizontal-paging song grid with `rows_per_col` compact rows per column.
#[allow(clippy::too_many_arguments)]
pub fn song_grid_shelf(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    subtitle: Option<&str>,
    rows_per_col: usize,
    total_items: usize,
    header_extra: impl FnOnce(&mut Ui),
    mut add_col: impl FnMut(&mut Ui, usize, f32),
) {
    let salt = Id::unique(id);
    let offset_id = salt.with("scroll_x");
    let gap = 14.0;
    let avail = ui.available_width().max(240.0);
    let (visible_cols, col_w) = song_grid_col_metrics(avail, gap);
    let rows_per_col = rows_per_col.max(1);
    let total_cols = total_items.div_ceil(rows_per_col);
    let step = col_w + gap;
    let max_scroll = ((total_cols as f32 * step - gap) - avail).max(0.0);
    let last_x = ui
        .data(|d| d.get_temp::<f32>(offset_id).unwrap_or(0.0))
        .clamp(0.0, max_scroll);
    let mut pending_x: Option<f32> = None;

    let mut header_extra = Some(header_extra);
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        let arrow_reserve = if total_cols > visible_cols { 64.0 } else { 0.0 };
        let left_w = (avail - arrow_reserve).max(160.0);
        ui.allocate_ui_with_layout(
            vec2(left_w, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                section_heading(ui, title, subtitle);
                if avail >= 560.0
                    && let Some(extra) = header_extra.take()
                {
                    extra(ui);
                }
            },
        );
        if total_cols > visible_cols {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let can_left = last_x > 1.0;
                let can_right = last_x < max_scroll - 1.0;
                let right_col = if can_right { theme::text_dim() } else { theme::text_faint() };
                let left_col = if can_left { theme::text_dim() } else { theme::text_faint() };
                let btn_right = ghost_icon_btn_colored(
                    ui,
                    icon::CHEVRON_RIGHT,
                    15.0,
                    26.0,
                    right_col,
                    theme::text(),
                    "Scroll right",
                );
                let btn_left = ghost_icon_btn_colored(
                    ui,
                    icon::CHEVRON_LEFT,
                    15.0,
                    26.0,
                    left_col,
                    theme::text(),
                    "Scroll left",
                );
                if btn_right.clicked() && can_right {
                    pending_x = Some((last_x + visible_cols as f32 * step).clamp(0.0, max_scroll));
                }
                if btn_left.clicked() && can_left {
                    pending_x = Some((last_x - visible_cols as f32 * step).clamp(0.0, max_scroll));
                }
            });
        }
    });
    if let Some(extra) = header_extra {
        row_wrapped_centered(ui, 30.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            extra(ui);
        });
    }
    ui.add_space(6.0);

    let row_h = (preset::active().app.row_look.height - 4.0).clamp(42.0, 46.0);
    let row_gap = 2.0;
    let grid_h = rows_per_col as f32 * row_h + (rows_per_col.saturating_sub(1) as f32) * row_gap;

    let mut area = ScrollArea::horizontal()
        .id_salt(salt.with("area"))
        .max_width(avail)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(target) = pending_x {
        area = area.horizontal_scroll_offset(target);
    }

    let scroll = area.show(ui, |ui| {
        ui.set_min_height(grid_h);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for col_idx in 0..total_cols {
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    ui.spacing_mut().item_spacing.y = row_gap;
                    add_col(ui, col_idx, col_w);
                });
            }
        });
    });

    let clamped = scroll.state.clamped_offset().x.clamp(0.0, max_scroll);
    ui.data_mut(|d| d.insert_temp(offset_id, clamped));
}

/// Paints a subtle selection border & tint over a track row when multi-selected.
pub fn paint_row_selection(ui: &Ui, rect: Rect, selected: bool, accent: Color32) {
    if !selected || !ui.is_rect_visible(rect) {
        return;
    }
    let r = CornerRadius::same(preset::active().app.row_look.radius.clamp(0.0, 24.0) as u8);
    ui.painter()
        .rect_filled(rect, r, theme::with_alpha(accent, 0.14));
    ui.painter().rect_stroke(
        rect,
        r,
        Stroke::new(1.0, theme::with_alpha(accent, 0.55)),
        StrokeKind::Inside,
    );
}

#[derive(Clone, Copy, Default)]
pub struct BulkActionChoice {
    pub play_next: bool,
    pub add_to_queue: bool,
    pub remove_from_playlist: bool,
    pub clear: bool,
}

/// Floating action bar shown when 2+ tracks are selected in a track table.
pub fn bulk_action_bar(
    ui: &mut Ui,
    count: usize,
    accent: Color32,
    can_remove: bool,
) -> BulkActionChoice {
    let mut choice = BulkActionChoice::default();
    Frame::NONE
        .fill(theme::with_alpha(accent, 0.14))
        .stroke(Stroke::new(1.0, theme::with_alpha(accent, 0.45)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            row_wrapped_centered(ui, 30.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.label(fonts::rich_semibold(
                    format!("{count} tracks selected"),
                    13.0,
                    theme::text(),
                ));
                ui.add_space(6.0);
                if primary_btn(ui, "Play Next", accent).clicked() {
                    choice.play_next = true;
                }
                if secondary_btn(ui, "Add to Queue").clicked() {
                    choice.add_to_queue = true;
                }
                if can_remove && secondary_btn(ui, "Remove from Playlist").clicked() {
                    choice.remove_from_playlist = true;
                }
                if secondary_btn(ui, "Clear (Esc)").clicked() {
                    choice.clear = true;
                }
            });
        });
    choice
}

/// Floating ghost badge near the pointer while dragging one or more tracks.
pub fn paint_track_drag_ghost(ctx: &egui::Context, label: &str, count: usize, accent: Color32) {
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    egui::Area::new(Id::unique("track_drag_ghost"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + vec2(14.0, 14.0))
        .show(ctx, |ui| {
            Frame::NONE
                .fill(theme::panel(0.92))
                .stroke(Stroke::new(1.2, theme::with_alpha(accent, 0.85)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    let text = if count > 1 {
                        format!("{count} tracks · Drop on playlist or Queue")
                    } else {
                        format!("{label} · Drop on playlist or Queue")
                    };
                    ui.label(fonts::rich_semibold(text, 12.0, theme::text()));
                });
        });
}

/// Borderless track row styled from `preset::active().app.row_look`.
#[allow(clippy::too_many_arguments)]
pub fn track_row(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    index: Option<usize>,
    thumb_url: &str,
    title: &str,
    artist: &str,
    album: Option<&str>,
    duration_ms: u32,
    is_current: bool,
    is_playing: bool,
    is_saved: bool,
    accent: Color32,
    show_like: bool,
) -> RowResponse {
    track_row_inner(
        ui,
        covers,
        id_salt,
        width,
        index,
        thumb_url,
        title,
        artist,
        album,
        duration_ms,
        is_current,
        is_playing,
        is_saved,
        accent,
        show_like,
        false,
        true,
    )
}

/// Borderless album track row without repeated album artwork thumbnail.
#[allow(clippy::too_many_arguments)]
pub fn album_track_row(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    track_number: usize,
    title: &str,
    artist: &str,
    duration_ms: u32,
    is_current: bool,
    is_playing: bool,
    is_saved: bool,
    accent: Color32,
    show_like: bool,
) -> RowResponse {
    track_row_inner(
        ui,
        covers,
        id_salt,
        width,
        Some(track_number.saturating_sub(1)),
        "",
        title,
        artist,
        None,
        duration_ms,
        is_current,
        is_playing,
        is_saved,
        accent,
        show_like,
        false,
        false,
    )
}

/// Borderless track row supporting vertical drag-and-drop reordering.
#[allow(clippy::too_many_arguments)]
pub fn track_row_reorderable(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    index: Option<usize>,
    thumb_url: &str,
    title: &str,
    artist: &str,
    album: Option<&str>,
    duration_ms: u32,
    is_current: bool,
    is_playing: bool,
    is_saved: bool,
    accent: Color32,
    show_like: bool,
) -> RowResponse {
    track_row_inner(
        ui,
        covers,
        id_salt,
        width,
        index,
        thumb_url,
        title,
        artist,
        album,
        duration_ms,
        is_current,
        is_playing,
        is_saved,
        accent,
        show_like,
        true,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn track_row_inner(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    index: Option<usize>,
    thumb_url: &str,
    title: &str,
    artist: &str,
    album: Option<&str>,
    duration_ms: u32,
    is_current: bool,
    is_playing: bool,
    is_saved: bool,
    accent: Color32,
    show_like: bool,
    _reorderable: bool,
    show_thumb: bool,
) -> RowResponse {
    let app = &preset::active().app;
    let look = &app.row_look;
    let h_px = look.height.max(42.0);
    let thumb_px = look.thumb_px.clamp(32.0, h_px - 8.0);
    let id = ui.make_persistent_id(&id_salt);
    let sense = Sense::click_and_drag();
    let (alloc_rect, resp) = ui.allocate_exact_size(vec2(width, h_px), sense);
    let hovered = resp.hovered() || ui.rect_contains_pointer(alloc_rect);
    let h = theme::anim_bool(ui.ctx(), id.with("h"), hovered, 0.12);
    let rect = alloc_rect.translate(vec2(0.0, -look.hover_lift * h));

    let mut out = RowResponse {
        hovered,
        rect: alloc_rect,
        drag_started: resp.drag_started(),
        dragging: resp.dragged(),
        ..Default::default()
    };

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let row_r = CornerRadius::same(look.radius.clamp(0.0, 24.0) as u8);

        if is_current {
            let accent_fg = theme::accent_fg(accent);
            let cur_col = if !look.current_color.is_empty() {
                preset::paint(&look.current_color, accent)
            } else {
                theme::glass(look.current)
            };
            p.rect_filled(rect, row_r, cur_col);
            if look.current_bar > 0.0 {
                let bar = Rect::from_min_size(
                    pos2(rect.left() + 2.0, rect.top() + 8.0),
                    vec2(look.current_bar, rect.height() - 16.0),
                );
                p.rect_filled(bar, CornerRadius::same(2), accent_fg);
            }
        } else if h > 0.01 {
            p.rect_filled(rect, row_r, theme::glass(look.hover * h * theme::hover_k()));
        }

        if look.hover_border > 0.0 && h > 0.01 {
            p.rect_stroke(
                rect,
                row_r,
                Stroke::new(1.0, theme::glass(look.hover_border * h)),
                StrokeKind::Inside,
            );
        }
        if look.separator > 0.0 {
            p.hline(
                rect.left() + look.pad..=rect.right() - look.pad,
                rect.bottom(),
                Stroke::new(1.0, theme::glass(look.separator)),
            );
        }

        let accent_fg = theme::accent_fg(accent);
        let mut x = rect.left() + look.pad;
        let show_pause = is_current && is_playing;
        if let Some(idx) = index {
            let num_rect = Rect::from_center_size(
                pos2(x + 12.0, rect.center().y),
                vec2(24.0, 24.0),
            );
            if hovered {
                p.text(
                    num_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if show_pause { icon::PAUSE } else { icon::PLAY }.to_string(),
                    fonts::icon_font(13.5),
                    if is_current { accent_fg } else { theme::text() },
                );
            } else {
                let num_col = if is_current { accent_fg } else { theme::text_faint() };
                p.text(
                    num_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", idx + 1),
                    fonts::mono(12.0),
                    num_col,
                );
            }
            x += 30.0;
        }

        let text_left = if show_thumb {
            let thumb_rect = Rect::from_center_size(
                pos2(x + thumb_px * 0.5, rect.center().y),
                vec2(thumb_px, thumb_px),
            );
            let tr = look.thumb_radius.unwrap_or(theme::thumb_radius());
            paint_cover(
                ui,
                covers,
                thumb_url,
                thumb_rect,
                tr,
                false,
                if is_current { 1.0 } else { h },
                look.image_zoom,
                if is_current || hovered { look.image_dim } else { 0.0 },
                Color32::WHITE,
            );
            if (hovered || is_current) && index.is_none() {
                let play_glyph = if show_pause { icon::PAUSE } else { icon::PLAY };
                p.text(
                    thumb_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    play_glyph.to_string(),
                    fonts::icon_font(15.0),
                    Color32::WHITE,
                );
            }
            thumb_rect.right() + 12.0
        } else {
            x + 6.0
        };

        // Right-side controls: [duration] [heart] [3-dot menu]
        let mut right_x = rect.right() - look.pad;
        if !look.hover_menu || h > 0.05 {
            let menu_r = Rect::from_center_size(pos2(right_x - 14.0, rect.center().y), vec2(28.0, 28.0));
            let m_resp = ui.interact(menu_r, id.with("menu"), Sense::click());
            if m_resp.hovered() {
                p.circle_filled(menu_r.center(), 13.0, theme::glass(0.10));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            p.text(
                menu_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::ELLIPSIS_VERTICAL.to_string(),
                fonts::icon_font(14.5),
                theme::text_dim(),
            );
            if m_resp.clicked() {
                out.menu = true;
                out.menu_pos = Some(menu_r.center());
            }
        }
        right_x -= 34.0;

        if show_like {
            let heart_r = Rect::from_center_size(pos2(right_x - 14.0, rect.center().y), vec2(28.0, 28.0));
            let l_resp = ui.interact(heart_r, id.with("like"), Sense::click());
            if l_resp.hovered() {
                p.circle_filled(heart_r.center(), 13.0, theme::glass(0.10));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let heart_col = if is_saved {
                if theme::light() {
                    theme::deepen(accent, theme::bg(), 3.0)
                } else {
                    accent
                }
            } else if h > 0.05 {
                theme::text_dim()
            } else {
                theme::text_faint()
            };
            p.text(
                heart_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::HEART.to_string(),
                fonts::icon_font(14.5),
                heart_col,
            );
            if l_resp.clicked() {
                out.toggle_save = true;
            }
            right_x -= 32.0;
        }

        if duration_ms > 0 {
            p.text(
                pos2(right_x - 4.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                theme::format_ms(duration_ms),
                fonts::mono(12.0),
                theme::text_faint(),
            );
            right_x -= 52.0;
        }

        // Title + Artist (+ optional Album column on wide rows)
        let show_album = album.is_some_and(|a| !a.is_empty()) && width > 620.0;
        let album_w = if show_album { (width * 0.24).clamp(110.0, 220.0) } else { 0.0 };
        let main_w = (right_x - text_left - album_w - 12.0).max(80.0);

        let title_col = if is_current {
            if theme::light() {
                theme::deepen(accent, theme::bg(), 3.2)
            } else {
                accent
            }
        } else {
            theme::text()
        };

        let title_galley =
            truncate_to_width(p, title, fonts::semibold(14.0), title_col, main_w);
        let byline_col = theme::with_alpha(theme::text_dim(), look.byline_alpha);
        let artist_galley =
            truncate_to_width(p, artist, fonts::regular(12.5), byline_col, main_w);
        let title_h = title_galley.size().y;
        let artist_h = artist_galley.size().y;
        let gap = 2.0;
        let block_top = rect.center().y - (title_h + gap + artist_h) * 0.5;

        let mut main_clip = p.clone();
        main_clip.set_clip_rect(p.clip_rect().intersect(Rect::from_min_size(
            pos2(text_left, rect.top() + 2.0),
            vec2(main_w, rect.height() - 4.0),
        )));
        main_clip.galley(pos2(text_left, block_top), title_galley, title_col);

        let artist_rect = Rect::from_min_size(
            pos2(text_left, block_top + title_h + gap),
            vec2(artist_galley.size().x.min(main_w), artist_h.max(15.0)),
        );
        let artist_resp = ui.interact(artist_rect, id.with("artist"), Sense::click());
        let (draw_artist_gal, draw_artist_col) = if artist_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            (
                truncate_to_width(p, artist, fonts::regular(12.5), theme::text(), main_w),
                theme::text(),
            )
        } else {
            (artist_galley, byline_col)
        };
        main_clip.galley(artist_rect.min, draw_artist_gal, draw_artist_col);
        if artist_resp.clicked() {
            out.artist_clicked = true;
        }

        if let Some(alb) = album
            && show_album
        {
            let alb_x = text_left + main_w + 10.0;
            let alb_galley = truncate_to_width(
                p,
                alb,
                fonts::regular(12.5),
                theme::text_dim(),
                album_w,
            );
            let alb_h = alb_galley.size().y;
            let alb_rect = Rect::from_min_size(
                pos2(alb_x, rect.center().y - alb_h * 0.5),
                vec2(alb_galley.size().x.min(album_w), alb_h.max(18.0)),
            );
            let alb_resp = ui.interact(alb_rect, id.with("album"), Sense::click());
            let (draw_alb_gal, draw_alb_col) = if alb_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                (
                    truncate_to_width(p, alb, fonts::regular(12.5), theme::text(), album_w),
                    theme::text(),
                )
            } else {
                (alb_galley, theme::text_dim())
            };
            let mut alb_clip = p.clone();
            alb_clip.set_clip_rect(p.clip_rect().intersect(Rect::from_min_size(
                pos2(alb_x, rect.top() + 2.0),
                vec2(album_w, rect.height() - 4.0),
            )));
            alb_clip.galley(alb_rect.min, draw_alb_gal, draw_alb_col);
            if alb_resp.clicked() {
                out.album_clicked = true;
            }
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() && !out.menu && !out.toggle_save && !out.artist_clicked && !out.album_clicked {
        out.play = true;
    }
    if resp.secondary_clicked() {
        out.menu = true;
        out.menu_pos = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .or(Some(rect.center()));
    }
    out
}

/// Compact `ytm-rs`-style borderless track row for dense multi-column song grids.
/// Omits index number and duration, shows heart only when saved or hovered, and dims
/// the `36px` cover with a play/pause glyph on hover/active playback.
#[allow(clippy::too_many_arguments)]
pub fn compact_track_row(
    ui: &mut Ui,
    covers: &mut CoverCache,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    thumb_url: &str,
    title: &str,
    artist: &str,
    is_current: bool,
    is_playing: bool,
    is_saved: bool,
    accent: Color32,
) -> RowResponse {
    let app = &preset::active().app;
    let look = &app.row_look;
    let h_px = (look.height - 4.0).clamp(42.0, 46.0);
    let thumb_px = 36.0;
    let pad = 6.0;
    let id = ui.make_persistent_id(&id_salt);
    let (alloc_rect, resp) = ui.allocate_exact_size(vec2(width, h_px), Sense::click());
    let hovered = resp.hovered() || ui.rect_contains_pointer(alloc_rect);
    let h = theme::anim_bool(ui.ctx(), id.with("h"), hovered, 0.12);
    let rect = alloc_rect.translate(vec2(0.0, -look.hover_lift * h));

    let mut out = RowResponse {
        hovered,
        rect: alloc_rect,
        ..Default::default()
    };

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let row_r = CornerRadius::same(look.radius.clamp(0.0, 20.0) as u8);
        let accent_fg = theme::accent_fg(accent);

        if is_current {
            let cur_col = if !look.current_color.is_empty() {
                preset::paint(&look.current_color, accent)
            } else {
                theme::glass(look.current)
            };
            p.rect_filled(rect, row_r, cur_col);
            if look.current_bar > 0.0 {
                let bar = Rect::from_min_size(
                    pos2(rect.left() + 2.0, rect.top() + 7.0),
                    vec2(look.current_bar, rect.height() - 14.0),
                );
                p.rect_filled(bar, CornerRadius::same(2), accent_fg);
            }
        } else if h > 0.01 {
            p.rect_filled(rect, row_r, theme::glass(look.hover * h * theme::hover_k()));
        }

        if look.hover_border > 0.0 && h > 0.01 {
            p.rect_stroke(
                rect,
                row_r,
                Stroke::new(1.0, theme::glass(look.hover_border * h)),
                StrokeKind::Inside,
            );
        }
        if look.separator > 0.0 {
            p.hline(
                rect.left() + pad..=rect.right() - pad,
                rect.bottom(),
                Stroke::new(1.0, theme::glass(look.separator)),
            );
        }

        let thumb_rect = Rect::from_center_size(
            pos2(rect.left() + pad + thumb_px * 0.5, rect.center().y),
            vec2(thumb_px, thumb_px),
        );
        let tr = look.thumb_radius.unwrap_or(theme::thumb_radius()).min(6.0);
        paint_cover(
            ui,
            covers,
            thumb_url,
            thumb_rect,
            tr,
            false,
            if is_current || hovered { 1.0 } else { h },
            look.image_zoom,
            if is_current || hovered {
                look.image_dim.max(0.35)
            } else {
                0.0
            },
            Color32::WHITE,
        );
        if hovered || is_current {
            let play_glyph = if is_current && is_playing {
                icon::PAUSE
            } else {
                icon::PLAY
            };
            p.text(
                thumb_rect.center(),
                egui::Align2::CENTER_CENTER,
                play_glyph.to_string(),
                fonts::icon_font(14.5),
                Color32::WHITE,
            );
        }

        let mut right_x = rect.right() - pad;
        if !look.hover_menu || h > 0.05 {
            let menu_r = Rect::from_center_size(
                pos2(right_x - 12.0, rect.center().y),
                vec2(24.0, 24.0),
            );
            let m_resp = ui.interact(menu_r, id.with("menu"), Sense::click());
            if m_resp.hovered() {
                p.circle_filled(menu_r.center(), 11.5, theme::glass(0.10));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            p.text(
                menu_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::ELLIPSIS_VERTICAL.to_string(),
                fonts::icon_font(14.0),
                theme::text_dim(),
            );
            if m_resp.clicked() {
                out.menu = true;
                out.menu_pos = Some(menu_r.center());
            }
        }
        right_x -= 28.0;

        if is_saved || hovered {
            let heart_r = Rect::from_center_size(
                pos2(right_x - 12.0, rect.center().y),
                vec2(24.0, 24.0),
            );
            let l_resp = ui.interact(heart_r, id.with("like"), Sense::click());
            if l_resp.hovered() {
                p.circle_filled(heart_r.center(), 11.5, theme::glass(0.10));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let heart_col = if is_saved {
                accent_fg
            } else {
                theme::text_dim()
            };
            p.text(
                heart_r.center(),
                egui::Align2::CENTER_CENTER,
                icon::HEART.to_string(),
                fonts::icon_font(13.5),
                heart_col,
            );
            if l_resp.clicked() {
                out.toggle_save = true;
            }
            right_x -= 26.0;
        }

        let text_left = thumb_rect.right() + 10.0;
        let main_w = (right_x - text_left - 6.0).max(60.0);
        let title_col = if is_current { accent_fg } else { theme::text() };
        let title_galley =
            truncate_to_width(p, title, fonts::semibold(13.5), title_col, main_w);
        let byline_col = theme::with_alpha(theme::text_dim(), look.byline_alpha);
        let artist_galley =
            truncate_to_width(p, artist, fonts::regular(12.0), byline_col, main_w);
        let title_h = title_galley.size().y;
        let artist_h = artist_galley.size().y;
        let gap = 1.5;
        let block_top = rect.center().y - (title_h + gap + artist_h) * 0.5;

        let mut main_clip = p.clone();
        main_clip.set_clip_rect(p.clip_rect().intersect(Rect::from_min_size(
            pos2(text_left, rect.top() + 2.0),
            vec2(main_w, rect.height() - 4.0),
        )));
        main_clip.galley(pos2(text_left, block_top), title_galley, title_col);

        let artist_rect = Rect::from_min_size(
            pos2(text_left, block_top + title_h + gap),
            vec2(artist_galley.size().x.min(main_w), artist_h.max(14.0)),
        );
        let artist_resp = ui.interact(artist_rect, id.with("artist"), Sense::click());
        let (draw_artist_gal, draw_artist_col) = if artist_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            (
                truncate_to_width(p, artist, fonts::regular(12.0), theme::text(), main_w),
                theme::text(),
            )
        } else {
            (artist_galley, byline_col)
        };
        main_clip.galley(artist_rect.min, draw_artist_gal, draw_artist_col);
        if artist_resp.clicked() {
            out.artist_clicked = true;
        }
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() && !out.menu && !out.toggle_save && !out.artist_clicked {
        out.play = true;
    }
    if resp.secondary_clicked() {
        out.menu = true;
        out.menu_pos = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .or(Some(rect.center()));
    }
    out
}

/// Filter / navigation chip styled by `preset::active().app.chip` & `chip_look`.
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
