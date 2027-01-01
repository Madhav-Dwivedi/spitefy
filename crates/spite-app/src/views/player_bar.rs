//! Theme-driven Docked & Floating player bar matching `ytm-rs`,
//! with frosted glass, song-left/song-middle layouts, scrubber tooltip, Heart, Connect Devices & Expand.

use std::f32::consts::TAU;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use spite_core::{JamRole, PlaybackTarget};
use spite_soloist::RepeatMode;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, BarLayout, PlayButton, PlayerBar, ProgressAt, TimeAt};
use crate::shader;
use crate::state::{DrawerTab, NowPlayingTab, Route, UiState};
use crate::theme;

use super::widgets;

pub fn bar_height(floating: bool) -> f32 {
    let ch = &preset::active().chrome;
    if floating {
        ch.bar_height.max(68.0) + ch.bar_margin[1] + 4.0
    } else {
        ch.bar_height.max(70.0)
    }
}

pub fn effective_floating(state: &UiState) -> bool {
    match state
        .app
        .settings
        .player_bar_mode
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "floating" => true,
        "docked" => false,
        "theme" => preset::active().chrome.player_bar == PlayerBar::Floating,
        _ => {
            preset::active().chrome.player_bar == PlayerBar::Floating
                || state.app.settings.floating_player_bar
        }
    }
}

pub fn floating_capsule_rect(screen: Rect) -> Rect {
    let ch = &preset::active().chrome;
    let max_w = ch.bar_max_px.unwrap_or(960.0);
    let target_w = (screen.width() * 0.76).clamp(620.0, max_w);
    let pad_x = ch.bar_margin[0].max(12.0);
    let w = (screen.width() - pad_x * 2.0).min(target_w).max(380.0);
    let h = ch.bar_height.max(66.0);
    Rect::from_center_size(
        pos2(
            screen.center().x,
            screen.bottom() - ch.bar_margin[1].max(10.0) - h * 0.5,
        ),
        vec2(w, h),
    )
}

struct BarColors {
    prog_track: Color32,
    prog_fill: Color32,
    thumb_px: f32,
}

struct BarMetrics {
    content_rect: Rect,
    total_w: f32,
    mid_w: f32,
    side_max: f32,
    actions: ActionSizes,
    time_w: f32,
    pos_ms: u32,
    duration_ms: u32,
    is_playing: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    on_now_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let p_preset = preset::active();
    let ch = &p_preset.chrome;
    let app = &p_preset.app;
    let floating = effective_floating(state) || on_now_playing;

    let outer = ui.available_rect_before_wrap();
    let cap_h = ch.bar_height.max(66.0);
    let bar_rect = if floating {
        if (outer.height() - cap_h).abs() <= 1.5 {
            outer
        } else {
            floating_capsule_rect(outer)
        }
    } else {
        outer
    };

    paint_bar_surface(
        ui.painter(),
        bar_rect,
        floating,
        on_now_playing,
        app,
        ch,
        accent,
    );

    let (pos_ms, duration_ms, is_playing) = state.playback_progress();
    let has_track = state.app.playback.current_track.is_some();
    let is_jam_participant = state.app.jam.role == JamRole::Participant;
    let seek_locked = is_jam_participant && state.app.jam.disallows.seeking;
    let colors = BarColors {
        prog_track: theme::glass(ch.progress_track.max(0.14)),
        prog_fill: if !ch.progress_color.is_empty() {
            if theme::light() && ch.progress_color.eq_ignore_ascii_case("white") {
                Color32::from_gray(24)
            } else {
                preset::paint(&ch.progress_color, accent)
            }
        } else {
            accent
        },
        thumb_px: if ch.progress_thumb {
            ch.progress_thumb_px.max(6.0)
        } else {
            0.0
        },
    };

    let content_rect = draw_edge_scrubber(
        ui,
        bar_rect,
        floating,
        pos_ms,
        duration_ms,
        has_track && duration_ms > 0 && !seek_locked,
        ch,
        &colors,
        reqs,
    );

    let total_w = content_rect.width().max(320.0);
    let mid_w = if ch.progress_at == ProgressAt::AboveTransport {
        (total_w * 0.34).clamp(240.0, 460.0)
    } else {
        210.0
    };
    let side_max = ((total_w - mid_w) * 0.5 - 10.0).max(0.0);
    let actions = ActionSizes::new(side_max, !ch.hide_volume && total_w >= 760.0);
    // Budget both timestamps at full length so the transport never shifts
    // when another digit appears in the elapsed time.
    let time_w = if duration_ms > 0 && total_w >= 880.0 {
        ui.painter()
            .layout_no_wrap(
                format!(
                    "{} / {}",
                    theme::format_ms(duration_ms),
                    theme::format_ms(duration_ms)
                ),
                fonts::mono(11.0),
                theme::text_faint(),
            )
            .size()
            .x
            + 10.0
    } else {
        0.0
    };

    let metrics = BarMetrics {
        content_rect,
        total_w,
        mid_w,
        side_max,
        actions,
        time_w,
        pos_ms,
        duration_ms,
        is_playing,
    };

    match ch.bar_layout {
        BarLayout::SongLeft => {
            layout_song_left(ui, state, covers, accent, ch, &colors, metrics, reqs)
        }
        BarLayout::SongMiddle => layout_song_middle(ui, state, covers, accent, ch, metrics, reqs),
    }
}

fn paint_bar_surface(
    painter: &egui::Painter,
    bar_rect: Rect,
    floating: bool,
    on_now_playing: bool,
    app: &preset::AppStyle,
    ch: &preset::Chrome,
    accent: Color32,
) {
    let bar_r = if floating {
        CornerRadius::same(ch.bar_radius.clamp(6.0, 36.0) as u8)
    } else {
        CornerRadius::ZERO
    };

    if floating && let Some([y_off, blur, a]) = ch.bar_shadow {
        painter.rect_filled(
            bar_rect
                .translate(vec2(0.0, y_off * 0.4))
                .expand(blur * 0.05),
            bar_r,
            theme::shade(a * 0.4),
        );
    }

    if let Some(glass) = app.glass.bar
        && shader::glass_ready()
    {
        shader::frost(
            painter,
            bar_rect,
            shader::Frost {
                look: glass,
                radius: if floating { ch.bar_radius } else { 0.0 },
                opacity: if on_now_playing {
                    ch.bar_np_alpha.unwrap_or(0.92)
                } else {
                    1.0
                },
                fade: 0.0,
            },
        );
    }

    let no_glass_fallback = app.glass.bar.is_some() && !shader::glass_ready();
    let bg_col = if !ch.bar_color.is_empty() && !theme::light() {
        let base = preset::paint(&ch.bar_color, accent);
        let raw_alpha = if on_now_playing {
            ch.bar_np_alpha.unwrap_or(app.bar_alpha)
        } else {
            app.bar_alpha
        };
        let alpha = if floating && !on_now_playing {
            raw_alpha.max(0.96)
        } else if no_glass_fallback {
            raw_alpha.max(0.88)
        } else {
            raw_alpha
        };
        theme::with_alpha(base, alpha)
    } else if floating {
        theme::panel(if !on_now_playing {
            if theme::light() { 0.97 } else { 0.96 }
        } else if theme::light() {
            0.92
        } else if no_glass_fallback {
            0.90
        } else {
            0.80
        })
    } else {
        theme::panel(if theme::light() {
            0.94
        } else if no_glass_fallback {
            0.88
        } else {
            0.82
        })
    };
    painter.rect_filled(bar_rect, bar_r, bg_col);

    if floating && (ch.bar_np_border || !on_now_playing) {
        let default_ba = if theme::light() { 0.14 } else { 0.12 };
        let ba = ch.bar_border_alpha.unwrap_or(default_ba);
        painter.rect_stroke(
            bar_rect,
            bar_r,
            Stroke::new(1.0, theme::glass(ba)),
            StrokeKind::Inside,
        );
    } else if !floating && (app.bar_border || ch.bar_edge_top) {
        painter.hline(
            bar_rect.left()..=bar_rect.right(),
            bar_rect.top(),
            Stroke::new(1.0, theme::glass(ch.bar_border_alpha.unwrap_or(0.09))),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_edge_scrubber(
    ui: &mut Ui,
    bar_rect: Rect,
    floating: bool,
    pos_ms: u32,
    duration_ms: u32,
    enabled: bool,
    ch: &preset::Chrome,
    colors: &BarColors,
    reqs: &mut Vec<UiRequest>,
) -> Rect {
    let content_rect = bar_rect.shrink2(vec2(16.0, 6.0));
    match ch.progress_at {
        ProgressAt::Top => {
            let inset = if floating {
                ch.progress_inset.max(12.0)
            } else {
                0.0
            };
            let scrub_y = if floating {
                bar_rect.top() - 4.0
            } else {
                bar_rect.top()
            };
            let scrub_rect = Rect::from_min_size(
                pos2(bar_rect.left() + inset, scrub_y),
                vec2((bar_rect.width() - inset * 2.0).max(40.0), 10.0),
            );
            let mut s_ui = ui.new_child(egui::UiBuilder::new().max_rect(scrub_rect));
            let scrub = widgets::scrubber(
                &mut s_ui,
                "bar_scrub_top",
                pos_ms,
                duration_ms.max(1),
                scrub_rect.width(),
                ch.progress_px.max(2.5),
                colors.prog_track,
                colors.prog_fill,
                colors.prog_fill,
                colors.thumb_px,
                enabled,
            );
            paint_hover_time_tip(ui, &scrub);
            if let Some(seek_to) = scrub.committed {
                reqs.push(UiRequest::Seek(seek_to));
            }
            content_rect.with_min_y(bar_rect.top() + if floating { 8.0 } else { 10.0 })
        }
        ProgressAt::Bottom => {
            let inset = if floating {
                ch.progress_inset.max(14.0)
            } else {
                12.0
            };
            let scrub_rect = Rect::from_min_size(
                pos2(bar_rect.left() + inset, bar_rect.bottom() - 11.0),
                vec2((bar_rect.width() - inset * 2.0).max(40.0), 10.0),
            );
            let mut s_ui = ui.new_child(egui::UiBuilder::new().max_rect(scrub_rect));
            let scrub = widgets::scrubber(
                &mut s_ui,
                "bar_scrub_bottom",
                pos_ms,
                duration_ms.max(1),
                scrub_rect.width(),
                ch.progress_px.max(2.5),
                colors.prog_track,
                colors.prog_fill,
                colors.prog_fill,
                colors.thumb_px,
                enabled,
            );
            paint_hover_time_tip(ui, &scrub);
            if let Some(seek_to) = scrub.committed {
                reqs.push(UiRequest::Seek(seek_to));
            }
            content_rect.with_max_y(bar_rect.bottom() - 12.0)
        }
        _ => content_rect,
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_song_left(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    ch: &preset::Chrome,
    colors: &BarColors,
    m: BarMetrics,
    reqs: &mut Vec<UiRequest>,
) {
    let show_time = m.time_w > 0.0
        && ch.time_at == TimeAt::Right
        && ch.progress_at != ProgressAt::AboveTransport
        && m.actions.width() + m.time_w <= m.side_max;
    let right_w = m.actions.width() + if show_time { m.time_w } else { 0.0 };

    let (left_rect, mid_rect, right_rect) = if right_w <= m.side_max {
        let mid_x0 = m.content_rect.center().x - m.mid_w * 0.5;
        (
            Rect::from_min_max(
                m.content_rect.min,
                pos2(mid_x0 - 10.0, m.content_rect.bottom()),
            ),
            Rect::from_min_max(
                pos2(mid_x0, m.content_rect.top()),
                pos2(mid_x0 + m.mid_w, m.content_rect.bottom()),
            ),
            Rect::from_min_max(
                pos2(mid_x0 + m.mid_w + 10.0, m.content_rect.top()),
                m.content_rect.max,
            ),
        )
    } else {
        let r_x0 = m.content_rect.right() - right_w;
        let m_x0 = (r_x0 - 8.0 - m.mid_w).max(m.content_rect.left() + 120.0);
        (
            Rect::from_min_max(
                m.content_rect.min,
                pos2(
                    (m_x0 - 8.0).max(m.content_rect.left() + 80.0),
                    m.content_rect.bottom(),
                ),
            ),
            Rect::from_min_max(
                pos2(m_x0, m.content_rect.top()),
                pos2(r_x0 - 8.0, m.content_rect.bottom()),
            ),
            Rect::from_min_max(pos2(r_x0, m.content_rect.top()), m.content_rect.max),
        )
    };

    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.set_clip_rect(ui.clip_rect().intersect(left_rect));
    draw_track_block(&mut left_ui, state, covers, accent, left_rect.width(), reqs);

    let mut mid_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(mid_rect)
            .layout(Layout::top_down(Align::Center)),
    );
    mid_ui.set_clip_rect(ui.clip_rect().intersect(mid_rect));
    draw_transport_center(
        &mut mid_ui,
        state,
        accent,
        m.is_playing,
        m.pos_ms,
        m.duration_ms,
        mid_rect.width(),
        mid_rect.height(),
        ch,
        colors.prog_track,
        colors.prog_fill,
        colors.thumb_px,
        reqs,
    );

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.set_clip_rect(ui.clip_rect().intersect(right_rect));
    draw_right_actions(
        &mut right_ui,
        state,
        accent,
        m.pos_ms,
        m.duration_ms,
        show_time,
        m.actions,
        reqs,
    );
}

#[allow(clippy::too_many_arguments)]
fn layout_song_middle(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    ch: &preset::Chrome,
    m: BarMetrics,
    reqs: &mut Vec<UiRequest>,
) {
    let left_w = 218.0_f32.min(m.total_w * 0.30);
    let show_time = m.time_w > 0.0 && m.total_w >= 980.0;
    let right_w = m.actions.width() + if show_time { m.time_w } else { 0.0 };
    let left_rect = Rect::from_min_max(
        m.content_rect.min,
        pos2(m.content_rect.left() + left_w, m.content_rect.bottom()),
    );
    let right_rect = Rect::from_min_max(
        pos2(m.content_rect.right() - right_w, m.content_rect.top()),
        m.content_rect.max,
    );
    let min_mid_x0 = left_rect.right() + 12.0;
    let max_mid_x1 = (right_rect.left() - 12.0).max(min_mid_x0 + 120.0);
    let avail_mid_w = (max_mid_x1 - min_mid_x0).max(120.0);
    let pill_w = avail_mid_w.min(360.0);
    let ideal_x0 = m.content_rect.center().x - pill_w * 0.5;
    let mid_x0 = ideal_x0.clamp(min_mid_x0, (max_mid_x1 - pill_w).max(min_mid_x0));
    let mid_rect = Rect::from_min_max(
        pos2(mid_x0, m.content_rect.top()),
        pos2(mid_x0 + pill_w, m.content_rect.bottom()),
    );

    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.set_clip_rect(ui.clip_rect().intersect(left_rect));
    let play_sz = (38.0 * ch.play_scale).clamp(34.0, 48.0);
    draw_transport_buttons(&mut left_ui, state, accent, m.is_playing, play_sz, ch, reqs);

    ui.painter().rect_filled(
        mid_rect.shrink2(vec2(0.0, 4.0)),
        CornerRadius::same(10),
        theme::glass(0.06),
    );
    let track_inner = mid_rect.shrink2(vec2(10.0, 0.0));
    let mut mid_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(track_inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    mid_ui.set_clip_rect(ui.clip_rect().intersect(track_inner));
    draw_track_block(
        &mut mid_ui,
        state,
        covers,
        accent,
        track_inner.width(),
        reqs,
    );

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.set_clip_rect(ui.clip_rect().intersect(right_rect));
    draw_right_actions(
        &mut right_ui,
        state,
        accent,
        m.pos_ms,
        m.duration_ms,
        show_time,
        m.actions,
        reqs,
    );
}

fn draw_track_block(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    max_w: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let ch = &preset::active().chrome;
    let Some(track) = state.app.playback.current_track.clone() else {
        ui.label(fonts::rich_regular(
            "Select a track to play",
            13.0,
            theme::text_faint(),
        ));
        return;
    };

    let thumb_sz = ch.thumb_px.unwrap_or(46.0).clamp(38.0, 56.0);
    let is_disc = ch.thumb_disc_secs.is_some();
    let tr = if is_disc {
        thumb_sz * 0.5
    } else {
        ch.thumb_radius.unwrap_or(theme::thumb_radius())
    };
    let (thumb_rect, thumb_resp) = ui.allocate_exact_size(vec2(thumb_sz, thumb_sz), Sense::click());
    if ui.is_rect_visible(thumb_rect) {
        if is_disc && let Some(tex) = covers.get(ui.ctx(), &track.cover_url) {
            let (pos_ms, _, is_playing) = state.playback_progress();
            let secs = ch.thumb_disc_secs.unwrap_or(20.0).max(4.0);
            let angle = if is_playing {
                (pos_ms as f32 / 1000.0) * TAU / secs
            } else {
                0.0
            };
            paint_rotated_disc(ui, thumb_rect, tex.id(), angle);
        } else {
            widgets::paint_cover(
                ui,
                covers,
                &track.cover_url,
                thumb_rect,
                tr,
                is_disc,
                if thumb_resp.hovered() { 1.0 } else { 0.0 },
                0.04,
                0.25,
                Color32::WHITE,
            );
        }
    }
    if thumb_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if thumb_resp.clicked() {
        state.now_playing_open = !state.now_playing_open;
        if state.now_playing_open {
            state.np_opened_at = ui.input(|i| i.time);
        }
    }

    ui.spacing_mut().item_spacing.x = 6.0;
    let heart_w = if track.id.is_empty() { 0.0 } else { 36.0 };
    let info_w = (ui.available_width().min(max_w) - heart_w).max(1.0);
    let (info_rect, _) = ui.allocate_exact_size(vec2(info_w, thumb_sz), Sense::hover());
    let mut info_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(info_rect)
            .layout(Layout::top_down(Align::LEFT)),
    );
    info_ui.set_clip_rect(ui.clip_rect().intersect(info_rect));
    info_ui.spacing_mut().item_spacing.y = 2.0;

    let title_font = fonts::weighted(ch.bar_title_weight, ch.bar_title_px);
    let title_galley = widgets::truncate_to_width(
        info_ui.painter(),
        &track.name,
        title_font,
        theme::text(),
        info_w,
    );
    let title_h = title_galley.size().y;
    let artist_text = track.artist_line();
    let artist_col = theme::with_alpha(theme::text_dim(), ch.bar_byline_alpha);
    let artist_galley = widgets::truncate_to_width(
        info_ui.painter(),
        &artist_text,
        fonts::regular(ch.bar_byline_px),
        artist_col,
        info_w,
    );
    let artist_id = track.artist_ids.first().filter(|s| !s.is_empty());
    let artist_h = if artist_text.is_empty() {
        0.0
    } else {
        artist_galley.size().y
            + if artist_id.is_some() { 2.0 } else { 0.0 }
            + info_ui.spacing().item_spacing.y
    };
    let pad_y = ((info_rect.height() - title_h - artist_h) * 0.5).max(0.0);
    if pad_y > 0.5 {
        info_ui.add_space(pad_y);
    }
    let (t_rect, title_resp) = info_ui.allocate_exact_size(
        vec2(title_galley.size().x.min(info_w), title_h),
        Sense::click(),
    );
    if info_ui.is_rect_visible(t_rect) {
        info_ui
            .painter()
            .galley(t_rect.min, title_galley, theme::text());
    }
    if title_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if title_resp.clicked() {
        state.now_playing_open = !state.now_playing_open;
        if state.now_playing_open {
            state.np_opened_at = ui.input(|i| i.time);
        }
    }

    if let Some(aid) = artist_id {
        if widgets::link_label(&mut info_ui, &artist_text, artist_col, ch.bar_byline_px).clicked() {
            state.now_playing_open = false;
            state.loading_detail = true;
            state.navigate(Route::Artist(aid.clone()));
            reqs.push(UiRequest::LoadArtist(aid.clone()));
        }
    } else {
        let art_galley = artist_galley;
        let (a_rect, _) = info_ui.allocate_exact_size(
            vec2(art_galley.size().x.min(info_w), art_galley.size().y),
            Sense::hover(),
        );
        if info_ui.is_rect_visible(a_rect) {
            info_ui.painter().galley(a_rect.min, art_galley, artist_col);
        }
    }

    if !track.id.is_empty() {
        let saved = state.saved_track_ids.contains(&track.id);
        let heart_col = if saved {
            if theme::light() {
                theme::deepen(accent, theme::bg(), 3.0)
            } else {
                accent
            }
        } else {
            theme::text_dim()
        };
        if widgets::ghost_icon_btn_colored(
            ui,
            icon::HEART,
            16.5,
            30.0,
            heart_col,
            accent,
            if saved {
                "Remove from Liked Songs"
            } else {
                "Save to Liked Songs"
            },
        )
        .clicked()
        {
            reqs.push(UiRequest::ToggleSaveTrack(track.id));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_transport_center(
    ui: &mut Ui,
    state: &UiState,
    accent: Color32,
    is_playing: bool,
    pos_ms: u32,
    duration_ms: u32,
    mid_w: f32,
    mid_h: f32,
    ch: &preset::Chrome,
    prog_track: Color32,
    prog_fill: Color32,
    thumb_px: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let play_sz = if ch.progress_at == ProgressAt::AboveTransport {
        (38.0 * ch.play_scale).clamp(30.0, (mid_h - 20.0).clamp(30.0, 48.0))
    } else {
        (38.0 * ch.play_scale).clamp(34.0, 48.0)
    };
    let total_content_h = if ch.progress_at == ProgressAt::AboveTransport {
        18.0 + 2.0 + play_sz
    } else {
        play_sz
    };
    let top_pad = ((mid_h - total_content_h) * 0.5).max(0.0);
    if top_pad > 0.5 {
        ui.add_space(top_pad);
    }

    if ch.progress_at == ProgressAt::AboveTransport {
        let scrub_w = (mid_w * ch.progress_width_frac.unwrap_or(0.88)).clamp(160.0, 560.0);
        let pos_text = theme::format_ms(pos_ms);
        let dur_text = theme::format_ms(duration_ms);
        let pos_w = ui
            .painter()
            .layout_no_wrap(pos_text.clone(), fonts::mono(11.0), theme::text_faint())
            .size()
            .x;
        let dur_w = ui
            .painter()
            .layout_no_wrap(dur_text.clone(), fonts::mono(11.0), theme::text_faint())
            .size()
            .x;
        let time_width = pos_w.max(dur_w);
        let bar_w = (scrub_w.min(mid_w) - 2.0 * time_width - 16.0).max(40.0);
        let row_w = time_width * 2.0 + bar_w + 16.0;
        let side_pad = ((mid_w - row_w) * 0.5).max(0.0);
        let seek_locked =
            state.app.jam.role == JamRole::Participant && state.app.jam.disallows.seeking;
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::row_centered(ui, 18.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(side_pad);
            let time_label = |ui: &mut Ui, text: String| {
                let (slot, _) = ui.allocate_exact_size(vec2(time_width, 18.0), Sense::hover());
                let g = ui
                    .painter()
                    .layout_no_wrap(text, fonts::mono(11.0), theme::text_faint());
                fonts::paint_centered(ui.painter(), slot.center(), g, theme::text_faint());
            };
            time_label(ui, pos_text);
            let scrub = widgets::scrubber(
                ui,
                "bar_scrub_mid",
                pos_ms,
                duration_ms.max(1),
                bar_w,
                ch.progress_px.max(3.0),
                prog_track,
                prog_fill,
                prog_fill,
                thumb_px,
                state.app.playback.current_track.is_some() && duration_ms > 0 && !seek_locked,
            );
            paint_hover_time_tip(ui, &scrub);
            if let Some(seek_to) = scrub.committed {
                reqs.push(UiRequest::Seek(seek_to));
            }
            time_label(ui, dur_text);
        });
    }

    draw_transport_buttons(ui, state, accent, is_playing, play_sz, ch, reqs);
}

fn draw_transport_buttons(
    ui: &mut Ui,
    state: &UiState,
    accent: Color32,
    is_playing: bool,
    play_sz: f32,
    ch: &preset::Chrome,
    reqs: &mut Vec<UiRequest>,
) {
    let gap = 6.0 * ch.transport_gap.clamp(0.7, 1.5);
    let cluster_w = 2.0 * (30.0 + 32.0) + play_sz + gap * 4.0;
    let scale = (ui.available_width() / cluster_w).min(1.0);
    let row_height = play_sz;
    let play_sz = play_sz * scale;
    let center_pad = ((ui.available_width() - cluster_w * scale) * 0.5).max(0.0);
    let accent_fg = theme::accent_fg(accent);
    let jam_participant = state.app.jam.role == JamRole::Participant;
    let dis = &state.app.jam.disallows;
    let shuf_locked = jam_participant && dis.toggling_shuffle;
    let prev_locked = jam_participant && dis.skipping_prev;
    let play_locked = is_play_pause_locked(state.app.jam.role, dis, is_playing);
    let next_locked = jam_participant && dis.skipping_next;
    let rep_locked = jam_participant && dis.toggling_repeat_context && dis.toggling_repeat_track;

    widgets::row_centered(ui, row_height, |ui| {
        ui.spacing_mut().item_spacing.x = gap * scale;
        ui.add_space(center_pad);
        let shuf = state.app.playback.shuffle;
        let shuf_idle = if shuf { accent_fg } else { theme::text_dim() };
        let shuf_col = if shuf_locked {
            theme::with_alpha(shuf_idle, 0.35)
        } else {
            shuf_idle
        };
        let shuf_resp = ui
            .add_enabled_ui(!shuf_locked, |ui| {
                widgets::ghost_icon_btn_colored(
                    ui,
                    icon::SHUFFLE,
                    16.0,
                    30.0 * scale,
                    shuf_col,
                    theme::text(),
                    "Shuffle",
                )
            })
            .inner;
        if shuf_locked {
            shuf_resp.on_disabled_hover_text("Shuffle locked by Jam host");
        } else if shuf_resp.clicked() {
            reqs.push(UiRequest::SetShuffle(!shuf));
        }

        let prev_col = if prev_locked {
            theme::with_alpha(theme::text_dim(), 0.35)
        } else {
            theme::text_dim()
        };
        let prev_resp = ui
            .add_enabled_ui(!prev_locked, |ui| {
                widgets::ghost_icon_btn_colored(
                    ui,
                    icon::SKIP_BACK,
                    18.0,
                    32.0 * scale,
                    prev_col,
                    theme::text(),
                    "Previous",
                )
            })
            .inner;
        if prev_locked {
            prev_resp.on_disabled_hover_text("Previous track locked by Jam host");
        } else if prev_resp.clicked() {
            reqs.push(UiRequest::Prev);
        }

        // Play/Pause primary control styled by PlayButton variant
        let play_blocked = play_locked;
        let (play_rect, play_resp) = ui.allocate_exact_size(
            vec2(play_sz, play_sz),
            if play_blocked {
                Sense::hover()
            } else {
                Sense::click()
            },
        );
        let ph = if play_blocked {
            0.0
        } else {
            theme::anim_bool(ui.ctx(), play_resp.id.with("h"), play_resp.hovered(), 0.1)
        };
        if ui.is_rect_visible(play_rect) {
            let p = ui.painter();
            let draw_r = Rect::from_center_size(
                play_rect.center(),
                vec2(play_sz, play_sz) * (1.0 + 0.06 * ph),
            );
            let (base_fill, base_fg) = match ch.play_button {
                PlayButton::Accent => (accent, theme::on_fill(accent)),
                PlayButton::Disc => {
                    let f = if theme::light() {
                        Color32::from_gray(20)
                    } else {
                        Color32::WHITE
                    };
                    (f, theme::on_fill(f))
                }
                PlayButton::Ghost => (theme::glass(0.14 + 0.08 * ph), theme::text()),
                PlayButton::Bare => (Color32::TRANSPARENT, theme::text()),
            };
            let k = if play_blocked { 0.42 } else { 1.0 };
            let fill = base_fill.gamma_multiply(k);
            let fg = base_fg.gamma_multiply(k);
            if fill != Color32::TRANSPARENT {
                p.circle_filled(draw_r.center(), draw_r.width() * 0.5, fill);
            }
            let glyph = if is_playing { icon::PAUSE } else { icon::PLAY };
            fonts::paint_icon(p, draw_r.center(), glyph, 17.5 * ch.icon_scale, fg);
        }
        if play_blocked {
            play_resp.on_hover_text("Playback control locked by Jam host");
        } else {
            if play_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if play_resp.clicked() {
                if is_playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            }
        }

        let next_col = if next_locked {
            theme::with_alpha(theme::text_dim(), 0.35)
        } else {
            theme::text_dim()
        };
        let next_resp = ui
            .add_enabled_ui(!next_locked, |ui| {
                widgets::ghost_icon_btn_colored(
                    ui,
                    icon::SKIP_FORWARD,
                    18.0,
                    32.0 * scale,
                    next_col,
                    theme::text(),
                    "Next",
                )
            })
            .inner;
        if next_locked {
            next_resp.on_disabled_hover_text("Next track locked by Jam host");
        } else if next_resp.clicked() {
            reqs.push(UiRequest::Next);
        }

        let rep = state.app.playback.repeat;
        let rep_glyph = match rep {
            RepeatMode::Track => icon::REPEAT_1,
            _ => icon::REPEAT,
        };
        let rep_disabled = rep_locked;
        let rep_idle = if rep == RepeatMode::Off {
            theme::text_dim()
        } else {
            accent_fg
        };
        let rep_col = if rep_disabled {
            theme::with_alpha(rep_idle, 0.35)
        } else {
            rep_idle
        };
        let rep_resp = ui
            .add_enabled_ui(!rep_disabled, |ui| {
                widgets::ghost_icon_btn_colored(
                    ui,
                    rep_glyph,
                    16.0,
                    30.0 * scale,
                    rep_col,
                    theme::text(),
                    "Repeat",
                )
            })
            .inner;
        if rep_disabled {
            rep_resp.on_disabled_hover_text("Repeat locked by Jam host");
        } else if rep_resp.clicked() {
            let next = match rep {
                RepeatMode::Off => RepeatMode::Context,
                RepeatMode::Context => RepeatMode::Track,
                RepeatMode::Track => RepeatMode::Off,
            };
            reqs.push(UiRequest::SetRepeat(next));
        }
    });
}

struct ActionSizes {
    button: f32,
    gap: f32,
    slider: Option<f32>,
}

impl ActionSizes {
    fn new(available: f32, volume: bool) -> Self {
        let mut sizes = Self {
            button: 30.0,
            gap: 4.0,
            slider: volume.then_some(76.0),
        };
        if sizes.width() > available {
            sizes.button = 28.0;
            sizes.gap = 1.0;
            if volume {
                let spare = available - sizes.width();
                sizes.slider = Some((76.0 + spare).clamp(48.0, 76.0));
            }
        }
        sizes
    }

    fn width(&self) -> f32 {
        // Seven actions plus the optional mute button and volume slider.
        7.0 * self.button
            + 6.0 * self.gap
            + self
                .slider
                .map_or(0.0, |w| self.button + w + 2.0 * self.gap)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_right_actions(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    pos_ms: u32,
    duration_ms: u32,
    show_time: bool,
    sizes: ActionSizes,
    reqs: &mut Vec<UiRequest>,
) {
    ui.spacing_mut().item_spacing.x = sizes.gap;
    ui.spacing_mut().interact_size.y = sizes.button;
    let accent_fg = theme::accent_fg(accent);

    // Mini Player toggle
    if widgets::ghost_icon_btn_colored(
        ui,
        icon::MINIMIZE_2,
        15.0,
        sizes.button,
        if state.mini_player {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        "Mini Player (Ctrl+M)",
    )
    .clicked()
    {
        super::mini_player::toggle(ui.ctx(), state);
    }

    // Expand / Collapse Now Playing stage
    let np_glyph = if state.now_playing_open {
        icon::SHRINK
    } else {
        icon::EXPAND
    };
    if widgets::ghost_icon_btn_colored(
        ui,
        np_glyph,
        15.5,
        sizes.button,
        if state.now_playing_open {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        if state.now_playing_open {
            "Exit Now Playing (Esc)"
        } else {
            "Now Playing (L)"
        },
    )
    .clicked()
    {
        state.now_playing_open = !state.now_playing_open;
        if state.now_playing_open {
            state.np_opened_at = ui.input(|i| i.time);
        }
    }

    // Volume slider + mute toggle
    if let Some(slider_w) = sizes.slider {
        let vol = state.app.playback.volume;
        let (sl_rect, sl_resp) =
            ui.allocate_exact_size(vec2(slider_w, 20.0), Sense::click_and_drag());
        let drag_id = sl_resp.id.with("drag_v");
        let mut vol_f = if sl_resp.dragged() || sl_resp.drag_stopped() {
            ui.data(|d| d.get_temp::<f32>(drag_id))
                .unwrap_or(vol as f32)
        } else {
            vol as f32
        };
        if sl_resp.dragged() || sl_resp.clicked() || sl_resp.drag_stopped() {
            if let Some(pos) = sl_resp
                .interact_pointer_pos()
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            {
                let f = ((pos.x - sl_rect.left()) / sl_rect.width().max(1.0)).clamp(0.0, 1.0);
                vol_f = f * 100.0;
            }
            if sl_resp.clicked() || sl_resp.drag_stopped() {
                reqs.push(UiRequest::SetVolume(vol_f.round() as u8));
                ui.data_mut(|d| d.remove_temp::<f32>(drag_id));
            } else if sl_resp.dragged() {
                ui.data_mut(|d| d.insert_temp(drag_id, vol_f));
            }
        }
        if ui.is_rect_visible(sl_rect) {
            let p = ui.painter();
            let track = Rect::from_center_size(sl_rect.center(), vec2(slider_w - 2.0, 4.0));
            p.rect_filled(track, CornerRadius::same(2), theme::glass(0.18));
            let fill_w = track.width() * (vol_f / 100.0).clamp(0.0, 1.0);
            p.rect_filled(
                Rect::from_min_size(track.min, vec2(fill_w, 4.0)),
                CornerRadius::same(2),
                theme::text(),
            );
            if sl_resp.hovered() || sl_resp.dragged() {
                p.circle_filled(
                    pos2(track.left() + fill_w, track.center().y),
                    5.5,
                    theme::text(),
                );
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
        }

        let vol_glyph = if vol == 0 {
            icon::VOLUME_X
        } else if vol < 45 {
            icon::VOLUME_1
        } else {
            icon::VOLUME_2
        };
        if widgets::ghost_icon_btn(ui, vol_glyph, 16.0, sizes.button, "Mute / Unmute").clicked() {
            if vol > 0 {
                state.volume_muted_restore = Some(vol);
                reqs.push(UiRequest::SetVolume(0));
            } else {
                let restore = state.volume_muted_restore.take().unwrap_or(75);
                reqs.push(UiRequest::SetVolume(restore));
            }
        }
    }

    // Devices / Soloist button
    let dev_active = is_panel_open(state, DrawerTab::Devices);
    let is_remote = matches!(
        state.app.playback.target,
        PlaybackTarget::RemoteConnect { .. }
    );
    let route_col = if dev_active || state.app.playback.target != PlaybackTarget::None {
        accent_fg
    } else {
        theme::text_dim()
    };
    let route_tip = match &state.app.playback.target {
        PlaybackTarget::Soloist if state.app.jam.is_active() => {
            "Devices · spitefy Jam Host Output".to_owned()
        }
        PlaybackTarget::Soloist => "Devices · Local spitefy (Soloist)".to_owned(),
        PlaybackTarget::RemoteConnect { device_name, .. } if state.app.jam.is_active() => {
            format!("Devices · Jam on {device_name}")
        }
        PlaybackTarget::RemoteConnect { device_name, .. } => {
            format!("Devices · Playing on {device_name}")
        }
        PlaybackTarget::Local => "Devices · Local Audio".to_owned(),
        PlaybackTarget::None => "Connect Devices & Soloist".to_owned(),
    };
    let speaker_resp = widgets::ghost_icon_btn_colored(
        ui,
        icon::MONITOR_SPEAKER,
        16.0,
        sizes.button,
        route_col,
        theme::text(),
        &route_tip,
    );
    if (state.app.jam.is_active() || is_remote) && ui.is_rect_visible(speaker_resp.rect) {
        let dot_pos = pos2(
            speaker_resp.rect.right() - 5.0,
            speaker_resp.rect.top() + 5.0,
        );
        ui.painter().circle_filled(dot_pos, 2.5, accent_fg);
    }
    if speaker_resp.clicked() {
        toggle_panel(state, DrawerTab::Devices, reqs);
    }

    // Lyrics drawer button
    let lyr_active = is_panel_open(state, DrawerTab::Lyrics);
    if widgets::ghost_icon_btn_colored(
        ui,
        icon::MIC_VOCAL,
        15.5,
        sizes.button,
        if lyr_active {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        "Lyrics drawer",
    )
    .clicked()
    {
        toggle_panel(state, DrawerTab::Lyrics, reqs);
    }

    // Queue drawer button
    let q_active = is_panel_open(state, DrawerTab::Queue);
    if widgets::ghost_icon_btn_colored(
        ui,
        icon::LIST_MUSIC,
        16.0,
        sizes.button,
        if q_active {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        "Queue",
    )
    .clicked()
    {
        toggle_panel(state, DrawerTab::Queue, reqs);
    }

    // Local Audio 10-band EQ button + popover
    let eq_enabled = state.app.settings.local_eq.enabled;
    let eq_btn = widgets::ghost_icon_btn_colored(
        ui,
        icon::HEADPHONES,
        15.5,
        sizes.button,
        if eq_enabled || state.eq_popover_open {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        if eq_enabled {
            "Local Audio EQ (Active)"
        } else {
            "Local Audio EQ"
        },
    );
    if eq_btn.clicked() {
        state.eq_popover_open = !state.eq_popover_open;
    }
    if state.eq_popover_open {
        draw_eq_popover(ui.ctx(), eq_btn.rect, state, accent_fg, reqs);
    }

    // Sleep Timer button + popover
    let now_secs = ui.input(|i| i.time);
    let sleep_active = state.sleep_timer.is_active();
    let sleep_tip = if let Some(rem) = state.sleep_timer.remaining_label(now_secs) {
        format!("Sleep Timer: {rem}")
    } else {
        "Sleep Timer".to_owned()
    };
    let sleep_btn = widgets::ghost_icon_btn_colored(
        ui,
        icon::HISTORY,
        15.5,
        sizes.button,
        if sleep_active || state.sleep_menu_open {
            accent_fg
        } else {
            theme::text_dim()
        },
        theme::text(),
        &sleep_tip,
    );
    let opened_frame_id = egui::Id::unique("sleep_menu_opened_frame");
    if sleep_btn.clicked() {
        state.sleep_menu_open = !state.sleep_menu_open;
        if state.sleep_menu_open {
            let fnr = ui.ctx().cumulative_frame_nr();
            ui.ctx().data_mut(|d| d.insert_temp(opened_frame_id, fnr));
        }
    }
    if state.sleep_menu_open {
        draw_sleep_timer_popover(ui.ctx(), state, sleep_btn.rect, accent, opened_frame_id);
    }

    if show_time && duration_ms > 0 {
        ui.add_space(4.0);
        ui.label(fonts::rich_mono(
            format!(
                "{} / {}",
                theme::format_ms(pos_ms),
                theme::format_ms(duration_ms)
            ),
            11.0,
            theme::text_faint(),
        ));
    }
}

fn draw_sleep_timer_popover(
    ctx: &egui::Context,
    state: &mut UiState,
    anchor: Rect,
    accent: Color32,
    opened_frame_id: egui::Id,
) {
    let screen = ctx.content_rect();
    let pop_w = 212.0;
    let est_h = 206.0;
    let x = (anchor.right() - pop_w).clamp(
        screen.left() + 8.0,
        (screen.right() - pop_w - 8.0).max(screen.left() + 8.0),
    );
    let y = (anchor.top() - est_h - 8.0).max(screen.top() + 8.0);
    let now = ctx.input(|i| i.time);
    let mut close = false;

    let area_resp = egui::Area::new(egui::Id::unique("sleep_timer_popover"))
        .order(egui::Order::Foreground)
        .movable(false)
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            widgets::popover_frame(&ctx.global_style())
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    let row_w = pop_w - 22.0;
                    ui.set_width(row_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    widgets::row_centered(ui, 22.0, |ui| {
                        ui.label(fonts::rich_semibold("Sleep Timer", 13.0, theme::text()));
                        if let Some(rem) = state.sleep_timer.remaining_label(now) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(fonts::rich_mono(rem, 11.5, theme::accent_fg(accent)));
                            });
                        }
                    });
                    ui.add_space(2.0);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().left()
                            ..=ui.available_rect_before_wrap().right(),
                        ui.cursor().top(),
                        Stroke::new(1.0, theme::glass(0.08)),
                    );
                    ui.add_space(2.0);

                    let cur_off = !state.sleep_timer.is_active();
                    let cur_end_track = state.sleep_timer.after_current_track;
                    let options: [(&str, Option<f64>, bool, bool); 5] = [
                        ("Off", None, false, cur_off),
                        ("End of current track", None, true, cur_end_track),
                        ("15 minutes", Some(15.0 * 60.0), false, false),
                        ("30 minutes", Some(30.0 * 60.0), false, false),
                        ("60 minutes", Some(60.0 * 60.0), false, false),
                    ];
                    for (label, secs_opt, end_track, active) in options {
                        let (r, resp) = ui.allocate_exact_size(vec2(row_w, 28.0), Sense::click());
                        let hv =
                            theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.08);
                        if ui.is_rect_visible(r) {
                            if active {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    theme::with_alpha(accent, 0.16),
                                );
                            } else if hv > 0.01 {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    theme::glass(0.10 * hv),
                                );
                            }
                            let col = if active {
                                theme::accent_fg(accent)
                            } else if hv > 0.2 {
                                theme::text()
                            } else {
                                theme::text_dim()
                            };
                            ui.painter().text(
                                pos2(r.left() + 10.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                label,
                                fonts::regular(12.5),
                                col,
                            );
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            if end_track {
                                state.sleep_timer.end_time_secs = None;
                                state.sleep_timer.after_current_track = true;
                                state.sleep_timer.last_generation = state.app.playback.generation;
                                state.sleep_timer.last_track_uri = state
                                    .app
                                    .playback
                                    .current_track
                                    .as_ref()
                                    .map(|t| t.uri.clone());
                                state.set_toast("Sleep timer: pausing at end of track.");
                            } else if let Some(dur) = secs_opt {
                                state.sleep_timer.after_current_track = false;
                                state.sleep_timer.last_track_uri = None;
                                state.sleep_timer.end_time_secs = Some(now + dur);
                                state.set_toast(format!("Sleep timer set for {label}."));
                            } else {
                                state.sleep_timer.clear();
                                state.set_toast("Sleep timer cancelled.");
                            }
                            close = true;
                        }
                    }
                });
        });

    let pop_rect = area_resp.response.rect;
    let opened_frame = ctx.data(|d| d.get_temp::<u64>(opened_frame_id).unwrap_or(0));
    if !close && ctx.cumulative_frame_nr() > opened_frame {
        let any_click = ctx.input(|i| i.pointer.primary_clicked() || i.pointer.secondary_clicked());
        let ptr_pos = ctx.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()));
        if any_click && ptr_pos.is_none_or(|p| !pop_rect.contains(p) && !anchor.contains(p)) {
            close = true;
        }
    }
    if close {
        state.sleep_menu_open = false;
    }
}

fn paint_hover_time_tip(ui: &Ui, scrub: &widgets::ScrubberResult) {
    if let (Some(ms), Some(hx)) = (scrub.hover_ms, scrub.hover_x) {
        let label = theme::format_ms(ms);
        let p = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("player_bar_scrub_tip"),
        ));
        let galley = p.layout_no_wrap(label, fonts::mono(11.0), theme::text());
        let tip_w = (galley.size().x + 14.0).max(46.0);
        let half_w = tip_w * 0.5 + 2.0;
        let tip_rect = Rect::from_center_size(
            pos2(
                hx.clamp(scrub.rect.left() + half_w, scrub.rect.right() - half_w),
                scrub.rect.top() - 16.0,
            ),
            vec2(tip_w, 20.0),
        );
        p.rect_filled(tip_rect, CornerRadius::same(6), theme::menu_fill_solid());
        p.rect_stroke(
            tip_rect,
            CornerRadius::same(6),
            Stroke::new(1.0, theme::glass(0.14)),
            StrokeKind::Inside,
        );
        fonts::paint_centered(&p, tip_rect.center(), galley, theme::text());
    }
}

fn is_play_pause_locked(
    role: JamRole,
    dis: &spite_api::ConnectDisallows,
    is_playing: bool,
) -> bool {
    role == JamRole::Participant
        && if is_playing {
            dis.pausing
        } else {
            dis.resuming
        }
}

fn paint_rotated_disc(ui: &Ui, rect: Rect, tex_id: egui::TextureId, angle: f32) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.5;
    let segments = 48;
    let mut mesh = egui::epaint::Mesh::with_texture(tex_id);
    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: pos2(0.5, 0.5),
        color: Color32::WHITE,
    });
    let (sin_a, cos_a) = angle.sin_cos();
    for i in 0..=segments {
        let theta = (i as f32 / segments as f32) * TAU;
        let (st, ct) = theta.sin_cos();
        let px = center.x + radius * ct;
        let py = center.y + radius * st;
        let uvx = 0.5 + 0.5 * (ct * cos_a - st * sin_a);
        let uvy = 0.5 + 0.5 * (ct * sin_a + st * cos_a);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pos2(px, py),
            uv: pos2(uvx, uvy),
            color: Color32::WHITE,
        });
    }
    for i in 1..=segments {
        mesh.indices.push(0);
        mesh.indices.push(i as u32);
        mesh.indices.push((i + 1) as u32);
    }
    ui.painter().add(mesh);
}

fn is_panel_open(state: &UiState, tab: DrawerTab) -> bool {
    if state.now_playing_open {
        return match tab {
            DrawerTab::Lyrics => state.now_playing_tab == NowPlayingTab::Lyrics,
            DrawerTab::Queue => state.now_playing_tab == NowPlayingTab::Queue,
            DrawerTab::Devices | DrawerTab::History => false,
        };
    }
    state.drawer_open && state.drawer_tab == tab
}

/// Shows or hides a side panel. The Now Playing stage covers the drawer, so there lyrics and queue
/// switch its own tab, and the other panels leave the stage first.
pub fn toggle_panel(state: &mut UiState, tab: DrawerTab, reqs: &mut Vec<UiRequest>) {
    let open = !is_panel_open(state, tab);
    let stage_tab = match tab {
        DrawerTab::Lyrics => Some(NowPlayingTab::Lyrics),
        DrawerTab::Queue => Some(NowPlayingTab::Queue),
        DrawerTab::Devices | DrawerTab::History => None,
    };
    if let Some(stage_tab) = stage_tab.filter(|_| state.now_playing_open) {
        state.now_playing_tab = if open { stage_tab } else { NowPlayingTab::Art };
    } else {
        state.now_playing_open = false;
        state.drawer_open = open;
        state.drawer_tab = tab;
    }
    match tab {
        DrawerTab::Devices if open => reqs.push(UiRequest::RefreshDevices),
        DrawerTab::Queue if open => {
            state.loading_queue = true;
            reqs.push(UiRequest::LoadQueue);
        }
        _ => {}
    }
}

fn draw_eq_popover(
    ctx: &egui::Context,
    anchor: Rect,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    const BAND_LABELS: [&str; 10] = [
        "32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
    ];
    let screen = ctx.content_rect();
    let pop_w = 430.0f32.min(screen.width() - 24.0);
    let pop_h = 264.0;
    let pop_x = (anchor.right() - pop_w).clamp(screen.left() + 12.0, screen.right() - pop_w - 12.0);
    let pop_y = (anchor.top() - pop_h - 10.0).max(screen.top() + 48.0);

    let mut close = false;
    let mut cfg = state.app.settings.local_eq.clone();
    let mut changed = false;

    egui::Area::new(egui::Id::unique("local_eq_popover"))
        .order(egui::Order::Foreground)
        .movable(false)
        .fixed_pos(pos2(pop_x, pop_y))
        .show(ctx, |ui| {
            widgets::popover_frame(&ctx.global_style())
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(pop_w - 28.0);
                    widgets::row_centered(ui, 26.0, |ui| {
                        ui.label(fonts::rich_bold("Local Audio EQ", 15.0, theme::text()));
                        ui.add_space(6.0);
                        if ui.checkbox(&mut cfg.enabled, "Enabled").changed() {
                            changed = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::ghost_icon_btn(ui, icon::X, 14.0, 24.0, "Close").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.label(fonts::rich_regular(
                        "10-band biquad EQ & ReplayGain (applies to Local Files playback)",
                        11.5,
                        theme::text_faint(),
                    ));
                    ui.add_space(8.0);

                    widgets::row_wrapped_centered(ui, 26.0, |ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for (id, label, bands, preamp) in [
                            ("flat", "Flat", [0.0; 10], 0.0),
                            (
                                "bass_boost",
                                "Bass Boost",
                                [5.5, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.0, 0.5],
                                -2.0,
                            ),
                            (
                                "vocal",
                                "Vocal",
                                [-2.0, -1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -1.0],
                                -1.0,
                            ),
                            (
                                "electronic",
                                "Electronic",
                                [4.5, 3.5, 1.0, -1.0, -1.5, 0.5, 2.0, 3.0, 3.5, 4.0],
                                -2.0,
                            ),
                        ] {
                            if widgets::chip(ui, label, cfg.preset == id, accent).clicked() {
                                cfg.preset = id.to_owned();
                                cfg.bands_db = bands;
                                cfg.preamp_db = preamp;
                                if id != "flat" {
                                    cfg.enabled = true;
                                }
                                changed = true;
                            }
                        }
                    });
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (idx, lbl) in BAND_LABELS.iter().enumerate() {
                            ui.vertical(|ui| {
                                ui.set_width(32.0);
                                let resp = ui.add(
                                    egui::Slider::new(&mut cfg.bands_db[idx], -12.0..=12.0)
                                        .vertical()
                                        .show_value(false),
                                );
                                if resp.changed() {
                                    cfg.preset = "custom".to_owned();
                                    cfg.enabled = true;
                                    changed = true;
                                }
                                ui.label(fonts::rich_mono(*lbl, 9.5, theme::text_dim()));
                            });
                        }
                    });
                    ui.add_space(8.0);

                    widgets::row_centered(ui, 26.0, |ui| {
                        ui.label(fonts::rich_regular("Preamp:", 12.0, theme::text_dim()));
                        if ui
                            .add(egui::Slider::new(&mut cfg.preamp_db, -12.0..=12.0).suffix(" dB"))
                            .changed()
                        {
                            changed = true;
                        }
                        ui.add_space(8.0);
                        if ui
                            .checkbox(&mut cfg.replaygain_enabled, "ReplayGain")
                            .changed()
                        {
                            changed = true;
                        }
                    });
                });
        });

    if changed {
        state.app.settings.local_eq = cfg.clone();
        reqs.push(UiRequest::SetLocalEq(cfg));
    }
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.eq_popover_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_capsule_rect_centers_and_respects_screen_margins() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let cap = floating_capsule_rect(screen);
        assert!((cap.center().x - 640.0).abs() < 0.5);
        assert!(cap.bottom() < screen.bottom());
        assert!(cap.width() <= 960.0 && cap.width() >= 620.0);
        assert!(cap.height() >= 66.0);
    }

    #[test]
    fn play_pause_disallows_applies_only_to_jam_participant() {
        let host_locked = spite_api::ConnectDisallows {
            pausing: true,
            resuming: true,
            ..Default::default()
        };
        assert!(!is_play_pause_locked(
            JamRole::HostOutput,
            &host_locked,
            true
        ));
        assert!(!is_play_pause_locked(
            JamRole::HostOutput,
            &host_locked,
            false
        ));
        assert!(!is_play_pause_locked(
            JamRole::default(),
            &host_locked,
            true
        ));
        assert!(is_play_pause_locked(
            JamRole::Participant,
            &host_locked,
            true
        ));
        assert!(is_play_pause_locked(
            JamRole::Participant,
            &host_locked,
            false
        ));
    }
}
