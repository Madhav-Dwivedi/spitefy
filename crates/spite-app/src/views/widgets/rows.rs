use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Rect, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::theme;

use super::{
    RowResponse, paint_cover, primary_btn, row_wrapped_centered, secondary_btn, truncate_to_width,
};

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

static COMPACT_ROWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_compact_rows(compact: bool) {
    COMPACT_ROWS.store(compact, std::sync::atomic::Ordering::Relaxed);
}

pub fn track_row_height() -> f32 {
    if COMPACT_ROWS.load(std::sync::atomic::Ordering::Relaxed) {
        36.0
    } else {
        preset::active().app.row_look.height.max(42.0)
    }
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
    show_thumb: bool,
) -> RowResponse {
    let app = &preset::active().app;
    let look = &app.row_look;
    let h_px = track_row_height();
    let max_thumb = (h_px - 8.0).max(20.0);
    let thumb_px = look.thumb_px.clamp(20.0, max_thumb);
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

