//! Custom frameless title bar with curved top-right notch (or classic Windows buttons),
//! window drag strip preserving search box selection, snap layouts, and Win32 DWM frame subclassing,
//! ported from `grapedjuice/ytm-rs` (GPL-3.0).

use egui::{
    Color32, CursorIcon, Id, Pos2, Rect, ResizeDirection, Sense, Stroke, Ui, ViewportCommand, pos2,
    vec2,
};

use crate::fonts;
use crate::theme;

use super::widgets;

/// The top row height across the shell.
pub const HEIGHT: f32 = 56.0;
const NOTCH_H: f32 = 32.0;
pub const NOTCH_BUTTON: egui::Vec2 = vec2(30.0, 24.0);
const NOTCH_TOP: f32 = 3.0;
const NOTCH_GAP: f32 = 2.0;
const NOTCH_PAD_EDGE: f32 = 3.0;
const NOTCH_PAD_IN: f32 = 8.0;
const NOTCH_FLARE: f32 = 8.0;
const NOTCH_SEP: f32 = 7.0;
const BUTTONS_W: f32 = 3.0 * NOTCH_BUTTON.x + 2.0 * NOTCH_GAP;
const CLASSIC_BUTTON_W: f32 = 46.0;
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

fn notch_curve() -> u8 {
    theme::corner(14.0) as u8
}

pub fn button_radius() -> f32 {
    theme::corner(7.0)
}

pub fn custom() -> bool {
    cfg!(windows) && std::env::var_os("SPITE_NATIVE_TITLEBAR").is_none()
}

pub fn own_row() -> bool {
    custom()
}

pub fn set_fullscreen(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("titlebar-fullscreen"), on));
}

fn shown(ctx: &egui::Context) -> bool {
    own_row()
        && !ctx.data(|d| {
            d.get_temp::<bool>(Id::unique("titlebar-fullscreen"))
                .unwrap_or(false)
        })
        && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

pub fn set_classic(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("titlebar-classic"), on));
}

fn classic(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<bool>(Id::unique("titlebar-classic"))
            .unwrap_or(false)
    })
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Start,
    End,
}

#[derive(Clone, Copy, Default)]
struct Taken {
    pass: u64,
    end: f32,
    start: f32,
    last_end: f32,
}

fn taken(ctx: &egui::Context) -> Taken {
    let pass = ctx.cumulative_pass_nr();
    let t = ctx
        .data(|d| d.get_temp::<Taken>(Id::unique("notch-taken")))
        .unwrap_or_default();
    if t.pass == pass {
        t
    } else {
        Taken {
            pass,
            end: 0.0,
            start: 0.0,
            last_end: t.end,
        }
    }
}

fn items_w(taken: f32) -> f32 {
    (taken - NOTCH_GAP).max(0.0)
}

fn notch_body(ctx: &egui::Context, side: Side, end: f32, start: f32) -> Option<Rect> {
    if !notch_shown(ctx) {
        return None;
    }
    let s = ctx.content_rect();
    let px = 1.0 / ctx.pixels_per_point();
    let snap = |x: f32| (x / px).round() * px;
    match side {
        Side::End => {
            let items = items_w(end);
            let w = NOTCH_PAD_EDGE
                + BUTTONS_W
                + if items > 0.0 { NOTCH_SEP + items } else { 0.0 }
                + NOTCH_PAD_IN;
            Some(Rect::from_min_max(
                pos2(snap(s.right() - w), s.top()),
                pos2(s.right(), snap(s.top() + NOTCH_H)),
            ))
        }
        Side::Start => {
            let items = items_w(start);
            (items > 0.0).then(|| {
                Rect::from_min_max(
                    s.min,
                    pos2(
                        snap(s.left() + NOTCH_PAD_EDGE + items + NOTCH_PAD_IN),
                        snap(s.top() + NOTCH_H),
                    ),
                )
            })
        }
    }
}

pub fn buttons_rect(ctx: &egui::Context) -> Option<Rect> {
    if classic(ctx) {
        return classic_rect(ctx);
    }
    let t = taken(ctx);
    notch_body(ctx, Side::End, t.end.max(t.last_end), 0.0)
        .map(|b| b.with_min_x(b.left() - NOTCH_FLARE))
}

#[allow(dead_code)]
fn notch_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, Id::unique("window-buttons"))
}

#[allow(dead_code)]
fn notch_items_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, Id::unique("notch-items"))
}

#[allow(dead_code)]
pub fn notch_ui(ui: &mut Ui, side: Side, w: f32) -> Option<Ui> {
    let ctx = ui.ctx();
    if !notch_shown(ctx) {
        return None;
    }
    let s = ctx.content_rect();
    let mut t = taken(ctx);
    let (x0, x1, layout) = match side {
        Side::End => {
            let right = s.right() - NOTCH_PAD_EDGE - BUTTONS_W - NOTCH_SEP - t.end;
            t.end += w + NOTCH_GAP;
            (
                right - w,
                right,
                egui::Layout::right_to_left(egui::Align::Center),
            )
        }
        Side::Start => {
            let left = s.left() + NOTCH_PAD_EDGE + t.start;
            t.start += w + NOTCH_GAP;
            (
                left,
                left + w,
                egui::Layout::left_to_right(egui::Align::Center),
            )
        }
    };
    ctx.data_mut(|d| d.insert_temp(Id::unique("notch-taken"), t));
    ctx.set_sublayer(notch_layer(), notch_items_layer());
    let rect = Rect::from_x_y_ranges(
        x0..=x1,
        s.top() + NOTCH_TOP..=s.top() + NOTCH_TOP + NOTCH_BUTTON.y,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .layer_id(notch_items_layer())
            .max_rect(rect)
            .layout(layout),
    );
    child.set_clip_rect(s);
    child.set_opacity(1.0);
    child.spacing_mut().item_spacing.x = 0.0;
    Some(child)
}

pub fn notch_shown(ctx: &egui::Context) -> bool {
    custom() && shown(ctx) && !classic(ctx)
}

fn classic_rect(ctx: &egui::Context) -> Option<Rect> {
    (custom() && shown(ctx)).then(|| {
        let screen = ctx.content_rect();
        Rect::from_min_size(
            pos2(screen.right() - 3.0 * CLASSIC_BUTTON_W, screen.top()),
            vec2(3.0 * CLASSIC_BUTTON_W, HEIGHT),
        )
    })
}

pub fn notch_highlight(ui: &Ui, r: Rect, h: f32, down: bool) {
    if h > 0.0 {
        ui.painter().rect_filled(
            r,
            button_radius(),
            theme::glass(if down { 0.20 } else { 0.14 } * h),
        );
    }
}

#[allow(dead_code)]
pub fn notch_button(ui: &mut Ui, glyph: char, size: f32, name: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(NOTCH_BUTTON, Sense::click());
    let resp = widgets::named(resp, name).on_hover_cursor(CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || on, 0.12);
    notch_highlight(ui, r, h, resp.is_pointer_button_down_on());
    fonts::paint_icon(
        ui.painter(),
        r.center(),
        glyph,
        size,
        theme::lerp_color(theme::text_dim(), theme::text(), h),
    );
    resp
}

fn notch_fill() -> Color32 {
    if theme::light() {
        theme::with_alpha(Color32::WHITE, 0.55)
    } else {
        theme::with_alpha(Color32::BLACK, 0.42)
    }
}

fn paint_notch(painter: &egui::Painter, body: Rect, side: Side, fill: Color32) {
    let corner = match side {
        Side::End => egui::CornerRadius {
            sw: notch_curve(),
            ..Default::default()
        },
        Side::Start => egui::CornerRadius {
            se: notch_curve(),
            ..Default::default()
        },
    };
    painter.rect_filled(body, corner, fill);
    let px = 1.0 / painter.ctx().pixels_per_point();
    let (k, c, from, to) = match side {
        Side::End => (
            body.left_top(),
            pos2(body.left() - NOTCH_FLARE, body.top() + NOTCH_FLARE),
            -std::f32::consts::FRAC_PI_2,
            0.0,
        ),
        Side::Start => (
            body.right_top(),
            pos2(body.right() + NOTCH_FLARE, body.top() + NOTCH_FLARE),
            -std::f32::consts::FRAC_PI_2,
            -std::f32::consts::PI,
        ),
    };
    let clear = theme::with_alpha(fill, 0.0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(k, fill);
    const N: u32 = 12;
    for i in 0..=N {
        let a = from + (to - from) * i as f32 / N as f32;
        let dir = vec2(a.cos(), a.sin());
        mesh.colored_vertex(c + dir * (NOTCH_FLARE + px / 2.0), fill);
        mesh.colored_vertex(c + dir * (NOTCH_FLARE - px / 2.0), clear);
    }
    for i in 0..N {
        let (s0, t0, s1, t1) = (1 + 2 * i, 2 + 2 * i, 3 + 2 * i, 4 + 2 * i);
        mesh.add_triangle(0, s0, s1);
        mesh.add_triangle(s0, t0, s1);
        mesh.add_triangle(t0, t1, s1);
    }
    painter.add(mesh);
}

fn overlap(ctx: &egui::Context, row: Rect) -> f32 {
    buttons_rect(ctx).map_or(0.0, |b| (row.right() - b.left()).max(0.0))
}

pub fn right_gap(ctx: &egui::Context, row: Rect, normal: f32) -> f32 {
    let o = overlap(ctx, row);
    if o > 0.0 { o + 10.0 } else { normal }
}

pub fn sync(ctx: &egui::Context, _full: bool) {
    #[cfg(windows)]
    frame::snap_forget(ctx);
    #[cfg(not(windows))]
    let _ = ctx;
}

pub fn drag_area_over_search(ui: &Ui, rect: Rect, id: &str) {
    drag_area_with(ui, rect, id, true);
}

pub fn drag_area(ui: &Ui, rect: Rect, id: &str) {
    drag_area_with(ui, rect, id, false);
}

pub fn drag_area_no_maximize(ui: &Ui, rect: Rect, id: &str) {
    if !shown(ui.ctx()) {
        return;
    }
    let _ = drag_strip_with(ui, rect, id, false);
}

fn drag_area_with(ui: &Ui, rect: Rect, id: &str, avoid_search: bool) {
    if !shown(ui.ctx()) {
        return;
    }
    if drag_strip_with(ui, rect, id, avoid_search).double_clicked() {
        let max = maximized(ui.ctx());
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
}

fn drag_strip_with(ui: &Ui, rect: Rect, id: &str, avoid_search: bool) -> egui::Response {
    ui.interact(rect, Id::unique(("titlebar-drag-block", id)), Sense::DRAG);
    let resp = ui.interact(rect, Id::unique(("titlebar-drag", id)), Sense::CLICK);
    let pressed_here = resp.id.with("pressed");
    let (pressed, down, dragging, press) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.is_decidedly_dragging(),
            i.pointer.press_origin(),
        )
    });
    if pressed {
        let here = resp.is_pointer_button_down_on();
        ui.ctx().data_mut(|d| d.insert_temp(pressed_here, here));
    } else if !down {
        ui.ctx().data_mut(|d| d.remove::<bool>(pressed_here));
    }
    let in_box = avoid_search && press.is_some_and(|p| in_search_box(ui.ctx(), p));
    if !in_box
        && !resp.double_clicked()
        && down
        && dragging
        && ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(pressed_here))
            .unwrap_or(false)
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    resp
}

const SEARCH_BOX: &str = "search-box-rect";
const SEARCH_BOX_STALE: u64 = 2;

pub fn set_search_box(ctx: &egui::Context, rect: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::unique(SEARCH_BOX), (rect, pass)));
}

fn in_search_box(ctx: &egui::Context, pos: Pos2) -> bool {
    let seen = ctx.data(|d| d.get_temp::<(Rect, u64)>(Id::unique(SEARCH_BOX)));
    press_in_search_box(pos, seen, ctx.cumulative_pass_nr())
}

fn press_in_search_box(pos: Pos2, seen: Option<(Rect, u64)>, now: u64) -> bool {
    seen.is_some_and(|(rect, pass)| {
        now <= pass.saturating_add(SEARCH_BOX_STALE) && rect.contains(pos)
    })
}

fn window_button_hit(r: Rect, screen: Rect, notch_bottom: f32, close: bool) -> Rect {
    Rect::from_min_max(
        pos2(r.left(), screen.top()),
        pos2(if close { screen.right() } else { r.right() }, notch_bottom),
    )
}

pub fn window_buttons(ctx: &egui::Context) {
    if classic(ctx) {
        return classic_buttons(ctx);
    }
    let t = taken(ctx);
    let Some(body) = notch_body(ctx, Side::End, t.end, 0.0) else {
        return;
    };
    let start = notch_body(ctx, Side::Start, 0.0, t.start);
    let max = maximized(ctx);
    let screen = ctx.content_rect();
    egui::Area::new(Id::unique("window-buttons"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let fill = notch_fill();
            for (b, side) in [(Some(body), Side::End), (start, Side::Start)] {
                let Some(b) = b else { continue };
                paint_notch(ui.painter(), b, side, fill);
                drag_area(
                    ui,
                    b,
                    if side == Side::End {
                        "notch-end"
                    } else {
                        "notch-start"
                    },
                );
            }
            let items = items_w(t.end);
            if items > 0.0 {
                let x = screen.right() - NOTCH_PAD_EDGE - BUTTONS_W - NOTCH_SEP / 2.0;
                let mid = screen.top() + NOTCH_TOP + NOTCH_BUTTON.y / 2.0;
                ui.painter().vline(
                    x,
                    mid - 7.0..=mid + 7.0,
                    Stroke::new(1.0, theme::glass(0.18)),
                );
            }
            let left = screen.right() - NOTCH_PAD_EDGE - BUTTONS_W;
            for (i, (kind, name)) in kinds(max).into_iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(
                        left + i as f32 * (NOTCH_BUTTON.x + NOTCH_GAP),
                        screen.top() + NOTCH_TOP,
                    ),
                    NOTCH_BUTTON,
                );
                let hit = window_button_hit(r, screen, body.bottom(), kind == Kind::Close);
                let resp = ui.interact(hit, Id::unique(("window-button", i)), Sense::click());
                let resp = widgets::named(resp, name);
                let snap = if kind.maximizes() {
                    snap(
                        ui,
                        if max {
                            hit
                        } else {
                            hit.with_min_y(screen.top() + EDGE)
                        },
                    )
                } else {
                    Snap::default()
                };
                paint_button(ui, r, kind, &resp, snap, false);
                if resp.has_focus() {
                    ui.painter().rect_stroke(
                        r,
                        button_radius(),
                        Stroke::new(1.5, theme::text()),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() || snap.clicked {
                    ctx.send_viewport_cmd(kind.command());
                }
            }
        });
}

fn classic_buttons(ctx: &egui::Context) {
    let Some(rect) = classic_rect(ctx) else {
        return;
    };
    let max = maximized(ctx);
    egui::Area::new(Id::unique("window-buttons"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            for (i, (kind, name)) in kinds(max).into_iter().enumerate() {
                let r = Rect::from_min_size(
                    rect.min + vec2(i as f32 * CLASSIC_BUTTON_W, 0.0),
                    vec2(CLASSIC_BUTTON_W, HEIGHT),
                );
                let hit = if kind == Kind::Close {
                    r.with_max_x(ctx.content_rect().right())
                } else {
                    r
                };
                let resp = widgets::named(
                    ui.interact(
                        hit,
                        Id::unique(("classic-window-button", i)),
                        Sense::click(),
                    ),
                    name,
                );
                let top = ctx.content_rect().top() + if max { 0.0 } else { EDGE };
                let snap = if kind.maximizes() {
                    snap(ui, r.with_min_y(top))
                } else {
                    Snap::default()
                };
                paint_button(ui, r, kind, &resp, snap, true);
                if resp.has_focus() {
                    ui.painter().rect_stroke(
                        r.shrink(3.0),
                        3.0,
                        Stroke::new(1.5, theme::text()),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() || snap.clicked {
                    ctx.send_viewport_cmd(kind.command());
                }
            }
        });
}

fn kinds(max: bool) -> [(Kind, &'static str); 3] {
    [
        (Kind::Minimize, "Minimize"),
        if max {
            (Kind::Restore, "Restore")
        } else {
            (Kind::Maximize, "Maximize")
        },
        (Kind::Close, "Close"),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Kind {
    fn maximizes(self) -> bool {
        matches!(self, Self::Maximize | Self::Restore)
    }

    fn command(self) -> ViewportCommand {
        match self {
            Self::Minimize => ViewportCommand::Minimized(true),
            Self::Maximize => ViewportCommand::Maximized(true),
            Self::Restore => ViewportCommand::Maximized(false),
            Self::Close => ViewportCommand::Close,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Snap {
    hovered: bool,
    down: bool,
    clicked: bool,
}

fn snap(ui: &Ui, hit: Rect) -> Snap {
    #[cfg(windows)]
    return frame::snap(ui, hit);
    #[cfg(not(windows))]
    {
        let _ = (ui, hit);
        Snap::default()
    }
}

fn paint_button(ui: &Ui, r: Rect, kind: Kind, resp: &egui::Response, snap: Snap, classic: bool) {
    let h = theme::anim_bool(
        ui.ctx(),
        resp.id.with("h"),
        resp.hovered() || snap.hovered,
        0.1,
    );
    let down = resp.is_pointer_button_down_on() || snap.down;
    let p = ui.painter();
    let radius = if classic { 0.0 } else { button_radius() };
    let fg = if kind == Kind::Close {
        let red = match (classic, down) {
            (true, true) => Color32::from_rgb(0x94, 0x1F, 0x15),
            (true, false) => Color32::from_rgb(0xC4, 0x2B, 0x1C),
            (false, true) => Color32::from_rgb(0xB8, 0x0F, 0x1D),
            (false, false) => Color32::from_rgb(0xE8, 0x11, 0x23),
        };
        if h > 0.0 {
            p.rect_filled(r, radius, red.gamma_multiply(h));
        }
        theme::lerp_color(theme::text_dim(), Color32::WHITE, h)
    } else {
        if !classic {
            notch_highlight(ui, r, h, down);
        } else if h > 0.0 {
            p.rect_filled(r, 0.0, theme::glass(if down { 0.16 } else { 0.10 } * h));
        }
        theme::lerp_color(theme::text_dim(), theme::text(), h)
    };

    let px = 1.0 / ui.ctx().pixels_per_point();
    let snap_pt = |pt: Pos2| {
        pos2(
            (pt.x / px).round() * px + px / 2.0,
            (pt.y / px).round() * px + px / 2.0,
        )
    };
    let c = snap_pt(r.center());
    let s = Stroke::new(1.0, fg);
    match kind {
        Kind::Minimize => {
            p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
        }
        Kind::Maximize => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(10.0, 10.0)),
                if classic { 1.0 } else { 2.0 },
                s,
                egui::StrokeKind::Middle,
            );
        }
        Kind::Restore => {
            p.rect_stroke(
                Rect::from_center_size(c + vec2(-1.0, 1.0), vec2(8.0, 8.0)),
                if classic { 1.0 } else { 1.5 },
                s,
                egui::StrokeKind::Middle,
            );
            let b = Rect::from_center_size(c + vec2(1.0, -1.0), vec2(8.0, 8.0));
            p.line_segment([pos2(b.left() + 2.0, b.top()), b.right_top()], s);
            p.line_segment([b.right_top(), pos2(b.right(), b.bottom() - 2.0)], s);
        }
        Kind::Close => {
            p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
            p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], s);
        }
    }
}

pub fn resize_edges(ctx: &egui::Context) {
    if !custom() || !shown(ctx) || maximized(ctx) {
        return;
    }
    let s = ctx.content_rect();
    let (l, r, t, b) = (s.left(), s.right(), s.top(), s.bottom());
    let edges = [
        (
            Rect::from_min_max(pos2(l + CORNER, t), pos2(r - CORNER, t + EDGE)),
            ResizeDirection::North,
            CursorIcon::ResizeNorth,
        ),
        (
            Rect::from_min_max(pos2(l + CORNER, b - EDGE), pos2(r - CORNER, b)),
            ResizeDirection::South,
            CursorIcon::ResizeSouth,
        ),
        (
            Rect::from_min_max(pos2(l, t + CORNER), pos2(l + EDGE, b - CORNER)),
            ResizeDirection::West,
            CursorIcon::ResizeWest,
        ),
        (
            Rect::from_min_max(pos2(r - EDGE, t + CORNER), pos2(r, b - CORNER)),
            ResizeDirection::East,
            CursorIcon::ResizeEast,
        ),
        (
            Rect::from_min_max(pos2(l, t), pos2(l + CORNER, t + EDGE)),
            ResizeDirection::NorthWest,
            CursorIcon::ResizeNorthWest,
        ),
        (
            Rect::from_min_max(pos2(l, t), pos2(l + EDGE, t + CORNER)),
            ResizeDirection::NorthWest,
            CursorIcon::ResizeNorthWest,
        ),
        (
            Rect::from_min_max(pos2(r - CORNER, t), pos2(r, t + EDGE)),
            ResizeDirection::NorthEast,
            CursorIcon::ResizeNorthEast,
        ),
        (
            Rect::from_min_max(pos2(r - EDGE, t), pos2(r, t + CORNER)),
            ResizeDirection::NorthEast,
            CursorIcon::ResizeNorthEast,
        ),
        (
            Rect::from_min_max(pos2(l, b - EDGE), pos2(l + CORNER, b)),
            ResizeDirection::SouthWest,
            CursorIcon::ResizeSouthWest,
        ),
        (
            Rect::from_min_max(pos2(l, b - CORNER), pos2(l + EDGE, b)),
            ResizeDirection::SouthWest,
            CursorIcon::ResizeSouthWest,
        ),
        (
            Rect::from_min_max(pos2(r - CORNER, b - EDGE), pos2(r, b)),
            ResizeDirection::SouthEast,
            CursorIcon::ResizeSouthEast,
        ),
        (
            Rect::from_min_max(pos2(r - EDGE, b - CORNER), pos2(r, b)),
            ResizeDirection::SouthEast,
            CursorIcon::ResizeSouthEast,
        ),
    ];
    egui::Area::new(Id::unique("resize-edges"))
        .order(egui::Order::Foreground)
        .sense(Sense::hover())
        .fixed_pos(s.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(s);
            for (i, (rect, dir, cursor)) in edges.into_iter().enumerate() {
                let resp = ui
                    .interact(
                        rect,
                        Id::unique(("resize-edge", i)),
                        Sense::CLICK | Sense::DRAG,
                    )
                    .on_hover_cursor(cursor);
                if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                    ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
                }
            }
        });
}

#[cfg_attr(not(windows), allow(unused_variables))]
pub fn set_hwnd(hwnd: *mut std::ffi::c_void, gl_vendor: Option<&str>) {
    #[cfg(windows)]
    if custom() {
        let var = |name| std::env::var(name).ok();
        frame::init(
            hwnd,
            strip(
                gl_vendor,
                var("SPITE_DROP_CAPTION").as_deref(),
                frame::windhawk(),
                var("SPITE_CAPTION_FIX").as_deref(),
            ),
        );
    } else {
        // Still route WM_TRAYICON, WM_HOTKEY, and WM_APPCOMMAND under the native titlebar.
        frame::init_messages_only(hwnd);
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strip {
    Nothing,
    Caption,
    SystemMenu,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn strip(
    gl_vendor: Option<&str>,
    forced: Option<&str>,
    windhawk: bool,
    fix: Option<&str>,
) -> Strip {
    match (fix, forced) {
        (Some("menu"), _) => Strip::SystemMenu,
        (_, Some("0")) => Strip::Nothing,
        (Some("caption"), _) | (_, Some("1")) => Strip::Caption,
        _ if windhawk && fix != Some("off") => Strip::Caption,
        _ if gl_vendor.is_some_and(|v| v.to_ascii_lowercase().contains("intel")) => Strip::Caption,
        _ => Strip::Nothing,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAction {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    NavBack,
    NavForward,
}

static MEDIA_QUEUE: parking_lot::Mutex<Vec<MediaAction>> = parking_lot::Mutex::new(Vec::new());

pub fn push_media_action(action: MediaAction) {
    MEDIA_QUEUE.lock().push(action);
    #[cfg(windows)]
    frame::request_repaint();
}

pub fn drain_media_actions() -> Vec<MediaAction> {
    let mut q = MEDIA_QUEUE.lock();
    std::mem::take(&mut *q)
}

#[cfg(windows)]
mod frame {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows::Win32::Graphics::Gdi::{
        BLACK_BRUSH, ClientToScreen, FillRect, GetMonitorInfoW, GetStockObject, GetWindowDC,
        HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
        ReleaseDC, ScreenToClient,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongW, GetWindowRect, HTMAXBUTTON, IsZoomed, MINMAXINFO,
        NCCALCSIZE_PARAMS, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowLongW, SetWindowPos, WINDOWPOS, WM_CANCELMODE, WM_CAPTURECHANGED,
        WM_DPICHANGED, WM_GETMINMAXINFO, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
        WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE,
        WM_NCMOUSEMOVE, WM_NCPAINT, WM_SIZE, WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_CAPTION,
        WS_SYSMENU,
    };
    use windows::core::w;

    use crate::win_backdrop::{self, WindowBackdrop};

    use super::Strip;

    static STRIPPED: AtomicU32 = AtomicU32::new(0);
    static SNAP_LAYOUTS: AtomicBool = AtomicBool::new(false);

    pub fn request_repaint() {
        if let Some(ctx) = &SNAP.lock().unwrap_or_else(|e| e.into_inner()).ctx {
            ctx.request_repaint();
        }
    }

    pub fn windhawk() -> bool {
        unsafe { GetModuleHandleW(w!("libc++.whl")).is_ok() }
    }

    struct SnapButton {
        rect: Option<RECT>,
        drawn: bool,
        hovered: bool,
        down: bool,
        clicked: bool,
        ctx: Option<egui::Context>,
    }

    static SNAP: Mutex<SnapButton> = Mutex::new(SnapButton {
        rect: None,
        drawn: false,
        hovered: false,
        down: false,
        clicked: false,
        ctx: None,
    });

    pub(super) fn init_messages_only(hwnd: *mut std::ffi::c_void) {
        let hwnd = HWND(hwnd);
        STRIPPED.store(0, Ordering::Relaxed);
        SNAP_LAYOUTS.store(false, Ordering::Relaxed);
        unsafe {
            if !SetWindowSubclass(hwnd, Some(proc), 1, 0).as_bool() {
                log::warn!("title bar: couldn't install message-routing subclass");
            }
        }
    }

    pub(super) fn init(hwnd: *mut std::ffi::c_void, strip: Strip) {
        let hwnd = HWND(hwnd);
        let style = match strip {
            Strip::Nothing => 0,
            Strip::Caption => WS_CAPTION.0,
            Strip::SystemMenu => WS_SYSMENU.0,
        };
        STRIPPED.store(style, Ordering::Relaxed);
        SNAP_LAYOUTS.store(
            win_backdrop::windows_build().is_some_and(|build| build >= 22000),
            Ordering::Relaxed,
        );
        unsafe {
            if !SetWindowSubclass(hwnd, Some(proc), 1, 0).as_bool() {
                log::warn!("title bar: couldn't subclass the window");
                return;
            }
            if !win_backdrop::shows() {
                let _ = DwmExtendFrameIntoClientArea(
                    hwnd,
                    &MARGINS {
                        cxLeftWidth: 0,
                        cxRightWidth: 0,
                        cyTopHeight: 0,
                        cyBottomHeight: 1,
                    },
                );
            }
            if style != 0 {
                SetWindowLongW(
                    hwnd,
                    GWL_STYLE,
                    GetWindowLongW(hwnd, GWL_STYLE) & !(style as i32),
                );
            }
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn snap_forget(ctx: &egui::Context) {
        let mut s = SNAP.lock().unwrap_or_else(|e| e.into_inner());
        s.ctx.get_or_insert_with(|| ctx.clone());
        s.rect = None;
        if !std::mem::take(&mut s.drawn) {
            (s.hovered, s.down, s.clicked) = (false, false, false);
        }
    }

    pub fn snap(ui: &egui::Ui, hit: egui::Rect) -> super::Snap {
        if !SNAP_LAYOUTS.load(Ordering::Relaxed) {
            return super::Snap::default();
        }
        let ctx = ui.ctx();
        let ppp = ctx.pixels_per_point();
        let px = |v: f32| (v * ppp).ceil() as i32;
        let mut s = SNAP.lock().unwrap_or_else(|e| e.into_inner());
        s.ctx.get_or_insert_with(|| ctx.clone());
        if !ctx.memory(|m| m.allows_interaction(ui.layer_id())) {
            s.clicked = false;
            return super::Snap::default();
        }
        s.rect = Some(RECT {
            left: px(hit.left()),
            top: px(hit.top()),
            right: px(hit.right()),
            bottom: px(hit.bottom()),
        });
        s.drawn = true;
        super::Snap {
            hovered: s.hovered,
            down: s.down,
            clicked: std::mem::take(&mut s.clicked),
        }
    }

    fn snap_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let on_button = wparam.0 == HTMAXBUTTON as usize;
        let mut s = SNAP.lock().unwrap_or_else(|e| e.into_inner());
        let before = (s.hovered, s.down);
        let result = match msg {
            WM_NCHITTEST => {
                let r = s.rect?;
                let mut p = POINT {
                    x: lparam.0 as i16 as i32,
                    y: (lparam.0 >> 16) as i16 as i32,
                };
                let inside = unsafe { ScreenToClient(hwnd, &mut p) }.as_bool()
                    && p.x >= r.left
                    && p.x < r.right
                    && p.y >= r.top
                    && p.y < r.bottom;
                return inside.then_some(LRESULT(HTMAXBUTTON as isize));
            }
            WM_NCMOUSEMOVE if on_button => {
                if !s.hovered {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                s.hovered = true;
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_button => {
                (s.hovered, s.down) = (true, true);
                Some(LRESULT(0))
            }
            WM_NCLBUTTONUP if on_button => {
                s.clicked |= std::mem::take(&mut s.down);
                Some(LRESULT(0))
            }
            WM_SIZE | WM_DPICHANGED => {
                s.rect = None;
                return None;
            }
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_MOUSEMOVE | WM_CANCELMODE | WM_CAPTURECHANGED => {
                (s.hovered, s.down) = (false, false);
                None
            }
            _ => return None,
        };
        if ((s.hovered, s.down) != before || s.clicked)
            && let Some(ctx) = &s.ctx
        {
            ctx.request_repaint();
        }
        result
    }

    fn clear_edge(hwnd: HWND) {
        if !win_backdrop::shows() {
            return;
        }
        unsafe {
            if !IsZoomed(hwnd).as_bool() {
                return;
            }
            let (mut outer, mut client, mut origin) =
                (RECT::default(), RECT::default(), POINT::default());
            if GetWindowRect(hwnd, &mut outer).is_err()
                || GetClientRect(hwnd, &mut client).is_err()
                || !ClientToScreen(hwnd, &mut origin).as_bool()
            {
                return;
            }
            let dc = GetWindowDC(Some(hwnd));
            if dc.is_invalid() {
                return;
            }
            let x = origin.x - outer.left;
            let y = origin.y - outer.top + client.bottom;
            let line = RECT {
                left: x,
                top: y,
                right: x + client.right,
                bottom: y + 1,
            };
            FillRect(dc, &line, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            ReleaseDC(Some(hwnd), dc);
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(proc), 1);
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
            if let Some(res) = crate::win_tray::handle_window_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            if let Some(res) = crate::win_hotkeys::handle_window_message(hwnd, msg, wparam, lparam)
            {
                return res;
            }
            const WM_APPCOMMAND: u32 = 0x0319;
            if msg == WM_APPCOMMAND {
                let cmd = ((lparam.0 as usize) >> 16) & 0x0FFF;
                let action = match cmd {
                    14 => Some(super::MediaAction::PlayPause),
                    46 => Some(super::MediaAction::Play),
                    47 => Some(super::MediaAction::Pause),
                    13 => Some(super::MediaAction::Stop),
                    11 => Some(super::MediaAction::Next),
                    12 => Some(super::MediaAction::Prev),
                    1 => Some(super::MediaAction::NavBack),
                    2 => Some(super::MediaAction::NavForward),
                    _ => None,
                };
                if let Some(action) = action {
                    super::MEDIA_QUEUE.lock().push(action);
                    if let Some(ctx) = &SNAP.lock().unwrap_or_else(|e| e.into_inner()).ctx {
                        ctx.request_repaint();
                    }
                    return LRESULT(1);
                }
            }
            if SNAP_LAYOUTS.load(Ordering::Relaxed)
                && let Some(result) = snap_message(hwnd, msg, wparam, lparam)
            {
                return result;
            }
            let stripped = STRIPPED.load(Ordering::Relaxed);
            if msg == WM_STYLECHANGING && wparam.0 as i32 == GWL_STYLE.0 {
                (*(lparam.0 as *mut STYLESTRUCT)).styleNew &= !stripped;
            }
            if stripped == WS_CAPTION.0 {
                if msg == WM_GETMINMAXINFO {
                    let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                    to_work_area(hwnd, &mut *(lparam.0 as *mut MINMAXINFO));
                    return result;
                }
                if msg == WM_WINDOWPOSCHANGING {
                    let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                    let pos = &mut *(lparam.0 as *mut WINDOWPOS);
                    if IsZoomed(hwnd).as_bool() && !pos.flags.contains(SWP_NOSIZE) {
                        keep_to_work_area(hwnd, pos);
                    }
                    return result;
                }
                if msg == WM_NCACTIVATE {
                    DefSubclassProc(hwnd, msg, wparam, LPARAM(-1));
                    return LRESULT(1);
                }
                if msg == WM_NCPAINT {
                    clear_edge(hwnd);
                    return LRESULT(1);
                }
            }
            if msg != WM_NCCALCSIZE || wparam.0 == 0 {
                let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                if msg == WM_NCPAINT {
                    clear_edge(hwnd);
                }
                return result;
            }
            let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
            let proposed = params.rgrc[0];
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            let r = params.rgrc[0];
            if (r.left, r.right, r.top, r.bottom)
                == (
                    proposed.left,
                    proposed.right,
                    proposed.top + 1,
                    proposed.bottom + 1,
                )
            {
                params.rgrc[0] = proposed;
            }
            if IsZoomed(hwnd).as_bool() {
                if win_backdrop::active() != WindowBackdrop::None {
                    params.rgrc[0].bottom -= 1;
                } else if fills_monitor(&params.rgrc[0]) {
                    params.rgrc[0].bottom += 1;
                }
            }
            result
        }
    }

    fn to_work_area(hwnd: HWND, mm: &mut MINMAXINFO) {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) }
            .as_bool()
        {
            return;
        }
        let (m, w) = (info.rcMonitor, info.rcWork);
        mm.ptMaxPosition = POINT {
            x: w.left - m.left,
            y: w.top - m.top,
        };
        mm.ptMaxSize = POINT {
            x: w.right - w.left,
            y: w.bottom - w.top,
        };
    }

    fn keep_to_work_area(hwnd: HWND, pos: &mut WINDOWPOS) {
        let r = RECT {
            left: pos.x,
            top: pos.y,
            right: pos.x + pos.cx,
            bottom: pos.y + pos.cy,
        };
        let monitor = unsafe {
            if pos.flags.contains(SWP_NOMOVE) {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)
            }
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            fit(pos, info.rcWork);
        }
    }

    fn fit(pos: &mut WINDOWPOS, w: RECT) {
        let (cx, cy) = (w.right - w.left, w.bottom - w.top);
        if pos.cx <= cx && pos.cy <= cy {
            return;
        }
        if pos.flags.contains(SWP_NOMOVE) {
            (pos.cx, pos.cy) = (pos.cx.min(cx), pos.cy.min(cy));
        } else {
            (pos.x, pos.y, pos.cx, pos.cy) = (w.left, w.top, cx, cy);
        }
    }

    fn fills_monitor(r: &RECT) -> bool {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut info) }
            .as_bool()
        {
            return false;
        }
        let m = info.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}
