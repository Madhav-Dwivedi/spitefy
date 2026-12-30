//! Full-window seamless shader/cover backdrop and Now Playing stage supporting
//! all 31 data-driven `preset::Preset` configurations (Split, LyricsOnly, CoverHero, Corner).

use std::f32::consts::TAU;
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Image, Layout, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

use spite_core::PlaybackStatus;

use crate::art;
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset::{self, BgMode, Layout as CoverLayout, PageBg, Shape};
use crate::shader::{Background, Params};
use crate::state::{ContextMenuTarget, NowPlayingTab, Route, SettingsCategory, UiState};
use crate::theme;

use super::{
    karaoke::{self, KaraokeState},
    titlebar, widgets,
};

/// Paints the seamless backdrop behind the entire window for browse pages.
#[allow(clippy::too_many_arguments)]
pub fn paint_page_backdrop(
    ui: &Ui,
    rect: Rect,
    state: &UiState,
    covers: &mut CoverCache,
    bg: &Background,
    accent: Color32,
) {
    let p = preset::active();
    let app = &p.app;
    let bkg = &p.background;

    let brightness_mul = state.app.settings.bg_brightness.clamp(0.3, 1.5);
    let dim_val = app.page_dim.unwrap_or(bkg.page_dim)
        * brightness_mul
        * art::readable_dim(state.art_brightness);

    match app.page_bg {
        PageBg::Solid => {
            if !crate::win_backdrop::shows() {
                ui.painter().rect_filled(rect, 0.0, p.solid());
            } else {
                ui.painter()
                    .rect_filled(rect, 0.0, theme::with_alpha(p.solid(), 0.35));
            }
        }
        PageBg::Accent => {
            if !crate::win_backdrop::shows() {
                ui.painter().rect_filled(rect, 0.0, p.solid());
            }
            let wash_col = theme::with_alpha(accent, if theme::light() { 0.10 } else { 0.16 });
            ui.painter().rect_filled(rect, 0.0, wash_col);
        }
        PageBg::Same | PageBg::Static => {
            if !crate::win_backdrop::shows() {
                ui.painter().rect_filled(rect, 0.0, p.solid());
            }
            if bkg.mode == BgMode::CoverFullbleed {
                if let Some(track) = &state.app.playback.current_track
                    && let Some(tex) = covers.get(ui.ctx(), &track.cover_url)
                {
                    paint_cover_fill(ui, rect, tex, 1.0);
                    let veil = if theme::light() {
                        theme::with_alpha(p.solid(), 0.84)
                    } else {
                        theme::shade((1.0 - dim_val.clamp(0.08, 0.85)).clamp(0.25, 0.92))
                    };
                    ui.painter().rect_filled(rect, 0.0, veil);
                }
            } else {
                let speed = state.app.settings.bg_speed.clamp(0.0, 2.5);
                let time = if app.page_bg == PageBg::Static {
                    0.0
                } else {
                    state.bg_time as f32 * speed * bkg.speed
                };
                bg.paint(
                    ui.painter(),
                    rect,
                    Params {
                        time,
                        blend: 1.0,
                        intensity: if app.page_bg == PageBg::Static {
                            0.0
                        } else {
                            bkg.intensity * 0.28
                        },
                        saturation: app.page_saturation.unwrap_or(bkg.saturation),
                        dim: dim_val.clamp(0.12, 0.72),
                        scale: app.page_scale.unwrap_or(bkg.scale),
                        contrast: app.page_contrast,
                        dither: bkg.dither,
                        rotate: time * 0.015,
                        alpha: if crate::win_backdrop::shows() {
                            0.55
                        } else {
                            1.0
                        },
                    },
                );
                if theme::light() {
                    let light_alpha = if crate::win_backdrop::shows() {
                        0.72
                    } else {
                        0.86
                    };
                    ui.painter()
                        .rect_filled(rect, 0.0, theme::with_alpha(p.solid(), light_alpha));
                }
            }
        }
    }

    if let Some([alpha_top, alpha_bot]) = app.page_wash {
        let col = if !app.page_wash_color.is_empty() {
            preset::paint(&app.page_wash_color, accent)
        } else {
            accent
        };
        let a = ((alpha_top + alpha_bot) * 0.5).clamp(0.0, 0.45);
        if a > 0.005 {
            ui.painter()
                .rect_filled(rect, 0.0, theme::with_alpha(col, a));
        }
    }
}

/// Renders the immersive Now Playing stage across `full_rect`, keeping interactive controls above `bottom_bar_h`.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    full_rect: Rect,
    bottom_bar_h: f32,
    state: &mut UiState,
    covers: &mut CoverCache,
    bg: &Background,
    karaoke_state: &mut KaraokeState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let rect = full_rect;
    let content_rect = full_rect.with_max_y((full_rect.bottom() - bottom_bar_h).max(240.0));
    let p = preset::active();
    let bkg = &p.background;
    let np = &p.now_playing;
    let cov = &p.cover;

    let mut stage = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    stage.set_clip_rect(rect);

    let minimized = ui.ctx().input(|i| i.viewport().minimized.unwrap_or(false));
    let hidden_in_tray = crate::win_tray::is_window_hidden();
    let focused = ui.ctx().input(|i| i.focused);
    if !minimized && !hidden_in_tray {
        let (_, _, is_playing) = state.playback_progress();
        let is_animated_bg = matches!(bkg.mode, BgMode::Kawarp)
            && state.app.settings.bg_speed > 0.0
            && bkg.speed > 0.0;
        let is_spinning = cov.shape == Shape::Record && (is_playing || cov.spin_when_paused);
        let is_karaoke = state.now_playing_tab == NowPlayingTab::Lyrics && is_playing;
        if bg.is_crossfading() || is_spinning || is_karaoke || (is_animated_bg && is_playing) {
            if focused || bg.is_crossfading() {
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        } else if is_playing {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }

    // 1. Background stage (Kawarp GLSL/WGSL, Fullbleed Cover, AccentGradient, Solid, Overlays, Scrim)
    let base_solid = if !p.app.np_solid.is_empty() {
        preset::paint(&p.app.np_solid, accent)
    } else {
        preset::hex(&bkg.solid).unwrap_or_else(|| Color32::from_rgb(11, 11, 13))
    };
    stage.painter().rect_filled(rect, 0.0, base_solid);

    let brightness_mul = state.app.settings.bg_brightness.clamp(0.3, 1.5);
    let dim_val =
        (bkg.np_dim * brightness_mul * art::readable_dim(state.art_brightness)).clamp(0.12, 0.85);

    match bkg.mode {
        BgMode::Solid => {}
        BgMode::AccentGradient => {
            stage.painter().rect_filled(
                rect,
                0.0,
                theme::with_alpha(accent, 0.24 * brightness_mul),
            );
        }
        BgMode::CoverFullbleed => {
            if let Some(track) = state.app.playback.current_track.clone()
                && let Some(tex) = covers.get(stage.ctx(), &track.cover_url)
            {
                paint_cover_fill(&stage, rect, tex, 1.0);
                let scrim_a = bkg.scrim.max(1.0 - dim_val).clamp(0.25, 0.90);
                stage.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(10, 10, 14, (scrim_a * 255.0) as u8),
                );
            }
        }
        BgMode::Kawarp | BgMode::CoverStatic => {
            let speed = state.app.settings.bg_speed.clamp(0.0, 2.5);
            let time = if bkg.mode == BgMode::CoverStatic {
                0.0
            } else {
                state.bg_time as f32 * speed * bkg.speed
            };
            bg.paint(
                stage.painter(),
                rect,
                Params {
                    time,
                    blend: 1.0,
                    intensity: if bkg.mode == BgMode::CoverStatic {
                        0.0
                    } else {
                        bkg.intensity * 0.30
                    },
                    saturation: bkg.saturation,
                    dim: dim_val,
                    scale: bkg.scale,
                    contrast: bkg.np_contrast,
                    dither: bkg.dither,
                    rotate: time * 0.02,
                    alpha: 1.0,
                },
            );
        }
    }

    for ov in &bkg.overlays {
        let col = preset::paint(&ov.color, accent);
        let center = pos2(
            rect.left() + rect.width() * ov.x,
            rect.top() + rect.height() * ov.y,
        );
        let r = rect.width().max(rect.height()) * ov.rx.max(ov.ry) * 0.5;
        stage
            .painter()
            .circle_filled(center, r, theme::with_alpha(col, ov.alpha));
    }

    if bkg.scrim > 0.0 && bkg.mode != BgMode::CoverFullbleed {
        stage
            .painter()
            .rect_filled(rect, 0.0, theme::shade(bkg.scrim.clamp(0.0, 0.85)));
    }

    // Top-of-window drag strip for titlebar area
    let drag_rect = Rect::from_min_size(rect.min, vec2(rect.width(), titlebar::HEIGHT));
    titlebar::drag_area(&stage, drag_rect, "np-stage-drag");

    let inner = content_rect.shrink2(vec2(28.0, 14.0));
    let mut content = stage.new_child(egui::UiBuilder::new().max_rect(inner));

    // 2. Stage Top Bar (Back + Segmented Tabs on left; quick Preset selector + Close clear of window notch)
    widgets::row_centered(&mut content, 34.0, |ui| {
        let r_gap = titlebar::right_gap(ui.ctx(), inner, 8.0);
        ui.spacing_mut().item_spacing.x = 10.0;
        if stage_btn(ui, Some(icon::CHEVRON_DOWN), "Back", false).clicked() {
            state.now_playing_open = false;
        }

        if let Some(tab) = stage_segmented(
            ui,
            &[
                (NowPlayingTab::Lyrics, "Lyrics"),
                (NowPlayingTab::Art, "Art"),
                (NowPlayingTab::Queue, "Queue"),
            ],
            state.now_playing_tab,
        ) {
            state.now_playing_tab = tab;
            if tab == NowPlayingTab::Queue {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(r_gap);
            // Compact preset pill button opens Settings › Appearance directly
            if stage_btn(ui, Some(icon::SPARKLES), &p.name, false).clicked() {
                state.settings_tab = SettingsCategory::Appearance;
                state.settings_overlay_open = true;
            }
        });
    });

    content.add_space(12.0);
    let body_h = (content.available_height() - 12.0).max(200.0);
    let layout_mode = if state.now_playing_tab == NowPlayingTab::Art {
        CoverLayout::CoverHero
    } else {
        cov.layout_in(false)
    };

    // 3. Stage Body matching `preset.cover.layout`
    match layout_mode {
        CoverLayout::LyricsOnly => {
            content.allocate_ui_with_layout(
                vec2(content.available_width(), body_h),
                Layout::top_down(Align::Center),
                |ui| {
                    let col_w = ui.available_width().min(860.0);
                    ui.set_max_width(col_w);
                    if state.now_playing_tab == NowPlayingTab::Queue {
                        draw_stage_queue(ui, state, covers, accent, reqs);
                    } else {
                        karaoke::draw(
                            ui,
                            state,
                            karaoke_state,
                            &p.lyrics,
                            accent,
                            false,
                            true,
                            reqs,
                        );
                    }
                },
            );
        }
        CoverLayout::CoverHero => {
            content.allocate_ui_with_layout(
                vec2(content.available_width(), body_h),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.add_space(((body_h - 460.0) * 0.35).max(8.0));
                    draw_cover_and_meta(ui, state, covers, p, accent, true, reqs);
                },
            );
        }
        CoverLayout::Split | CoverLayout::Corner => {
            let frac = np
                .panel_frac
                .map_or(0.42, |[num, den]| (num / den.max(1.0)).clamp(0.32, 0.50));
            let body_rect = Rect::from_min_size(
                content.cursor().min,
                vec2(content.available_width(), body_h),
            );
            content.allocate_rect(body_rect, Sense::hover());
            let gap = 28.0;
            let left_w = ((body_rect.width() - gap) * frac).clamp(260.0, 440.0);
            let left_rect = Rect::from_min_size(body_rect.min, vec2(left_w, body_h));
            let right_rect = Rect::from_min_max(
                pos2(
                    (left_rect.right() + gap).min(body_rect.right()),
                    body_rect.top(),
                ),
                body_rect.max,
            );

            let mut left_ui = content.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            left_ui.set_clip_rect(content.clip_rect().intersect(left_rect));
            left_ui.add_space(((body_h - 460.0) * 0.38).max(8.0));
            draw_cover_and_meta(&mut left_ui, state, covers, p, accent, false, reqs);

            let mut right_ui = content.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(Layout::top_down(Align::LEFT)),
            );
            right_ui.set_clip_rect(content.clip_rect().intersect(right_rect));
            match state.now_playing_tab {
                NowPlayingTab::Queue => {
                    draw_stage_queue(&mut right_ui, state, covers, accent, reqs)
                }
                NowPlayingTab::Lyrics | NowPlayingTab::Art => {
                    karaoke::draw(
                        &mut right_ui,
                        state,
                        karaoke_state,
                        &p.lyrics,
                        accent,
                        false,
                        true,
                        reqs,
                    );
                }
            }
        }
    }
}

fn draw_cover_and_meta(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    p: &preset::Preset,
    accent: Color32,
    hero: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let cov = &p.cover;
    let np = &p.now_playing;
    let (pos_ms, _, is_playing) = state.playback_progress();
    let max_dim = if hero { 390.0 } else { 336.0 };
    let art_dim = ((ui.available_width() - 32.0) * cov.size.clamp(0.75, 1.1))
        .clamp(240.0, cov.max_px.unwrap_or(max_dim));
    let track_opt = state.app.playback.current_track.clone();

    if let Some(track) = &track_opt {
        let (art_rect, _) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::hover());
        if cov.shadow > 0.0 {
            let sh_r = CornerRadius::same(
                if cov.shape == Shape::Circle || cov.shape == Shape::Record {
                    255
                } else {
                    cov.radius.clamp(4.0, 40.0) as u8
                },
            );
            ui.painter().rect_filled(
                art_rect.expand(4.0).translate(vec2(0.0, 10.0)),
                sh_r,
                Color32::from_rgba_unmultiplied(
                    0,
                    0,
                    0,
                    (cov.shadow * 165.0).clamp(40.0, 190.0) as u8,
                ),
            );
        }

        if cov.shape == Shape::Record {
            let secs = cov.spin_secs.max(8.0);
            let angle = if is_playing || cov.spin_when_paused {
                (pos_ms as f32 / 1000.0) * TAU / secs
            } else {
                0.0
            };
            draw_spinning_record(
                ui,
                covers,
                &track.cover_url,
                art_rect,
                angle,
                cov.record_details,
                accent,
            );
        } else {
            let radius = cov
                .radius_pct
                .map_or(cov.radius, |pct| art_dim * pct / 100.0)
                .clamp(2.0, 255.0);
            let circle = cov.shape == Shape::Circle;
            widgets::paint_cover(
                ui,
                covers,
                &track.cover_url,
                art_rect,
                radius,
                circle,
                0.0,
                0.0,
                0.0,
                Color32::WHITE,
            );
            if cov.outline[0] > 0.0 && cov.outline[1] > 0.0 {
                ui.painter().rect_stroke(
                    art_rect,
                    if circle {
                        CornerRadius::same(255)
                    } else {
                        CornerRadius::same(radius as u8)
                    },
                    Stroke::new(
                        cov.outline[0],
                        Color32::from_rgba_unmultiplied(
                            255,
                            255,
                            255,
                            (cov.outline[1] * 255.0) as u8,
                        ),
                    ),
                    StrokeKind::Inside,
                );
            }
        }
    } else {
        let (art_rect, _) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::hover());
        widgets::paint_cover(
            ui,
            covers,
            "",
            art_rect,
            14.0,
            false,
            0.0,
            0.0,
            0.0,
            Color32::WHITE,
        );
    }

    if np.show_title {
        ui.add_space(18.0);
        let ctrl_w = art_dim.clamp(220.0, 380.0);
        if let Some(track) = &track_opt {
            let title_font = if np.title_lyric_font {
                fonts::lyric_font(
                    &p.lyrics.font,
                    np.title_weight,
                    np.title_px.clamp(16.0, 28.0),
                )
            } else {
                fonts::weighted(np.title_weight, np.title_px.clamp(16.0, 28.0))
            };
            let title_col = Color32::WHITE.gamma_multiply(np.title_alpha);
            let art_px = np.artist_px.clamp(12.5, 19.0);
            let heart_w = if track.id.is_empty() { 0.0 } else { 40.0 };
            let text_w = (ctrl_w - heart_w - 4.0).max(120.0);
            let title_text = if track.name.trim().is_empty() {
                "Loading track…"
            } else {
                track.name.as_str()
            };
            let t_gal =
                widgets::truncate_to_width(ui.painter(), title_text, title_font, title_col, text_w);
            let meta_h = (t_gal.size().y + 3.0 + art_px * 1.35).max(40.0);
            let (meta_rect, _) = ui.allocate_exact_size(vec2(ctrl_w, meta_h), Sense::hover());

            let text_rect = Rect::from_min_size(meta_rect.min, vec2(text_w, meta_rect.height()));
            let mut text_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(text_rect)
                    .layout(Layout::top_down(Align::LEFT)),
            );
            text_ui.set_clip_rect(ui.clip_rect().intersect(text_rect));
            text_ui.spacing_mut().item_spacing.y = 3.0;
            let (t_r, _) = text_ui.allocate_exact_size(
                vec2(t_gal.size().x.min(text_w), t_gal.size().y),
                Sense::hover(),
            );
            text_ui.painter().galley(t_r.min, t_gal, title_col);

            let artist_text = track.artist_line();
            let artist_col = Color32::from_gray(205).gamma_multiply(np.artist_alpha);
            if let Some(aid) = track.artist_ids.first().filter(|s| !s.is_empty()) {
                if widgets::link_label(&mut text_ui, &artist_text, artist_col, art_px).clicked() {
                    state.now_playing_open = false;
                    state.loading_detail = true;
                    state.navigate(Route::Artist(aid.clone()));
                    reqs.push(UiRequest::LoadArtist(aid.clone()));
                }
            } else {
                let a_gal = widgets::truncate_to_width(
                    text_ui.painter(),
                    &artist_text,
                    fonts::regular(art_px),
                    artist_col,
                    text_w,
                );
                let (a_r, _) = text_ui.allocate_exact_size(
                    vec2(a_gal.size().x.min(text_w), a_gal.size().y),
                    Sense::hover(),
                );
                text_ui.painter().galley(a_r.min, a_gal, artist_col);
            }

            if !track.id.is_empty() {
                let right_rect = Rect::from_min_max(
                    pos2(meta_rect.right() - 38.0, meta_rect.top()),
                    meta_rect.max,
                );
                let mut h_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                let is_saved = state.saved_track_ids.contains(&track.id);
                if widgets::ghost_icon_btn_colored(
                    &mut h_ui,
                    icon::HEART,
                    19.0,
                    34.0,
                    if is_saved {
                        accent
                    } else {
                        Color32::from_gray(215)
                    },
                    accent,
                    if is_saved {
                        "Remove from Liked Songs"
                    } else {
                        "Save to Liked Songs"
                    },
                )
                .clicked()
                {
                    reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                }
            }
        } else {
            let (meta_rect, _) = ui.allocate_exact_size(vec2(ctrl_w, 40.0), Sense::hover());
            let mut empty_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(meta_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            empty_ui.label(fonts::rich_semibold(
                "Nothing playing",
                20.0,
                Color32::WHITE,
            ));
        }
    }
}

fn draw_stage_queue(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 26.0, |ui| {
        ui.label(fonts::rich_semibold("Up Next", 16.0, Color32::WHITE));
        if state.app.autoplay.enabled && state.app.autoplay.queued_count > 0 {
            ui.add_space(6.0);
            theme::status_pill(
                ui,
                &format!("Autoplay · {} queued", state.app.autoplay.queued_count),
                accent,
            );
        }
    });
    ui.add_space(10.0);

    if state.loading_queue {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Loading Connect queue…",
                13.5,
                Color32::from_gray(185),
            ));
        });
        return;
    }

    let items: Vec<spite_core::TrackRef> = if !state.app.queue.upcoming.is_empty() {
        state.app.queue.upcoming.clone()
    } else if let Some(cq) = state.connect_queue.as_ref().filter(|q| !q.queue.is_empty()) {
        cq.queue
            .iter()
            .map(spite_core::TrackRef::from_api_track)
            .collect()
    } else {
        Vec::new()
    };

    if items.is_empty() {
        ui.label(fonts::rich_regular(
            "Queue is empty.",
            13.5,
            Color32::from_gray(175),
        ));
        return;
    }

    let lookahead_count = state.app.queue.context_lookahead_count;
    let lookahead_start = if lookahead_count > 0 && lookahead_count < items.len() {
        Some(items.len() - lookahead_count)
    } else {
        None
    };
    let autoplay_uris = state.app.queue.autoplay_uris.clone();
    let row_h = widgets::track_row_height();
    let total_rows = items.len();
    ScrollArea::vertical()
        .id_salt("np_stage_queue")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total_rows, |ui, row_range| {
            let w = ui.available_width().max(220.0);
            let is_playing = state.app.playback.status == PlaybackStatus::Playing;
            let cur_uri = state
                .app
                .playback
                .current_track
                .as_ref()
                .map(|t| t.uri.clone())
                .unwrap_or_default();
            for idx in row_range {
                let track = &items[idx];
                if lookahead_start == Some(idx) {
                    ui.label(fonts::rich_semibold(
                        "Next from Playlist / Album",
                        12.0,
                        Color32::from_gray(175),
                    ));
                }
                let is_cur = track.uri == cur_uri;
                let is_auto = autoplay_uris.iter().any(|u| u == &track.uri);
                let title = if track.name.trim().is_empty() {
                    "Loading track…"
                } else {
                    track.name.as_str()
                };
                let row = if is_auto {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let r = widgets::track_row(
                            ui,
                            covers,
                            ("np_q", idx, &track.uri),
                            (w - 76.0).max(160.0),
                            Some(idx),
                            &track.cover_url,
                            title,
                            &track.artist_line(),
                            (!track.album_name.is_empty()).then_some(track.album_name.as_str()),
                            track.duration_ms,
                            is_cur,
                            is_playing,
                            !track.id.is_empty() && state.saved_track_ids.contains(&track.id),
                            accent,
                            true,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            theme::status_pill(ui, "Autoplay", accent);
                        });
                        r
                    })
                    .inner
                } else {
                    widgets::track_row(
                        ui,
                        covers,
                        ("np_q", idx, &track.uri),
                        w,
                        Some(idx),
                        &track.cover_url,
                        title,
                        &track.artist_line(),
                        (!track.album_name.is_empty()).then_some(track.album_name.as_str()),
                        track.duration_ms,
                        is_cur,
                        is_playing,
                        !track.id.is_empty() && state.saved_track_ids.contains(&track.id),
                        accent,
                        true,
                    )
                };
                if row.play {
                    if is_cur {
                        if is_playing {
                            reqs.push(UiRequest::Pause);
                        } else {
                            reqs.push(UiRequest::Play);
                        }
                    } else {
                        reqs.push(super::drawer::play_queue_item(&items, idx));
                    }
                } else if row.toggle_save && !track.id.is_empty() {
                    reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                } else if row.menu {
                    let pos = row
                        .menu_pos
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                        .unwrap_or(row.rect.center());
                    state.open_context_menu(
                        ui.ctx(),
                        pos,
                        ContextMenuTarget::Track {
                            track: track.clone(),
                            playlist_ctx: None,
                        },
                    );
                }
            }
        });
}

fn draw_spinning_record(
    ui: &mut Ui,
    covers: &mut CoverCache,
    url: &str,
    rect: Rect,
    angle: f32,
    details: bool,
    accent: Color32,
) {
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    let p = ui.painter();

    p.circle_filled(center, r, Color32::from_rgb(18, 18, 22));
    if details {
        for ring in [0.92, 0.80, 0.68, 0.56] {
            p.circle_stroke(
                center,
                r * ring,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
            );
        }
    }

    let label_r = r * 0.48;
    if let Some(tex) = covers.get(ui.ctx(), url) {
        let mut mesh = egui::epaint::Mesh::with_texture(tex.id());
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center,
            uv: pos2(0.5, 0.5),
            color: Color32::WHITE,
        });
        let (sin_a, cos_a) = angle.sin_cos();
        let segs = 56;
        for i in 0..=segs {
            let theta = (i as f32 / segs as f32) * TAU;
            let (st, ct) = theta.sin_cos();
            mesh.vertices.push(egui::epaint::Vertex {
                pos: pos2(center.x + label_r * ct, center.y + label_r * st),
                uv: pos2(
                    0.5 + 0.5 * (ct * cos_a - st * sin_a),
                    0.5 + 0.5 * (ct * sin_a + st * cos_a),
                ),
                color: Color32::WHITE,
            });
        }
        for i in 1..=segs {
            mesh.indices.push(0);
            mesh.indices.push(i as u32);
            mesh.indices.push((i + 1) as u32);
        }
        p.add(mesh);
    } else {
        p.circle_filled(center, label_r, theme::with_alpha(accent, 0.35));
    }

    p.circle_filled(center, 7.5, Color32::from_rgb(12, 12, 15));
    p.circle_stroke(center, 7.5, Stroke::new(1.2, Color32::from_gray(110)));
}

fn paint_cover_fill(ui: &Ui, rect: Rect, tex: &egui::TextureHandle, alpha: f32) {
    let tex_size = tex.resolution_vec2();
    let scale = (rect.width() / tex_size.x.max(1.0)).max(rect.height() / tex_size.y.max(1.0));
    let draw_size = tex_size * scale;
    let draw_rect = Rect::from_center_size(rect.center(), draw_size);
    Image::new(tex)
        .fit_to_exact_size(draw_size)
        .tint(Color32::WHITE.gamma_multiply(alpha))
        .paint_at(ui, draw_rect);
}

fn stage_btn(ui: &mut Ui, glyph: Option<char>, label: &str, active: bool) -> egui::Response {
    let fg = Color32::WHITE;
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(13.0), fg);
    let extra = if glyph.is_some() { 20.0 } else { 0.0 };
    let (rect, resp) =
        ui.allocate_exact_size(vec2(galley.size().x + 26.0 + extra, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if active {
            Color32::from_rgba_unmultiplied(255, 255, 255, 42)
        } else if resp.hovered() {
            Color32::from_rgba_unmultiplied(255, 255, 255, 30)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(16), fill);
        // Center the icon and label as one group, with a six point gap.
        if let Some(g) = glyph {
            fonts::paint_icon(
                ui.painter(),
                pos2(rect.left() + 13.0 + 7.0, rect.center().y),
                g,
                14.0,
                fg,
            );
        }
        fonts::paint_centered(
            ui.painter(),
            rect.center() + vec2(extra * 0.5, 0.0),
            galley,
            fg,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn stage_segmented<T: Copy + PartialEq>(ui: &mut Ui, items: &[(T, &str)], current: T) -> Option<T> {
    let mut picked = None;
    let mut segs = Vec::with_capacity(items.len());
    let mut total_w = 6.0_f32;
    for (idx, &(val, label)) in items.iter().enumerate() {
        let galley =
            ui.painter()
                .layout_no_wrap(label.to_owned(), fonts::semibold(12.5), Color32::WHITE);
        let seg_w = galley.size().x + 22.0;
        total_w += seg_w;
        if idx > 0 {
            total_w += 2.0;
        }
        segs.push((val, galley, seg_w));
    }

    let (pill_rect, _) = ui.allocate_exact_size(vec2(total_w, 32.0), Sense::hover());
    if ui.is_rect_visible(pill_rect) {
        ui.painter().rect_filled(
            pill_rect,
            CornerRadius::same(16),
            Color32::from_rgba_unmultiplied(255, 255, 255, 14),
        );
    }

    let inner_rect = pill_rect.shrink2(vec2(3.0, 3.0));
    let mut inner_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    inner_ui.spacing_mut().item_spacing.x = 2.0;
    inner_ui.spacing_mut().interact_size.y = 26.0;

    for (val, galley, seg_w) in segs {
        let selected = val == current;
        let (rect, resp) = inner_ui.allocate_exact_size(vec2(seg_w, 26.0), Sense::click());
        if inner_ui.is_rect_visible(rect) {
            if selected {
                inner_ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(13),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                );
            } else if resp.hovered() {
                inner_ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(13),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                );
            }
            fonts::paint_centered(inner_ui.painter(), rect.center(), galley, Color32::WHITE);
        }
        if resp.hovered() {
            inner_ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            picked = Some(val);
        }
    }
    picked
}
