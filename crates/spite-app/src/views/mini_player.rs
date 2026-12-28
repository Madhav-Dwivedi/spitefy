//! Compact floating Mini Player mode (Ctrl+M) with always-on-top pin and smooth expand back to full window.

use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Rect, Sense, Stroke, StrokeKind, Ui,
    ViewportCommand, WindowLevel, pos2, vec2,
};
use spite_core::PlaybackStatus;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, PageBg};
use crate::shader::Background;
use crate::state::UiState;
use crate::theme;
use crate::views::{now_playing, titlebar, widgets};

pub const MINI_SIZE: egui::Vec2 = vec2(388.0, 156.0);
pub const MINI_MIN_SIZE: egui::Vec2 = vec2(320.0, 56.0);
pub const MICRO_SIZE: egui::Vec2 = vec2(364.0, 66.0);
pub const LYRICS_STRIP_SIZE: egui::Vec2 = vec2(468.0, 82.0);

fn size_for_mode(mode: u8) -> egui::Vec2 {
    match mode {
        1 => MICRO_SIZE,
        2 => LYRICS_STRIP_SIZE,
        _ => MINI_SIZE,
    }
}

pub fn cycle_mode(ctx: &egui::Context, state: &mut UiState) {
    state.mini_player_mode = (state.mini_player_mode + 1) % 3;
    ctx.send_viewport_cmd(ViewportCommand::InnerSize(size_for_mode(
        state.mini_player_mode,
    )));
}

pub fn toggle(ctx: &egui::Context, state: &mut UiState) {
    if !state.mini_player {
        let (was_max, inner_sz) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.maximized.unwrap_or(false),
                vp.inner_rect.map(|r| r.size()),
            )
        });
        state.saved_window_maximized = was_max;
        if !was_max {
            state.saved_window_size = inner_sz;
        }
        state.now_playing_open = false;
        state.command_palette_open = false;
        state.settings_overlay_open = false;
        state.page_filter_open = false;
        state.context_menu = None;
        state.mini_player = true;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(MINI_MIN_SIZE));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size_for_mode(
            state.mini_player_mode,
        )));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if state.mini_always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }));
    } else {
        state.mini_player = false;
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(840.0, 560.0)));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(
            state.saved_window_size.unwrap_or(vec2(1240.0, 800.0)),
        ));
        if state.saved_window_maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }
}

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    bg: &Background,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = ui.available_rect_before_wrap();
    now_playing::paint_page_backdrop(ui, rect, state, covers, bg, accent);

    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, theme::glass(0.14)),
        StrokeKind::Inside,
    );

    // Drag anywhere on empty backdrop to reposition mini player (never maximize on double-click)
    titlebar::drag_area_no_maximize(ui, rect, "mini_player_drag");

    let inner = rect.shrink2(vec2(14.0, 12.0));
    let mut content = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    let (pos_ms, duration_ms, is_playing) = state.playback_progress();
    let active_p = preset::active();
    let animated_bg = bg.is_crossfading()
        || (active_p.app.page_bg == PageBg::Same
            && state.app.settings.bg_speed > 0.0
            && active_p.background.speed > 0.0);
    let minimized = ui.ctx().input(|i| i.viewport().minimized.unwrap_or(false));
    let hidden_in_tray = crate::win_tray::is_window_hidden();
    if !minimized && !hidden_in_tray {
        if animated_bg {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else if is_playing {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }

    if state.mini_player_mode == 1 {
        draw_micro_bar(&mut content, inner, state, covers, accent, is_playing, reqs);
        return;
    }
    if state.mini_player_mode == 2 {
        draw_lyrics_strip(&mut content, inner, state, accent, pos_ms, is_playing, reqs);
        return;
    }

    let scrubber_h = 22.0;
    let top_h = (inner.height() - scrubber_h - 6.0).max(76.0);

    content.allocate_ui_with_layout(
        vec2(inner.width(), top_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            // Left cover art (click to expand back to full window)
            let art_dim = top_h.clamp(72.0, 92.0);
            let (art_rect, art_resp) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::click());
            let cover_url = state
                .app
                .playback
                .current_track
                .as_ref()
                .map(|t| t.cover_url.as_str())
                .unwrap_or("");
            widgets::paint_cover(
                ui,
                covers,
                cover_url,
                art_rect,
                10.0,
                false,
                if art_resp.hovered() { 1.0 } else { 0.0 },
                0.04,
                0.20,
                Color32::WHITE,
            );
            if art_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if art_resp.clicked() {
                toggle(ui.ctx(), state);
            }

            ui.add_space(12.0);
            let right_w = (inner.width() - art_dim - 12.0).max(160.0);
            ui.allocate_ui_with_layout(
                vec2(right_w, top_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    // Title + compact window chrome controls
                    let title_row_w = right_w;
                    let btns_w = 106.0;
                    let text_w = (title_row_w - btns_w - 6.0).max(60.0);
                    let (row_rect, _) = ui.allocate_exact_size(vec2(title_row_w, 24.0), Sense::hover());
                    let title = state
                        .app
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| t.name.as_str())
                        .unwrap_or("Nothing playing");
                    let t_rect = Rect::from_min_size(row_rect.min, vec2(text_w, 24.0));
                    let mut t_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(t_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    t_ui.set_clip_rect(ui.clip_rect().intersect(t_rect));
                    let t_gal = widgets::truncate_to_width(
                        t_ui.painter(),
                        title,
                        fonts::bold(14.0),
                        theme::text(),
                        text_w,
                    );
                    let (gr, _) = t_ui.allocate_exact_size(
                        vec2(t_gal.size().x.min(text_w), t_gal.size().y),
                        Sense::hover(),
                    );
                    t_ui.painter().galley(gr.min, t_gal, theme::text());

                    let b_rect = Rect::from_min_max(
                        pos2((row_rect.right() - btns_w).max(t_rect.right() + 4.0), row_rect.top()),
                        row_rect.max,
                    );
                    let mut b_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(b_rect)
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    b_ui.spacing_mut().item_spacing.x = 2.0;
                    if widgets::ghost_icon_btn(&mut b_ui, icon::X, 13.5, 24.0, "Close").clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                    if widgets::ghost_icon_btn(
                        &mut b_ui,
                        icon::MAXIMIZE_2,
                        13.5,
                        24.0,
                        "Expand to full window (Ctrl+M)",
                    )
                    .clicked()
                    {
                        toggle(ui.ctx(), state);
                    }
                    if widgets::ghost_icon_btn(
                        &mut b_ui,
                        icon::MINIMIZE_2,
                        13.0,
                        24.0,
                        "Switch Mini Player layout (Card / Micro / Lyrics)",
                    )
                    .clicked()
                    {
                        cycle_mode(ui.ctx(), state);
                    }
                    let pin_glyph = if state.mini_always_on_top {
                        icon::PIN
                    } else {
                        icon::PIN_OFF
                    };
                    let accent_fg = theme::accent_fg(accent);
                    let pin_col = if state.mini_always_on_top {
                        accent_fg
                    } else {
                        theme::text_dim()
                    };
                    if widgets::ghost_icon_btn_colored(
                        &mut b_ui,
                        pin_glyph,
                        13.5,
                        24.0,
                        pin_col,
                        theme::text(),
                        if state.mini_always_on_top {
                            "Unpin from top"
                        } else {
                            "Pin always on top"
                        },
                    )
                    .clicked()
                    {
                        state.mini_always_on_top = !state.mini_always_on_top;
                        ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(
                            if state.mini_always_on_top {
                                WindowLevel::AlwaysOnTop
                            } else {
                                WindowLevel::Normal
                            },
                        ));
                    }

                    // Artist subtitle
                    let artist = state
                        .app
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| t.artist_line())
                        .unwrap_or_else(|| "Spotify".to_owned());
                    let a_gal = widgets::truncate_to_width(
                        ui.painter(),
                        &artist,
                        fonts::regular(12.5),
                        theme::text_dim(),
                        right_w,
                    );
                    let (a_rect, _) = ui.allocate_exact_size(
                        vec2(a_gal.size().x.min(right_w), a_gal.size().y),
                        Sense::hover(),
                    );
                    if ui.is_rect_visible(a_rect) {
                        ui.painter().galley(a_rect.min, a_gal, theme::text_dim());
                    }

                    ui.add_space(6.0);

                    // Transport buttons + Like
                    widgets::row_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if widgets::ghost_icon_btn(ui, icon::SKIP_BACK, 16.5, 28.0, "Previous")
                            .clicked()
                        {
                            reqs.push(UiRequest::Prev);
                        }

                        let (play_r, play_resp) =
                            ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                        let ph = theme::anim_bool(
                            ui.ctx(),
                            play_resp.id.with("h"),
                            play_resp.hovered(),
                            0.1,
                        );
                        if ui.is_rect_visible(play_r) {
                            let draw_r = Rect::from_center_size(
                                play_r.center(),
                                vec2(34.0, 34.0) * (1.0 + 0.06 * ph),
                            );
                            ui.painter()
                                .circle_filled(draw_r.center(), draw_r.width() * 0.5, accent);
                            let glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
                            ui.painter().text(
                                draw_r.center() + vec2(if is_playing { 0.0 } else { 1.0 }, 0.0),
                                egui::Align2::CENTER_CENTER,
                                glyph.to_string(),
                                fonts::icon_font(16.0),
                                theme::on_fill(accent),
                            );
                        }
                        if play_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if play_resp.clicked() {
                            if state.app.playback.status == PlaybackStatus::Playing {
                                reqs.push(UiRequest::Pause);
                            } else {
                                reqs.push(UiRequest::Play);
                            }
                        }

                        if widgets::ghost_icon_btn(ui, icon::SKIP_FORWARD, 16.5, 28.0, "Next")
                            .clicked()
                        {
                            reqs.push(UiRequest::Next);
                        }

                        if let Some(ref tr) = state.app.playback.current_track
                            && !tr.id.is_empty()
                        {
                            let saved = state.saved_track_ids.contains(&tr.id);
                            if widgets::ghost_icon_btn_colored(
                                ui,
                                icon::HEART,
                                15.5,
                                28.0,
                                if saved { accent_fg } else { theme::text_dim() },
                                accent_fg,
                                if saved {
                                    "Remove from Liked Songs"
                                } else {
                                    "Save to Liked Songs"
                                },
                            )
                            .clicked()
                            {
                                reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
                            }
                        }
                    });
                },
            );
        },
    );

    content.add_space(6.0);
    // Compact scrubber row
    widgets::row_centered(&mut content, 18.0, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let pos_str = theme::format_ms(pos_ms);
        let dur_str = theme::format_ms(duration_ms);
        let pos_w = ui
            .painter()
            .layout_no_wrap(pos_str.clone(), fonts::mono(10.5), theme::text_faint())
            .size()
            .x;
        let dur_w = ui
            .painter()
            .layout_no_wrap(dur_str.clone(), fonts::mono(10.5), theme::text_faint())
            .size()
            .x;
        ui.label(fonts::rich_mono(pos_str, 10.5, theme::text_faint()));
        let scrub_w = (inner.width() - pos_w - dur_w - 14.0).max(60.0);
        let scrub = widgets::scrubber(
            ui,
            "mini_scrub",
            pos_ms,
            duration_ms.max(1),
            scrub_w,
            3.5,
            theme::glass(0.18),
            accent,
            accent,
            8.0,
            state.app.playback.current_track.is_some() && duration_ms > 0,
        );
        if let Some(seek_to) = scrub.committed {
            reqs.push(UiRequest::Seek(seek_to));
        }
        ui.label(fonts::rich_mono(dur_str, 10.5, theme::text_faint()));
    });

    let _ = pos2(0.0, 0.0);
}

fn draw_micro_bar(
    ui: &mut Ui,
    inner: Rect,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    is_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let art_dim = inner.height().clamp(34.0, 44.0);
        let (art_rect, art_resp) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::click());
        let cover_url = state
            .app
            .playback
            .current_track
            .as_ref()
            .map(|t| t.cover_url.as_str())
            .unwrap_or("");
        widgets::paint_cover(
            ui,
            covers,
            cover_url,
            art_rect,
            6.0,
            false,
            if art_resp.hovered() { 1.0 } else { 0.0 },
            0.04,
            0.20,
            Color32::WHITE,
        );
        if art_resp.clicked() {
            toggle(ui.ctx(), state);
        }

        let title = state
            .app
            .playback
            .current_track
            .as_ref()
            .map(|t| t.name.as_str())
            .unwrap_or("Nothing playing");
        let text_w = (inner.width() - art_dim - 168.0).max(70.0);
        let gal = widgets::truncate_to_width(
            ui.painter(),
            title,
            fonts::semibold(13.0),
            theme::text(),
            text_w,
        );
        let (gr, _) = ui.allocate_exact_size(vec2(text_w, gal.size().y), Sense::hover());
        ui.painter().galley(gr.min, gal, theme::text());

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets::ghost_icon_btn(ui, icon::MAXIMIZE_2, 13.0, 24.0, "Expand").clicked() {
                toggle(ui.ctx(), state);
            }
            if widgets::ghost_icon_btn(ui, icon::MINIMIZE_2, 13.0, 24.0, "Switch layout").clicked()
            {
                cycle_mode(ui.ctx(), state);
            }
            if widgets::ghost_icon_btn(ui, icon::SKIP_FORWARD, 13.5, 24.0, "Next").clicked() {
                reqs.push(UiRequest::Next);
            }
            let pp_glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
            if widgets::ghost_icon_btn_colored(
                ui,
                pp_glyph,
                14.5,
                26.0,
                theme::accent_fg(accent),
                theme::text(),
                if is_playing { "Pause" } else { "Play" },
            )
            .clicked()
            {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            }
            if widgets::ghost_icon_btn(ui, icon::SKIP_BACK, 13.5, 24.0, "Previous").clicked() {
                reqs.push(UiRequest::Prev);
            }
        });
    });
}

fn draw_lyrics_strip(
    ui: &mut Ui,
    inner: Rect,
    state: &mut UiState,
    accent: Color32,
    pos_ms: u32,
    is_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let active_line = state
        .app
        .playback
        .current_track
        .as_ref()
        .and_then(|t| state.lyrics_cache.get(&t.uri))
        .and_then(|res| res.as_ref().ok())
        .and_then(|opt| opt.as_ref())
        .and_then(|lyr| {
            lyr.active_line_at(pos_ms)
                .and_then(|idx| lyr.lines.get(idx))
                .map(|l| (l.text.clone(), l.romanized.clone()))
        });

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let text_w = (inner.width() - 126.0).max(120.0);
        ui.allocate_ui_with_layout(
            vec2(text_w, inner.height()),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.add_space(4.0);
                if let Some((line, rom)) = active_line {
                    let gal = widgets::truncate_to_width(
                        ui.painter(),
                        &line,
                        fonts::semibold(14.5),
                        theme::text(),
                        text_w,
                    );
                    let (gr, _) = ui.allocate_exact_size(vec2(text_w, gal.size().y), Sense::hover());
                    ui.painter().galley(gr.min, gal, theme::text());
                    if let Some(r) = rom {
                        let rgal = widgets::truncate_to_width(
                            ui.painter(),
                            &r,
                            fonts::regular(11.5),
                            theme::text_dim(),
                            text_w,
                        );
                        let (rr, _) =
                            ui.allocate_exact_size(vec2(text_w, rgal.size().y), Sense::hover());
                        ui.painter().galley(rr.min, rgal, theme::text_dim());
                    }
                } else {
                    let fallback = state
                        .app
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| format!("{} — {}", t.name, t.artist_line()))
                        .unwrap_or_else(|| "No synced lyrics".to_owned());
                    let gal = widgets::truncate_to_width(
                        ui.painter(),
                        &fallback,
                        fonts::regular(13.0),
                        theme::text_dim(),
                        text_w,
                    );
                    let (gr, _) = ui.allocate_exact_size(vec2(text_w, gal.size().y), Sense::hover());
                    ui.painter().galley(gr.min, gal, theme::text_dim());
                }
            },
        );

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets::ghost_icon_btn(ui, icon::MAXIMIZE_2, 13.0, 24.0, "Expand").clicked() {
                toggle(ui.ctx(), state);
            }
            if widgets::ghost_icon_btn(ui, icon::MINIMIZE_2, 13.0, 24.0, "Switch layout").clicked()
            {
                cycle_mode(ui.ctx(), state);
            }
            if widgets::ghost_icon_btn(ui, icon::SKIP_FORWARD, 13.5, 24.0, "Next").clicked() {
                reqs.push(UiRequest::Next);
            }
            let pp_glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
            if widgets::ghost_icon_btn_colored(
                ui,
                pp_glyph,
                14.5,
                26.0,
                theme::accent_fg(accent),
                theme::text(),
                if is_playing { "Pause" } else { "Play" },
            )
            .clicked()
            {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            }
        });
    });
}
