use std::f32::consts::PI;
use std::time::{Duration, Instant};

use egui::{Align, Color32, CornerRadius, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use spite_lyrics::{LyricLine, Lyrics, SyncKind};

use crate::bridge::UiRequest;
use crate::fonts;
use crate::state::UiState;
use crate::theme::{LyricsThemeConfig, ThemeTokens};

#[derive(Default)]
pub struct KaraokeState {
    pub last_track_key: String,
    pub last_active_line: Option<usize>,
    pub manual_scroll_until: Option<Instant>,
}

impl KaraokeState {
    pub fn reset_for_track(&mut self, track_key: &str) {
        if self.last_track_key != track_key {
            self.last_track_key = track_key.to_owned();
            self.last_active_line = None;
            self.manual_scroll_until = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &UiState,
    karaoke: &mut KaraokeState,
    lyrics_cfg: &LyricsThemeConfig,
    tokens: &ThemeTokens,
    compact: bool,
    on_dark_stage: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(track) = state.app.playback.current_track.as_ref() else {
        ui.centered_and_justified(|ui| {
            ui.label(fonts::rich_regular(
                "Play a track to view synced lyrics",
                14.0,
                if on_dark_stage {
                    Color32::from_gray(180)
                } else {
                    tokens.text_muted
                },
            ));
        });
        return;
    };

    let track_key = track.uri.clone();
    karaoke.reset_for_track(&track_key);

    let loading = state.loading_lyrics.contains(&track_key);
    let entry = state.lyrics_cache.get(&track_key);

    match entry {
        None if loading => {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label(fonts::rich_regular(
                        "Fetching lyrics",
                        13.5,
                        if on_dark_stage {
                            Color32::from_gray(195)
                        } else {
                            tokens.text_muted
                        },
                    ));
                });
            });
        }
        None | Some(Ok(None)) => {
            ui.centered_and_justified(|ui| {
                ui.label(fonts::rich_regular(
                    "No lyrics found for this track",
                    14.0,
                    if on_dark_stage {
                        Color32::from_gray(170)
                    } else {
                        tokens.text_muted
                    },
                ));
            });
        }
        Some(Err(err)) => {
            ui.centered_and_justified(|ui| {
                ui.label(fonts::rich_regular(err, 13.5, tokens.danger));
            });
        }
        Some(Ok(Some(lyrics))) => {
            let (playhead_ms, _, _) = state.playback_progress();
            draw_loaded_lyrics(
                ui,
                &track_key,
                lyrics,
                playhead_ms,
                karaoke,
                lyrics_cfg,
                tokens,
                compact,
                on_dark_stage,
                reqs,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_loaded_lyrics(
    ui: &mut Ui,
    track_key: &str,
    lyrics: &Lyrics,
    playhead_ms: u32,
    karaoke: &mut KaraokeState,
    cfg: &LyricsThemeConfig,
    tokens: &ThemeTokens,
    compact: bool,
    on_dark_stage: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let fg_bright = if on_dark_stage {
        Color32::from_rgb(248, 248, 250)
    } else {
        tokens.text
    };
    let fg_dim = if on_dark_stage {
        Color32::from_rgba_unmultiplied(240, 240, 245, 115)
    } else {
        Color32::from_rgba_unmultiplied(
            tokens.text_muted.r(),
            tokens.text_muted.g(),
            tokens.text_muted.b(),
            135,
        )
    };
    let fg_past = if on_dark_stage {
        Color32::from_rgba_unmultiplied(220, 222, 230, 68)
    } else {
        Color32::from_rgba_unmultiplied(
            tokens.text_faint.r(),
            tokens.text_faint.g(),
            tokens.text_faint.b(),
            115,
        )
    };

    let adjusted_ms = (playhead_ms as i64 + i64::from(lyrics.offset_ms)).max(0) as u32;
    let active_idx = lyrics.active_line_at(playhead_ms);
    let line_changed = active_idx != karaoke.last_active_line;
    if line_changed {
        karaoke.last_active_line = active_idx;
    }

    let base_font_size = if compact {
        15.5
    } else {
        cfg.font_size.clamp(20.0, 36.0)
    };
    let active_scale = if compact {
        1.05
    } else {
        cfg.active_scale.clamp(1.0, 1.18)
    };

    let footer_h = 34.0;
    let scroll_h = (ui.available_height() - footer_h - 8.0).max(80.0);
    let scroll_rect =
        egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), scroll_h));
    ui.allocate_space(vec2(ui.available_width(), scroll_h));

    let mut scroll_ui = ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
    let scroll_resp = ScrollArea::vertical()
        .id_salt(("karaoke_scroll", compact, track_key))
        .auto_shrink([false, false])
        .show(&mut scroll_ui, |ui| {
            let max_w = ui.available_width();
            ui.add_space(if compact { 12.0 } else { 36.0 });

            let auto_scroll = karaoke
                .manual_scroll_until
                .is_none_or(|until| until <= Instant::now());

            for (idx, line) in lyrics.lines.iter().enumerate() {
                let is_active = active_idx == Some(idx);
                let is_past = active_idx.is_some_and(|a| idx < a);
                let timed = lyrics.sync_kind != SyncKind::Unsynced;

                let font_size = if is_active {
                    base_font_size * active_scale
                } else {
                    base_font_size
                };

                let resp = draw_lyric_line(
                    ui,
                    line,
                    adjusted_ms,
                    is_active,
                    is_past,
                    timed,
                    !compact && cfg.centered,
                    font_size,
                    max_w,
                    fg_bright,
                    fg_dim,
                    fg_past,
                );

                if timed && resp.clicked() {
                    karaoke.manual_scroll_until = None;
                    reqs.push(UiRequest::Seek(line.start_ms));
                }

                if is_active && line_changed && auto_scroll {
                    resp.scroll_to_me(Some(Align::Center));
                }

                ui.add_space(if compact { 10.0 } else { 16.0 });
            }

            ui.add_space(if compact { 24.0 } else { 120.0 });
        });

    // Pause auto-scroll briefly when the user scrolls manually.
    let area_rect = scroll_resp.inner_rect;
    let pointer_in = ui.rect_contains_pointer(area_rect);
    let scrolled = pointer_in && ui.input(|i| i.smooth_scroll_delta.y.abs() > 1.0);
    if scrolled {
        karaoke.manual_scroll_until = Some(Instant::now() + Duration::from_secs(5));
    }

    // Quiet bottom footer bar with provider badge, timing offset nudge, and sync resume.
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let meta_col = if on_dark_stage {
            Color32::from_rgba_unmultiplied(230, 232, 240, 145)
        } else {
            tokens.text_faint
        };
        let badge = format!("{} · {}", lyrics.provider.label(), lyrics.sync_kind.label());
        ui.label(fonts::rich_regular(badge, 11.5, meta_col));

        if lyrics.sync_kind != SyncKind::Unsynced {
            ui.add_space(6.0);
            if small_chip(ui, "-100ms", on_dark_stage, tokens).clicked() {
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: lyrics.offset_ms.saturating_sub(100),
                });
            }
            let off_label = if lyrics.offset_ms == 0 {
                "0ms".to_owned()
            } else if lyrics.offset_ms > 0 {
                format!("+{}ms", lyrics.offset_ms)
            } else {
                format!("{}ms", lyrics.offset_ms)
            };
            ui.label(fonts::rich_mono(off_label, 11.5, meta_col));
            if small_chip(ui, "+100ms", on_dark_stage, tokens).clicked() {
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: lyrics.offset_ms.saturating_add(100),
                });
            }
            if lyrics.offset_ms != 0 && small_chip(ui, "Reset", on_dark_stage, tokens).clicked() {
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: 0,
                });
            }
        }

        if karaoke
            .manual_scroll_until
            .is_some_and(|until| until > Instant::now())
            && small_chip(ui, "Sync", on_dark_stage, tokens).clicked()
        {
            karaoke.manual_scroll_until = None;
            karaoke.last_active_line = None;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_lyric_line(
    ui: &mut Ui,
    line: &LyricLine,
    adjusted_ms: u32,
    is_active: bool,
    is_past: bool,
    timed: bool,
    centered: bool,
    font_size: f32,
    max_w: f32,
    fg_bright: Color32,
    fg_dim: Color32,
    fg_past: Color32,
) -> egui::Response {
    let duet_right = !centered && line.agent.as_deref() == Some("v2");
    let wrap_w = (max_w - 20.0).max(80.0);

    // Word/syllable progressive sweep with subtle active lift.
    if is_active && !line.words.is_empty() {
        let font = fonts::bold(font_size);
        let bg_font = fonts::semibold((font_size * 0.82).max(13.0));
        let line_h = font_size * 1.28;

        struct LaidWord {
            galley: std::sync::Arc<egui::Galley>,
            text: String,
            x: f32,
            row: usize,
            progress: f32,
            is_bg: bool,
        }

        let mut rows_w: Vec<f32> = vec![0.0];
        let mut laid = Vec::with_capacity(line.words.len());
        let mut cur_x = 0.0_f32;
        let mut cur_row = 0_usize;

        for word in &line.words {
            let w_font = if word.is_background {
                bg_font.clone()
            } else {
                font.clone()
            };
            let galley = ui
                .painter()
                .layout_no_wrap(word.text.clone(), w_font, fg_bright);
            let w = galley.size().x;
            if cur_x > 0.0 && cur_x + w > wrap_w {
                cur_row += 1;
                cur_x = 0.0;
                rows_w.push(0.0);
            }
            let dur = word.end_ms.saturating_sub(word.start_ms).max(1) as f32;
            let progress = ((adjusted_ms as f32 - word.start_ms as f32) / dur).clamp(0.0, 1.0);
            laid.push(LaidWord {
                galley,
                text: word.text.clone(),
                x: cur_x,
                row: cur_row,
                progress,
                is_bg: word.is_background,
            });
            cur_x += w;
            rows_w[cur_row] = cur_x;
        }

        let total_h = (rows_w.len() as f32) * line_h + 6.0;
        let (rect, resp) = ui.allocate_exact_size(
            vec2(max_w, total_h),
            if timed { Sense::click() } else { Sense::hover() },
        );

        if ui.is_rect_visible(rect) {
            for lw in laid {
                let row_w = rows_w[lw.row];
                let row_x_offset = if centered {
                    (rect.width() - row_w) * 0.5
                } else if duet_right {
                    (rect.width() - row_w - 8.0).max(0.0)
                } else {
                    4.0
                };
                let dy = if lw.progress > 0.0 && lw.progress < 1.0 {
                    -(lw.progress * PI).sin() * 1.5
                } else {
                    0.0
                };
                let pos = pos2(
                    rect.left() + row_x_offset + lw.x,
                    rect.top() + (lw.row as f32) * line_h + dy,
                );
                let size = lw.galley.size();

                let dim_color = if lw.is_bg {
                    Color32::from_rgba_unmultiplied(fg_dim.r(), fg_dim.g(), fg_dim.b(), 90)
                } else {
                    fg_dim
                };
                let dim_galley = ui.painter().layout_no_wrap(
                    lw.text,
                    if lw.is_bg { bg_font.clone() } else { font.clone() },
                    dim_color,
                );
                ui.painter().galley(pos, dim_galley, dim_color);

                if lw.progress > 0.001 {
                    let lit_w = size.x * lw.progress;
                    let clip = egui::Rect::from_min_size(
                        pos2(pos.x - 1.0, pos.y - 3.0),
                        vec2(lit_w + 2.0, size.y + 6.0),
                    );
                    let lit_color = if lw.is_bg {
                        Color32::from_rgba_unmultiplied(
                            fg_bright.r(),
                            fg_bright.g(),
                            fg_bright.b(),
                            210,
                        )
                    } else {
                        fg_bright
                    };
                    let mut clipped = ui.painter().clone();
                    clipped.set_clip_rect(ui.painter().clip_rect().intersect(clip));
                    clipped.galley(pos, lw.galley, lit_color);
                }
            }
        }
        if timed && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        return resp;
    }

    let color = if !timed || is_active {
        fg_bright
    } else if is_past {
        fg_past
    } else {
        fg_dim
    };

    let font = if is_active {
        fonts::bold(font_size)
    } else {
        fonts::semibold(font_size)
    };
    let galley = ui.painter().layout(line.text.clone(), font, color, wrap_w);
    let size = galley.size();
    let pad_y = 6.0;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(max_w, size.y + pad_y * 2.0),
        if timed { Sense::click() } else { Sense::hover() },
    );

    if ui.is_rect_visible(rect) {
        if timed && resp.hovered() && !is_active {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            );
        }

        let x = if centered {
            rect.center().x - size.x * 0.5
        } else if duet_right {
            (rect.right() - size.x - 8.0).max(rect.left() + 4.0)
        } else {
            rect.left() + 6.0
        };
        ui.painter()
            .galley(pos2(x, rect.top() + pad_y), galley, color);
    }
    if timed && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn small_chip(
    ui: &mut Ui,
    label: &str,
    on_dark_stage: bool,
    tokens: &ThemeTokens,
) -> egui::Response {
    let text_col = if on_dark_stage {
        Color32::from_rgba_unmultiplied(245, 245, 248, 210)
    } else {
        tokens.text_muted
    };
    let bg = if on_dark_stage {
        Color32::from_rgba_unmultiplied(255, 255, 255, 16)
    } else {
        tokens.surface
    };
    let resp = ui.add(
        egui::Button::new(egui::RichText::new(label).font(fonts::mono(11.0)).color(text_col))
            .fill(bg)
            .stroke(Stroke::new(1.0, tokens.border))
            .corner_radius(CornerRadius::same(6)),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
