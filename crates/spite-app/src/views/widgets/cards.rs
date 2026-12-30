use egui::{
    Align, Color32, CornerRadius, CursorIcon, Id, Image, Layout, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader;
use crate::theme;

use super::{
    CardResponse, ghost_icon_btn, row_wrapped_centered, section_heading, truncate_to_width,
};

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
        fonts::paint_icon(
            painter,
            rect.center(),
            icon::MUSIC,
            (rect.width().min(rect.height()) * 0.34).clamp(14.0, 36.0),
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
    let hover_raw = resp.hovered() || ui.rect_contains_pointer(alloc_rect);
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
            } else if is_playing
                || (look.play_hover_accent && ph > 0.1)
                || look.play_color == "accent"
            {
                theme::on_fill(accent)
            } else {
                Color32::WHITE
            };
            let glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
            fonts::paint_icon(
                p,
                draw_r.center(),
                glyph,
                (look.play_glyph_px * 1.45).clamp(13.0, 22.0),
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
            p.circle_filled(menu_r.center(), 13.0, theme::shade((0.55 + 0.2 * mh) * h));
            fonts::paint_icon(
                p,
                menu_r.center(),
                icon::ELLIPSIS_VERTICAL,
                14.0,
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

/// Positions are in slots so a resized song grid stays on the same column.
#[derive(Clone, Copy, Default)]
struct ShelfMotion {
    offset: f32,
    target: f32,
}

impl ShelfMotion {
    fn advance(&mut self, dt: f32, period: f32, step: f32) {
        // Keep the destination unwrapped while easing across either seam.
        self.offset += (self.target - self.offset) * (1.0 - (-18.0 * dt).exp());
        if (self.target - self.offset).abs() * step < 0.5 {
            self.offset = self.target;
        }
        let shift = (self.offset / period).floor() * period;
        self.offset -= shift;
        self.target -= shift;
    }
}

fn shelf_arrows(ui: &mut Ui, glyph_px: f32, box_px: f32, page: usize) -> f32 {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let right = ghost_icon_btn(ui, icon::CHEVRON_RIGHT, glyph_px, box_px, "Scroll right");
        let left = ghost_icon_btn(ui, icon::CHEVRON_LEFT, glyph_px, box_px, "Scroll left");
        if right.clicked() {
            page as f32
        } else if left.clicked() {
            -(page as f32)
        } else {
            0.0
        }
    })
    .inner
}

struct Shelf {
    salt: Id,
    count: usize,
    size: egui::Vec2,
    gap: f32,
    padding_y: f32,
    looping: bool,
}

impl Shelf {
    /// Scroll in the middle of three virtual copies and lay out only visible
    /// slots. Each slot is a media card or a whole column of songs.
    fn show(self, ui: &mut Ui, move_by: f32, mut draw: impl FnMut(&mut Ui, usize)) {
        if self.count == 0 {
            return;
        }
        let motion_id = self.salt.with(("motion", self.count));
        let step = self.size.x + self.gap;
        let period = self.count as f32;
        let mut motion = ShelfMotion::default();
        if self.looping {
            motion = ui.data(|d| d.get_temp(motion_id)).unwrap_or_default();
            if move_by != 0.0 {
                motion.target = motion.target.round() + move_by;
            }
            motion.advance(ui.input(|i| i.stable_dt.min(0.05)), period, step);
            if motion.offset != motion.target {
                ui.ctx().request_repaint();
            }
        }
        let base = if self.looping { period } else { 0.0 };
        let x = (base + motion.offset) * step;
        let slots = self.count * if self.looping { 3 } else { 1 };
        let scroll = ScrollArea::horizontal()
            .id_salt(self.salt.with("area"))
            .max_width(ui.available_width())
            .auto_shrink([false, true])
            .horizontal_scroll_offset(x)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show_viewport(ui, |ui, view| {
                ui.set_min_size(vec2(
                    slots as f32 * step - self.gap,
                    self.size.y + 2.0 * self.padding_y,
                ));
                let origin = ui.min_rect().min;
                let first = (view.left() / step).floor() as usize;
                let end = (view.right() / step).ceil() as usize;
                for slot in first..end.min(slots) {
                    let pos = origin + vec2(slot as f32 * step, self.padding_y);
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(slot)
                            .max_rect(Rect::from_min_size(pos, self.size))
                            .layout(Layout::top_down(Align::LEFT)),
                    );
                    draw(&mut child, slot % self.count);
                }
            });
        let actual = scroll.state.clamped_offset().x;
        if self.looping && (actual - x).abs() > 0.5 {
            // Wheel or drag input takes over from an arrow animation.
            motion.offset = (actual / step - base).rem_euclid(period);
            motion.target = motion.offset;
        }
        ui.data_mut(|d| d.insert_temp(motion_id, motion));
    }
}

pub fn horizontal_shelf<T>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    subtitle: Option<&str>,
    card_w: f32,
    items: &[T],
    mut draw: impl FnMut(&mut Ui, &T, f32),
) {
    const GAP: f32 = 12.0;
    let step = card_w + GAP;
    let avail = ui.available_width();
    let looping = items.len() > 1 && items.len() as f32 * step - GAP > avail;
    let mut move_by = 0.0;
    ui.horizontal(|ui| {
        section_heading(ui, title, subtitle);
        if looping {
            let visible = (avail / step).floor() as usize;
            move_by = shelf_arrows(ui, 16.0, 28.0, visible.div_ceil(2).max(1));
        }
    });
    ui.add_space(6.0);
    Shelf {
        salt: ui.make_persistent_id(id),
        count: items.len(),
        size: vec2(card_w, card_w + 44.0),
        gap: GAP,
        padding_y: 5.0,
        looping,
    }
    .show(ui, move_by, |ui, index| draw(ui, &items[index], card_w));
}

/// Computes `(visible_cols, col_width)` for `ytm-rs`-style multi-column compact song grids.
pub fn song_grid_col_metrics(available_w: f32, gap: f32) -> (usize, f32) {
    let avail = available_w.max(240.0);
    let visible_cols = (((avail + gap) / (290.0 + gap)).floor() as usize).clamp(1, 4);
    let col_w =
        ((avail - gap * (visible_cols.saturating_sub(1) as f32)) / visible_cols as f32).max(220.0);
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
    let gap = 14.0;
    let avail = ui.available_width().max(240.0);
    let (visible_cols, col_w) = song_grid_col_metrics(avail, gap);
    let rows_per_col = rows_per_col.max(1);
    let total_cols = total_items.div_ceil(rows_per_col);
    let looping = total_cols > visible_cols;
    let mut move_by = 0.0;

    let mut header_extra = Some(header_extra);
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        let arrow_reserve = if looping { 64.0 } else { 0.0 };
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
        if looping {
            ui.spacing_mut().item_spacing.x = 4.0;
            move_by = shelf_arrows(ui, 15.0, 26.0, visible_cols.div_ceil(2));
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

    Shelf {
        salt: ui.make_persistent_id(id),
        count: total_cols,
        size: vec2(col_w, grid_h),
        gap,
        padding_y: 0.0,
        looping,
    }
    .show(ui, move_by, |ui, col_idx| {
        ui.spacing_mut().item_spacing.y = row_gap;
        add_col(ui, col_idx, col_w);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_eases_across_both_seams_and_handles_repeated_clicks() {
        let mut m = ShelfMotion {
            offset: 0.0,
            target: -1.0,
        };
        m.advance(1.0 / 60.0, 10.0, 160.0);
        assert!((9.0..10.0).contains(&m.offset));
        for _ in 0..60 {
            m.advance(1.0 / 60.0, 10.0, 160.0);
        }
        assert_eq!(m.offset, 9.0);
        m.target += 3.0;
        m.advance(1.0 / 60.0, 10.0, 160.0);
        m.target += 3.0;
        for _ in 0..60 {
            m.advance(1.0 / 60.0, 10.0, 160.0);
        }
        assert_eq!(m.offset, 5.0);
    }

    #[test]
    fn song_grid_wraps_with_arrows_and_trackpad_and_keeps_position_on_resize() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let render = |width, tracks, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 330.0))),
                events,
                ..Default::default()
            };
            let mut shown = vec![];
            ctx.run_ui(input, |ui| {
                shown.clear();
                song_grid_shelf(
                    ui,
                    "songs",
                    "Quick Picks",
                    None,
                    4,
                    tracks,
                    |_| {},
                    |ui, col, w| {
                        let (rect, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
                        if rect.right() > 0.5 && rect.left() < width - 0.5 {
                            shown.push(col);
                        }
                    },
                );
            })
            .textures_delta
            .clear();
            shown
        };
        // Six columns, with just one track in the last one.
        let click = |pos| {
            for pressed in [true, false] {
                render(
                    1320.0,
                    21,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
            for _ in 0..40 {
                render(1320.0, 21, vec![]);
            }
        };
        assert_eq!(render(1320.0, 21, vec![]), [0, 1, 2, 3]);
        click(pos2(1277.0, 18.0));
        assert_eq!(render(1320.0, 21, vec![]), [4, 5, 0, 1]);
        assert_eq!(render(680.0, 21, vec![]), [4, 5]);
        assert_eq!(render(1320.0, 21, vec![]), [4, 5, 0, 1]);
        click(pos2(1307.0, 18.0));
        assert_eq!(render(1320.0, 21, vec![]), [0, 1, 2, 3]);

        // A partial swipe past the beginning reveals the last column on the left.
        render(
            1320.0,
            21,
            vec![
                egui::Event::PointerMoved(pos2(100.0, 80.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(60.0, 0.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Default::default(),
                },
            ],
        );
        for _ in 0..10 {
            render(1320.0, 21, vec![]);
        }
        assert_eq!(render(1320.0, 21, vec![]), [5, 0, 1, 2, 3]);
        assert_eq!(render(1320.0, 12, vec![]), [0, 1, 2]);
    }

    #[test]
    fn shelf_wraps_visible_cards_without_a_blank_tail() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        for (offset, count, expected) in [
            (0.0, 5, vec![0, 1, 2]),
            (4.0, 5, vec![4, 0, 1]),
            (4.0, 2, vec![0, 1]),
        ] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(470.0, 330.0))),
                ..Default::default()
            };
            let mut shown = vec![];
            ctx.run_ui(input, |ui| {
                shown.clear();
                let items: Vec<usize> = (0..count).collect();
                let key = ui.make_persistent_id("test").with(("motion", items.len()));
                ui.data_mut(|d| {
                    d.insert_temp(
                        key,
                        ShelfMotion {
                            offset,
                            target: offset,
                        },
                    )
                });
                horizontal_shelf(
                    ui,
                    "test",
                    "Cards",
                    None,
                    148.0,
                    &items,
                    |ui, &item, width| {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, 160.0), Sense::hover());
                        assert!(
                            (rect.left() - shown.len() as f32 * 160.0).abs() <= 0.5,
                            "{rect:?}"
                        );
                        shown.push(item);
                    },
                );
            })
            .textures_delta
            .clear();
            assert_eq!(shown, expected);
        }
    }
}
