//! Local Listening Stats & "Wrapped" dashboard built from SQLite `play_history`.

use egui::{Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};
use spite_core::{ListeningStats, PlaybackStatus, StatsRange};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, UiState};
use crate::theme;

use super::{home, widgets};

const DAY_LABELS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 36.0, |ui| {
        ui.label(fonts::rich_bold("Listening Stats", 26.0, theme::text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::secondary_btn(ui, "Refresh").clicked() {
                state.loading_stats = true;
                reqs.push(UiRequest::LoadListeningStats(state.stats_range));
            }
            if widgets::secondary_btn(
                ui,
                if state.history_import_open {
                    "Hide Import"
                } else {
                    "Import Spotify History"
                },
            )
            .clicked()
            {
                state.history_import_open = !state.history_import_open;
            }
            if let Some(ref stats) = state.listening_stats
                && stats.total_plays > 0
                && widgets::primary_btn(ui, "Export PNG Card", accent).clicked()
            {
                reqs.push(UiRequest::ExportStatsPng {
                    stats: Box::new(stats.clone()),
                    range: state.stats_range,
                    accent: [accent.r(), accent.g(), accent.b()],
                });
                state.set_toast("Exporting stats card…");
            }
        });
    });

    // Support drag-and-drop of Spotify Extended Streaming History .zip / .json onto Stats.
    let dropped_history: Option<String> = ui.ctx().input(|i| {
        i.raw.dropped_files.iter().find_map(|f| {
            let p = f.path();
            let ext = p.extension()?.to_str()?;
            if ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("json") {
                Some(p.display().to_string())
            } else {
                None
            }
        })
    });
    if let Some(dropped_path) = dropped_history {
        state.history_import_path = dropped_path.clone();
        state.loading_stats = true;
        reqs.push(UiRequest::ImportSpotifyHistory(dropped_path));
    }

    if state.history_import_open {
        ui.add_space(10.0);
        Frame::NONE
            .fill(theme::glass(0.05))
            .stroke(Stroke::new(1.0, theme::glass(0.09)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.label(fonts::rich_semibold(
                    "Import Spotify Extended Streaming History",
                    14.5,
                    theme::text(),
                ));
                ui.add_space(4.0);
                ui.label(fonts::rich_regular(
                    "Paste a path or drag-and-drop your Spotify .zip archive, Streaming_History_Audio_*.json file, or folder. Active mixes stay recency-gated so old history enriches Stats & Repeat Rewind without polluting current mixes.",
                    12.0,
                    theme::text_dim(),
                ));
                ui.add_space(8.0);
                widgets::row_wrapped_centered(ui, 34.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    widgets::text_input(
                        ui,
                        &mut state.history_import_path,
                        380.0,
                        r"C:\Users\...\my_spotify_data.zip",
                    );
                    if widgets::primary_btn(ui, "Import", accent).clicked()
                        && !state.history_import_path.trim().is_empty()
                    {
                        state.loading_stats = true;
                        reqs.push(UiRequest::ImportSpotifyHistory(
                            state.history_import_path.clone(),
                        ));
                    }
                });
            });
    }
    ui.add_space(10.0);

    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for range in [
            StatsRange::Days7,
            StatsRange::Days30,
            StatsRange::Year,
            StatsRange::AllTime,
        ] {
            if widgets::chip(ui, range.label(), state.stats_range == range, accent).clicked()
                && state.stats_range != range
            {
                state.stats_range = range;
                state.loading_stats = true;
                reqs.push(UiRequest::LoadListeningStats(range));
            }
        }
    });
    ui.add_space(16.0);

    if state.loading_stats && state.listening_stats.is_none() {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Computing listening stats…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    let Some(stats) = state.listening_stats.clone() else {
        home::empty_panel(
            ui,
            "No listening stats loaded yet. Click Refresh to load from your local play history.",
        );
        return;
    };

    if stats.total_plays == 0 {
        home::empty_panel(
            ui,
            "No plays recorded in this timeframe yet. Play some Spotify or Local tracks to build your Listening Stats.",
        );
        return;
    }

    draw_kpi_cards(ui, &stats, accent);
    ui.add_space(18.0);
    draw_heatmap(ui, &stats, accent);
    ui.add_space(20.0);

    let wide = ui.available_width() >= 760.0;
    if wide {
        let gap = 18.0;
        let left_w = ((ui.available_width() - gap) * 0.56).max(320.0);
        let right_w = (ui.available_width() - gap - left_w).max(240.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(left_w);
                draw_top_tracks(ui, &stats, state, covers, accent, reqs);
            });
            ui.vertical(|ui| {
                ui.set_width(right_w);
                draw_ranked_list(ui, "Top Artists", &stats.top_artists, accent);
                ui.add_space(18.0);
                draw_ranked_list(ui, "Top Albums", &stats.top_albums, accent);
            });
        });
    } else {
        draw_top_tracks(ui, &stats, state, covers, accent, reqs);
        ui.add_space(18.0);
        draw_ranked_list(ui, "Top Artists", &stats.top_artists, accent);
        ui.add_space(18.0);
        draw_ranked_list(ui, "Top Albums", &stats.top_albums, accent);
    }
}

fn draw_kpi_cards(ui: &mut Ui, stats: &ListeningStats, accent: Color32) {
    let total_mins = stats.total_ms / 60_000;
    let time_str = if total_mins >= 60 {
        format!("{}h {}m", total_mins / 60, total_mins % 60)
    } else {
        format!("{total_mins} min")
    };
    let cards = [
        (
            "Total Plays",
            stats.total_plays.to_string(),
            format!(
                "{} Spotify · {} Local",
                stats.spotify_plays, stats.local_plays
            ),
        ),
        (
            "Listening Time",
            time_str,
            format!(
                "~{} min / play",
                (total_mins / stats.total_plays.max(1)).max(1)
            ),
        ),
        (
            "Unique Tracks",
            stats.unique_tracks.to_string(),
            format!("{} unique artists", stats.unique_artists),
        ),
        (
            "Peak Hour (UTC)",
            peak_hour_label(&stats.hourly_counts),
            "Most active hour of day".to_owned(),
        ),
    ];

    let gap = 12.0;
    let avail = ui.available_width();
    let cols = if avail >= 720.0 {
        4
    } else if avail >= 420.0 {
        2
    } else {
        1
    };
    let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(140.0);

    for chunk in cards.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (title, value, sub) in chunk {
                Frame::NONE
                    .fill(theme::glass(0.055))
                    .stroke(Stroke::new(1.0, theme::glass(0.10)))
                    .corner_radius(CornerRadius::same(theme::panel_radius()))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(card_w - 30.0);
                        ui.label(fonts::rich_semibold(*title, 12.0, theme::text_dim()));
                        ui.add_space(4.0);
                        ui.label(fonts::rich_bold(value, 24.0, accent));
                        ui.add_space(2.0);
                        ui.label(fonts::rich_regular(sub, 11.5, theme::text_faint()));
                    });
            }
        });
        ui.add_space(gap);
    }
}

fn peak_hour_label(hourly: &[u32; 24]) -> String {
    let (best_h, best_c) = hourly
        .iter()
        .enumerate()
        .max_by_key(|&(_, &c)| c)
        .map(|(h, &c)| (h, c))
        .unwrap_or((0, 0));
    if best_c == 0 {
        "—".to_owned()
    } else {
        format!("{best_h:02}:00 ({best_c})")
    }
}

fn draw_heatmap(ui: &mut Ui, stats: &ListeningStats, accent: Color32) {
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.09)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(fonts::rich_semibold(
                "Listening Activity (Day × Hour UTC)",
                15.0,
                theme::text(),
            ));
            ui.add_space(10.0);

            let max_cell = stats
                .weekday_hour_counts
                .iter()
                .flatten()
                .copied()
                .max()
                .unwrap_or(1)
                .max(1);

            let label_w = 34.0;
            let gap = 3.0;
            let grid_w = (ui.available_width() - label_w - 4.0).max(240.0);
            let cell_w = ((grid_w - gap * 23.0) / 24.0).clamp(8.0, 24.0);
            let cell_h = cell_w.clamp(12.0, 20.0);
            let total_h = 18.0 + 7.0 * (cell_h + gap);

            let (rect, _) = ui.allocate_exact_size(
                vec2(label_w + 24.0 * (cell_w + gap), total_h),
                Sense::hover(),
            );
            let painter = ui.painter();

            // Hour axis markers every 3 hours
            for h in (0..24).step_by(3) {
                let x = rect.left() + label_w + h as f32 * (cell_w + gap);
                painter.text(
                    pos2(x, rect.top()),
                    egui::Align2::LEFT_TOP,
                    format!("{h:02}"),
                    fonts::regular(10.0),
                    theme::text_faint(),
                );
            }

            let pointer = ui.input(|i| i.pointer.hover_pos());
            let mut hover_tip: Option<String> = None;

            for (day_idx, day_name) in DAY_LABELS.iter().enumerate() {
                let y = rect.top() + 16.0 + day_idx as f32 * (cell_h + gap);
                painter.text(
                    pos2(rect.left(), y + cell_h * 0.5),
                    egui::Align2::LEFT_CENTER,
                    *day_name,
                    fonts::regular(11.0),
                    theme::text_dim(),
                );
                for (h, &count) in stats.weekday_hour_counts[day_idx].iter().enumerate() {
                    let x = rect.left() + label_w + h as f32 * (cell_w + gap);
                    let cell_rect = Rect::from_min_size(pos2(x, y), vec2(cell_w, cell_h));
                    let fill = if count == 0 {
                        theme::glass(0.06)
                    } else {
                        let k = (count as f32 / max_cell as f32).clamp(0.18, 1.0);
                        theme::with_alpha(accent, 0.22 + 0.78 * k)
                    };
                    painter.rect_filled(cell_rect, CornerRadius::same(3), fill);
                    if pointer.is_some_and(|p| cell_rect.contains(p)) {
                        hover_tip = Some(format!(
                            "{day_name} {h:02}:00 UTC — {count} play{}",
                            if count == 1 { "" } else { "s" }
                        ));
                    }
                }
            }

            if let Some(tip) = hover_tip {
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    egui::Id::unique("stats_heatmap_tip"),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    ui.label(fonts::rich_regular(tip, 12.0, theme::text()));
                });
            }
        });
}

fn draw_top_tracks(
    ui: &mut Ui,
    stats: &ListeningStats,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    ui.label(fonts::rich_semibold("Top Tracks", 16.0, theme::text()));
    ui.add_space(8.0);
    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let width = ui.available_width();

    for (idx, (tr, plays)) in stats.top_tracks.iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let sub = format!(
            "{} · {} play{}",
            tr.artist_line(),
            plays,
            if *plays == 1 { "" } else { "s" }
        );
        let row = widgets::track_row(
            ui,
            covers,
            ("stats_top", idx, &tr.uri),
            width,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &sub,
            None,
            tr.duration_ms,
            is_cur,
            is_playing,
            false,
            accent,
            false,
        );
        if row.play {
            if is_cur {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            } else {
                reqs.push(UiRequest::PlaySearchTrack(tr.clone()));
            }
        } else if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: tr.clone(),
                    playlist_ctx: None,
                },
            );
        }
    }
}

fn draw_ranked_list(ui: &mut Ui, title: &str, items: &[(String, u64)], accent: Color32) {
    ui.label(fonts::rich_semibold(title, 16.0, theme::text()));
    ui.add_space(8.0);
    let max_val = items.first().map(|(_, c)| *c).unwrap_or(1).max(1) as f32;
    for (idx, (name, count)) in items.iter().take(10).enumerate() {
        let k = (*count as f32 / max_val).clamp(0.05, 1.0);
        Frame::NONE
            .fill(theme::glass(0.045))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(fonts::rich_mono(
                        format!("{:>2}", idx + 1),
                        11.5,
                        theme::text_faint(),
                    ));
                    ui.label(fonts::rich_semibold(name, 13.0, theme::text()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(fonts::rich_mono(
                            format!("{count}"),
                            12.0,
                            theme::text_dim(),
                        ));
                    });
                });
                ui.add_space(4.0);
                let (bar_r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(2), theme::glass(0.08));
                let fill_r =
                    Rect::from_min_size(bar_r.min, vec2(bar_r.width() * k, bar_r.height()));
                ui.painter().rect_filled(
                    fill_r,
                    CornerRadius::same(2),
                    theme::with_alpha(accent, 0.82),
                );
            });
        ui.add_space(5.0);
    }
}

pub(crate) fn export_stats_png_card(
    stats: &ListeningStats,
    range: StatsRange,
    accent: [u8; 3],
) -> Result<std::path::PathBuf, String> {
    let w = 960u32;
    let h = 540u32;
    let mut img = image::RgbaImage::new(w, h);

    // Smooth dark gradient background
    for y in 0..h {
        let t = y as f32 / h as f32;
        let r = (14.0 + t * 12.0) as u8;
        let g = (12.0 + t * 10.0) as u8;
        let b = (18.0 + t * 16.0) as u8;
        for x in 0..w {
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }

    // Accent header bar
    let acc = image::Rgba([accent[0], accent[1], accent[2], 255]);
    for y in 0..8 {
        for x in 0..w {
            img.put_pixel(x, y, acc);
        }
    }

    // Render the 7×24 activity heatmap cleanly in the center of the card
    let max_cell = stats
        .weekday_hour_counts
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    let origin_x = 72u32;
    let origin_y = 140u32;
    let cell = 28u32;
    let gap = 6u32;

    for day in 0..7u32 {
        for hour in 0..24u32 {
            let count = stats.weekday_hour_counts[day as usize][hour as usize];
            let px = if count == 0 {
                image::Rgba([36, 34, 42, 255])
            } else {
                let k = (count as f32 / max_cell).clamp(0.2, 1.0);
                image::Rgba([
                    (24.0 + (accent[0] as f32 - 24.0) * k) as u8,
                    (24.0 + (accent[1] as f32 - 24.0) * k) as u8,
                    (28.0 + (accent[2] as f32 - 28.0) * k) as u8,
                    255,
                ])
            };
            let x0 = origin_x + hour * (cell + gap);
            let y0 = origin_y + day * (cell + gap);
            for dy in 0..cell {
                for dx in 0..cell {
                    if x0 + dx < w && y0 + dy < h {
                        img.put_pixel(x0 + dx, y0 + dy, px);
                    }
                }
            }
        }
    }

    // Top-artist horizontal bars along the bottom
    let max_art = stats
        .top_artists
        .first()
        .map(|(_, c)| *c)
        .unwrap_or(1)
        .max(1) as f32;
    for (idx, (_, count)) in stats.top_artists.iter().take(5).enumerate() {
        let bar_w = ((*count as f32 / max_art) * 760.0).max(24.0) as u32;
        let y0 = 408 + (idx as u32) * 20;
        for dy in 0..10 {
            for dx in 0..bar_w {
                if origin_x + dx < w && y0 + dy < h {
                    img.put_pixel(origin_x + dx, y0 + dy, acc);
                }
            }
        }
    }

    let range_slug = match range {
        StatsRange::Days7 => "7d",
        StatsRange::Days30 => "30d",
        StatsRange::Year => "year",
        StatsRange::AllTime => "all",
    };
    let dir = std::env::var_os("USERPROFILE")
        .map(|p| std::path::PathBuf::from(p).join("Downloads"))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    let out_path = dir.join(format!("spitefy-stats-{range_slug}.png"));
    img.save(&out_path).map_err(|e| e.to_string())?;
    Ok(out_path)
}
