//! Synced word/syllable & line karaoke lyrics view driven by `preset::LyricStyle`,
//! preserving Better Lyrics word-level sweep, duet `v2` alignment, and timing offset nudge.

use std::f32::consts::PI;
use std::time::{Duration, Instant};

use egui::{Align, Color32, CornerRadius, ScrollArea, Sense, Ui, pos2, vec2};
use spite_core::{LyricLine, Lyrics, SyncKind};

use crate::bridge::UiRequest;
use crate::fonts;
use crate::preset::{self, AgentAlign, LyricStyle};
use crate::state::UiState;
use crate::theme;
use crate::views::widgets;

#[derive(Clone, PartialEq, Eq)]
struct GalleyCacheKey {
    font_size_bits: u32,
    wrap_w_bits: u32,
    weight_key: u8,
    on_dark_stage: bool,
}

pub struct KaraokeState {
    pub last_track_key: String,
    pub last_active_line: Option<usize>,
    last_compact: bool,
    pub manual_scroll_until: Option<Instant>,
    pub show_romanized: bool,
    galley_key: Option<GalleyCacheKey>,
    line_galleys: std::collections::HashMap<usize, std::sync::Arc<egui::Galley>>,
}

impl Default for KaraokeState {
    fn default() -> Self {
        Self {
            last_track_key: String::new(),
            last_active_line: None,
            last_compact: false,
            manual_scroll_until: None,
            show_romanized: true,
            galley_key: None,
            line_galleys: std::collections::HashMap::new(),
        }
    }
}

impl KaraokeState {
    pub fn reset_for_track(&mut self, track_key: &str) {
        if self.last_track_key != track_key {
            self.last_track_key = track_key.to_owned();
            self.last_active_line = None;
            self.manual_scroll_until = None;
            self.galley_key = None;
            self.line_galleys.clear();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    karaoke: &mut KaraokeState,
    style: &LyricStyle,
    accent: Color32,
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
                    theme::text_dim()
                },
            ));
        });
        return;
    };

    let track_key = track.uri.clone();
    let track_title = track.name.clone();
    let track_artist = track.artist_line();
    let track_album = track.album_name.clone();
    let track_duration_ms = track.duration_ms;
    karaoke.reset_for_track(&track_key);

    let (playhead_ms, _, _) = state.playback_progress();
    let loading = state.loading_lyrics.contains(&track_key);
    let mut new_offset: Option<i32> = None;
    let mut retry_lyrics = false;

    match state.lyrics_cache.get(&track_key) {
        None if loading => {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    let r = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover()).0;
                    widgets::paint_loader(ui, r.center(), 10.0, accent);
                    ui.add_space(8.0);
                    ui.label(fonts::rich_regular(
                        "Fetching lyrics",
                        13.5,
                        if on_dark_stage {
                            Color32::from_gray(195)
                        } else {
                            theme::text_dim()
                        },
                    ));
                });
            });
        }
        None | Some(Ok(None)) => {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(fonts::rich_regular(
                        "No lyrics found for this track",
                        14.0,
                        if on_dark_stage {
                            Color32::from_gray(170)
                        } else {
                            theme::text_dim()
                        },
                    ));
                    ui.add_space(10.0);
                    if widgets::secondary_btn(ui, "Retry").clicked() {
                        retry_lyrics = true;
                    }
                });
            });
        }
        Some(Err(err)) => {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.label(fonts::rich_regular(
                        err,
                        13.5,
                        Color32::from_rgb(240, 100, 100),
                    ));
                    ui.add_space(10.0);
                    if widgets::secondary_btn(ui, "Retry").clicked() {
                        retry_lyrics = true;
                    }
                });
            });
        }
        Some(Ok(Some(lyrics))) => {
            new_offset = draw_loaded_lyrics(
                ui,
                &track_key,
                lyrics,
                playhead_ms,
                karaoke,
                style,
                accent,
                compact,
                on_dark_stage,
                reqs,
            );
        }
    }

    if retry_lyrics && !track_key.is_empty() && !track_title.trim().is_empty() {
        state.lyrics_cache.remove(&track_key);
        state.loading_lyrics.insert(track_key.clone());
        reqs.push(UiRequest::FetchLyrics(spite_core::TrackQuery {
            track_key,
            title: track_title,
            artist: track_artist,
            album: track_album,
            duration_ms: track_duration_ms,
        }));
    } else if let Some(off) = new_offset {
        if let Some(Ok(Some(lyrics))) = state.lyrics_cache.get_mut(&track_key) {
            lyrics.offset_ms = off;
        }
        karaoke.last_active_line = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_loaded_lyrics(
    ui: &mut Ui,
    track_key: &str,
    lyrics: &Lyrics,
    playhead_ms: u32,
    karaoke: &mut KaraokeState,
    style: &LyricStyle,
    accent: Color32,
    compact: bool,
    on_dark_stage: bool,
    reqs: &mut Vec<UiRequest>,
) -> Option<i32> {
    let mut updated_offset: Option<i32> = None;
    let sung = if on_dark_stage {
        preset::paint(&style.sung_color, accent)
    } else {
        theme::text()
    };
    let dim_a = style.dim_alpha.clamp(0.18, 0.72);
    let past_a = style
        .past_dim_alpha
        .unwrap_or(dim_a * 0.65)
        .clamp(0.12, 0.65);

    let fg_bright = sung;
    let fg_dim = if on_dark_stage {
        Color32::from_rgba_unmultiplied(242, 242, 246, (dim_a * 255.0) as u8)
    } else {
        theme::with_alpha(theme::text_dim(), (dim_a + 0.25).min(0.85))
    };
    let fg_past = if on_dark_stage {
        let pcol = if !style.past_color.is_empty() {
            preset::paint(&style.past_color, accent)
        } else {
            Color32::from_rgb(225, 227, 235)
        };
        theme::with_alpha(pcol, past_a)
    } else {
        theme::with_alpha(theme::text_faint(), (past_a + 0.25).min(0.75))
    };

    let adjusted_ms = (playhead_ms as i64 + i64::from(lyrics.offset_ms)).max(0) as u32;
    let active_idx = lyrics.active_line_at(playhead_ms);
    let resume = karaoke
        .manual_scroll_until
        .is_some_and(|until| until <= Instant::now());
    if resume || compact != karaoke.last_compact {
        karaoke.manual_scroll_until = None;
        karaoke.last_active_line = None;
        karaoke.last_compact = compact;
    }
    let line_changed = active_idx != karaoke.last_active_line;
    if line_changed {
        karaoke.last_active_line = active_idx;
    }

    let avail_w = ui.available_width().max(180.0);
    let base_font_size = if compact {
        15.5
    } else {
        style.font_px(avail_w).clamp(20.0, 38.0)
    };
    let active_scale = if compact {
        1.05
    } else {
        (style.active_scale / style.rest_scale.max(0.75)).clamp(1.0, 1.16)
    };
    let centered = !compact && matches!(style.agent_align, AgentAlign::Same);

    let footer_h = if compact { 52.0 } else { 34.0 };
    let scroll_h = (ui.available_height() - footer_h - 8.0).max(80.0);
    let scroll_rect = egui::Rect::from_min_size(ui.cursor().min, vec2(avail_w, scroll_h));
    ui.allocate_space(vec2(avail_w, scroll_h));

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
                    karaoke,
                    idx,
                    line,
                    adjusted_ms,
                    lyrics.lines.get(idx + 1).map(|next| next.start_ms),
                    is_active,
                    is_past,
                    timed,
                    centered,
                    font_size,
                    max_w,
                    on_dark_stage,
                    style,
                    fg_bright,
                    fg_dim,
                    fg_past,
                );

                if timed && resp.clicked() {
                    karaoke.manual_scroll_until = None;
                    let seek_ms =
                        (i64::from(line.start_ms) - i64::from(lyrics.offset_ms)).max(0) as u32;
                    reqs.push(UiRequest::Seek(seek_ms));
                }

                if is_active && line_changed && auto_scroll {
                    resp.scroll_to_me(Some(Align::Center));
                }

                if karaoke.show_romanized
                    && let Some(sub) = line.romanized.as_deref().or(line.translation.as_deref())
                {
                    let sub_col = if is_active {
                        if on_dark_stage {
                            Color32::from_rgba_unmultiplied(238, 240, 248, 200)
                        } else {
                            theme::text_dim()
                        }
                    } else if on_dark_stage {
                        Color32::from_rgba_unmultiplied(220, 224, 236, 110)
                    } else {
                        theme::text_faint()
                    };
                    let sub_px = (font_size * 0.56).clamp(11.5, 16.5);
                    if centered {
                        ui.with_layout(egui::Layout::top_down(Align::Center), |ui| {
                            ui.label(fonts::rich_regular(sub, sub_px, sub_col));
                        });
                    } else {
                        ui.label(fonts::rich_regular(sub, sub_px, sub_col));
                    }
                }

                let gap = if compact {
                    10.0
                } else {
                    (style.line_padding_rem * style.rem * 0.75).clamp(12.0, 26.0)
                };
                ui.add_space(gap);
            }

            ui.add_space(if compact { 24.0 } else { 120.0 });
        });

    let area_rect = scroll_resp.inner_rect;
    let pointer_in = ui.rect_contains_pointer(area_rect);
    let scrolled = pointer_in && ui.input(|i| i.smooth_scroll_delta.y.abs() > 1.0);
    if scrolled {
        karaoke.manual_scroll_until = Some(Instant::now() + Duration::from_secs(5));
    }

    // Quiet footer with provider, sync kind, offset nudge, and sync resume
    ui.add_space(4.0);
    widgets::row_wrapped_centered(ui, 24.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let meta_col = if on_dark_stage {
            Color32::from_rgba_unmultiplied(230, 232, 240, 145)
        } else {
            theme::text_faint()
        };
        let badge = format!("{} · {}", lyrics.provider.label(), lyrics.sync_kind.label());
        let badge = ui.label(fonts::rich_regular(badge, 11.5, meta_col));
        if lyrics.sync_kind == SyncKind::Line {
            badge.on_hover_text("Word highlighting is estimated from line timestamps.");
        }

        if lyrics.sync_kind != SyncKind::Unsynced {
            if small_chip(ui, "-100ms", on_dark_stage).clicked() {
                let off = lyrics.offset_ms.saturating_sub(100);
                updated_offset = Some(off);
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: off,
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
            if small_chip(ui, "+100ms", on_dark_stage).clicked() {
                let off = lyrics.offset_ms.saturating_add(100);
                updated_offset = Some(off);
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: off,
                });
            }
            if lyrics.offset_ms != 0 && small_chip(ui, "Reset", on_dark_stage).clicked() {
                updated_offset = Some(0);
                reqs.push(UiRequest::SaveLyricsOffset {
                    track_key: track_key.to_owned(),
                    offset_ms: 0,
                });
            }
        }

        let has_romanized = lyrics
            .lines
            .iter()
            .any(|l| l.romanized.is_some() || l.translation.is_some());
        if has_romanized {
            let rom_lbl = if karaoke.show_romanized {
                "Romaji: On"
            } else {
                "Romaji: Off"
            };
            if small_chip(ui, rom_lbl, on_dark_stage).clicked() {
                karaoke.show_romanized = !karaoke.show_romanized;
            }
        }

        if karaoke
            .manual_scroll_until
            .is_some_and(|until| until > Instant::now())
            && small_chip(ui, "Sync", on_dark_stage).clicked()
        {
            karaoke.manual_scroll_until = None;
            karaoke.last_active_line = None;
        }
    });
    updated_offset
}

#[allow(clippy::too_many_arguments)]
fn draw_lyric_line(
    ui: &mut Ui,
    karaoke: &mut KaraokeState,
    line_idx: usize,
    line: &LyricLine,
    adjusted_ms: u32,
    next_start: Option<u32>,
    is_active: bool,
    is_past: bool,
    timed: bool,
    centered: bool,
    font_size: f32,
    max_w: f32,
    on_dark_stage: bool,
    style: &LyricStyle,
    fg_bright: Color32,
    fg_dim: Color32,
    fg_past: Color32,
) -> egui::Response {
    let duet_right = !centered && line.agent.as_deref() == Some("v2");
    let wrap_w = (max_w - 20.0).max(80.0);

    // Word/syllable progressive sweep with active lift
    if is_active && !line.words.is_empty() {
        let font = fonts::lyric_font(&style.font, style.weight, font_size);
        let bg_font = fonts::lyric_font(
            &style.font,
            style.background_weight,
            (font_size * 0.82).max(13.0),
        );
        let line_h = font_size * style.line_height.clamp(1.12, 1.42);

        struct LaidWord {
            galley: std::sync::Arc<egui::Galley>,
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
            if timed {
                Sense::click()
            } else {
                Sense::hover()
            },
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
                let lift_px = style.word_bounce.map_or(1.5, |b| b.lift.clamp(1.0, 4.0));
                let dy = if lw.progress > 0.0 && lw.progress < 1.0 {
                    -(lw.progress * PI).sin() * lift_px
                } else {
                    0.0
                };
                let pos = pos2(
                    rect.left() + row_x_offset + lw.x,
                    rect.top() + (lw.row as f32) * line_h + dy,
                );
                let size = lw.galley.size();

                let dim_color = if lw.is_bg {
                    theme::with_alpha(fg_dim, style.background_alpha * 0.45)
                } else {
                    fg_dim
                };
                // Reuse the shaped galley instead of running text layout a second time per word.
                ui.painter()
                    .galley_with_override_text_color(pos, lw.galley.clone(), dim_color);

                if lw.progress > 0.001 {
                    let lit_w = size.x * lw.progress;
                    let clip = egui::Rect::from_min_size(
                        pos2(pos.x - 1.0, pos.y - 3.0),
                        vec2(lit_w + 2.0, size.y + 6.0),
                    );
                    let lit_color = if lw.is_bg {
                        theme::with_alpha(fg_bright, style.background_alpha)
                    } else {
                        fg_bright
                    };
                    let mut clipped = ui.painter().clone();
                    clipped.set_clip_rect(ui.painter().clip_rect().intersect(clip));
                    clipped.galley_with_override_text_color(pos, lw.galley, lit_color);
                }
            }
        }
        if timed && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        return resp;
    }

    let color = if !timed {
        fg_bright
    } else if is_past {
        fg_past
    } else {
        fg_dim
    };

    let galley = if !is_active {
        let key = GalleyCacheKey {
            font_size_bits: font_size.to_bits(),
            wrap_w_bits: wrap_w.to_bits(),
            weight_key: style.weight as u8,
            on_dark_stage,
        };
        if karaoke.galley_key.as_ref() != Some(&key) {
            karaoke.galley_key = Some(key);
            karaoke.line_galleys.clear();
        }
        if let Some(cached) = karaoke.line_galleys.get(&line_idx) {
            cached.clone()
        } else {
            let font = fonts::lyric_font(&style.font, style.weight, font_size);
            let built = ui
                .painter()
                .layout(line.text.clone(), font, Color32::WHITE, wrap_w);
            karaoke.line_galleys.insert(line_idx, built.clone());
            built
        }
    } else {
        let font = fonts::lyric_font(&style.font, style.weight, font_size);
        ui.painter().layout(line.text.clone(), font, color, wrap_w)
    };
    let size = galley.size();
    let pad_y = 6.0;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(max_w, size.y + pad_y * 2.0),
        if timed {
            Sense::click()
        } else {
            Sense::hover()
        },
    );

    if ui.is_rect_visible(rect) {
        if timed && resp.hovered() && !is_active {
            let hover_fill = if on_dark_stage {
                Color32::from_rgba_unmultiplied(255, 255, 255, 16)
            } else {
                theme::glass(0.08)
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), hover_fill);
        }
        let x = if centered {
            rect.left() + (rect.width() - size.x) * 0.5
        } else if duet_right {
            (rect.right() - size.x - 8.0).max(rect.left() + 4.0)
        } else {
            rect.left() + 4.0
        };
        let origin = pos2(x, rect.top() + pad_y);
        ui.painter()
            .galley_with_override_text_color(origin, galley.clone(), color);
        if is_active && timed {
            let progress = estimated_progress(line, next_start, adjusted_ms);
            for region in sweep_regions(&galley, progress) {
                ui.painter()
                    .with_clip_rect(region.translate(origin.to_vec2()))
                    .galley_with_override_text_color(origin, galley.clone(), fg_bright);
            }
        }
    }

    if timed && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

// Line-only LRC has no word clock. Use the playback position directly so
// pauses, seeks and manual offsets never drift. Cap long instrumental breaks.
fn estimated_progress(line: &LyricLine, next_start: Option<u32>, now: u32) -> f32 {
    let end = next_start
        .filter(|&ms| ms > line.start_ms)
        .map_or(line.end_ms, |next| next.min(line.end_ms));
    let words = line.text.split_whitespace().count() as u32;
    let chars = line.text.chars().count() as u32;
    let cap = words
        .saturating_mul(850)
        .max(chars.saturating_mul(145))
        .clamp(3000, 15000);
    let duration = end.saturating_sub(line.start_ms).clamp(1, cap);
    (now.saturating_sub(line.start_ms) as f32 / duration as f32).min(1.0)
}

/// Reuse the shaped galley so highlighting never changes line breaks or spacing.
/// Allow a beat per word, with extra time for longer words. Only one word
/// is partially filled at a time, even when a line wraps onto multiple rows.
fn sweep_regions(galley: &egui::Galley, progress: f32) -> Vec<egui::Rect> {
    let weight = |word: &[egui::epaint::text::Glyph]| 2.0 + word.len() as f32;
    let words = |g: &egui::epaint::text::Glyph| g.chr.is_whitespace();
    let total: f32 = galley
        .rows
        .iter()
        .flat_map(|row| row.glyphs.split(words))
        .filter(|word| !word.is_empty())
        .map(weight)
        .sum();
    let mut remaining = progress * total;
    let mut regions = Vec::new();
    for row in &galley.rows {
        let mut right = None;
        for word in row.glyphs.split(words).filter(|word| !word.is_empty()) {
            if remaining <= 0.0 {
                break;
            }
            let from = word[0].pos.x;
            let last = &word[word.len() - 1];
            let to = last.pos.x + last.advance_width;
            let fraction = (remaining / weight(word)).min(1.0);
            right = Some(row.pos.x + egui::lerp(from..=to, fraction));
            remaining -= weight(word);
        }
        if let Some(x) = right {
            let mut clip = row.rect().expand2(vec2(2.0, 0.0));
            if remaining <= 0.0 && progress < 1.0 {
                clip.max.x = x;
            }
            regions.push(clip);
        }
        if remaining <= 0.0 {
            break;
        }
    }
    regions
}

fn small_chip(ui: &mut Ui, label: &str, on_dark_stage: bool) -> egui::Response {
    let fg = if on_dark_stage {
        Color32::from_gray(225)
    } else {
        theme::text_dim()
    };
    let fill = if on_dark_stage {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    } else {
        theme::glass(0.09)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(11.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            if resp.hovered() {
                if on_dark_stage {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 38)
                } else {
                    theme::glass(0.16)
                }
            } else {
                fill
            },
        );
        fonts::paint_centered(ui.painter(), rect.center(), galley, fg);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimated_word_clock_tracks_seeks_and_limits_long_gaps() {
        let mut line = LyricLine {
            start_ms: 1000,
            end_ms: 25000,
            text: "One two".into(),
            words: vec![],
            agent: None,
            romanized: None,
            translation: None,
        };
        assert_eq!(estimated_progress(&line, None, 900), 0.0);
        assert_eq!(estimated_progress(&line, Some(3000), 2000), 0.5);
        assert_eq!(estimated_progress(&line, None, 4000), 1.0);
        assert_eq!(estimated_progress(&line, Some(3000), 1500), 0.25);
        line.end_ms = 1000;
        assert_eq!(estimated_progress(&line, None, 1001), 1.0);
    }

    #[test]
    fn sweep_lights_only_sung_words_and_wraps_sequentially() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            let g =
                ui.painter()
                    .layout_no_wrap("one two".into(), fonts::mono(16.0), Color32::WHITE);
            assert!(sweep_regions(&g, 0.0).is_empty());
            let boundary = sweep_regions(&g, 0.5)[0].right();
            assert!(boundary < g.rows[0].glyphs[4].pos.x && boundary > 0.0);
            assert!(sweep_regions(&g, 0.25)[0].right() < boundary);
            assert!(sweep_regions(&g, 0.75)[0].right() > boundary);
            let wrapped = ui.painter().layout(
                "one two".into(),
                fonts::mono(16.0),
                Color32::WHITE,
                g.size().x * 0.7,
            );
            assert_eq!(wrapped.rows.len(), 2);
            assert_eq!(sweep_regions(&wrapped, 0.25).len(), 1);
            assert_eq!(sweep_regions(&wrapped, 0.75).len(), 2);
            assert!(sweep_regions(&wrapped, 1.0)[1].right() >= wrapped.rows[1].rect().right());
        })
        .textures_delta
        .clear();
    }
}
