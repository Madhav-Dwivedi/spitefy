use std::f32::consts::TAU;

use egui::epaint::{Mesh, Vertex};
use egui::{Align, Color32, CornerRadius, Image, Layout, Pos2, Rect, Sense, Stroke, TextureId, Ui, pos2, vec2};
use spite_engine::spectrum::SPECTRUM_BARS;
use spite_visuals::preset::ThemePreset;
use spite_visuals::shader::{BackdropParams, BackdropRenderer, BackdropStyle};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;
use crate::settings::AppSettings;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::karaoke::{self, KaraokeState};
use super::queue;
use super::state::{AppData, NowPlayingTab, Route, UiAction, cover_box, format_ms, link_label};

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    rect: Rect,
    data: &mut AppData,
    covers: &mut CoverCache,
    backdrop_renderer: &BackdropRenderer,
    preset: &ThemePreset,
    settings: &AppSettings,
    tokens: &ThemeTokens,
    karaoke_state: &mut KaraokeState,
    time_secs: f32,
    bass_energy: f32,
    bars: &[f32; SPECTRUM_BARS],
    actions: &mut Vec<UiAction>,
) {
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    clipped.set_clip_rect(rect);

    // 1. Background stage: reCover full-bleed cover or animated Kawarp GLSL shader.
    let np = &preset.now_playing;
    if np.fullbleed_cover || np.style == BackdropStyle::CoverFullbleed {
        let mut painted_cover = false;
        if let Some(track) = data.current_track().cloned()
            && let Some(tex) = covers.get(&track.cover_url)
        {
            let tex_size = tex.resolution_vec2();
            let scale = (rect.width() / tex_size.x.max(1.0))
                .max(rect.height() / tex_size.y.max(1.0));
            let draw_size = tex_size * scale;
            let draw_rect = Rect::from_center_size(rect.center(), draw_size);
            let mut img_ui = clipped.new_child(egui::UiBuilder::new().max_rect(draw_rect));
            img_ui.set_clip_rect(rect);
            img_ui.add(Image::new(tex).fit_to_exact_size(draw_size));
            painted_cover = true;
        }
        if !painted_cover {
            clipped.painter().rect_filled(rect, 0.0, Color32::from_rgb(15, 15, 16));
        }
        let scrim_alpha = ((1.0 - np.dim.clamp(0.1, 0.85)) * 220.0) as u8;
        clipped.painter().rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(12, 12, 14, scrim_alpha),
        );
    } else {
        clipped.painter().rect_filled(rect, 0.0, Color32::from_rgb(12, 12, 14));
        backdrop_renderer.paint(
            &clipped,
            rect,
            BackdropParams {
                style: np.style,
                time: time_secs * np.speed,
                warp_intensity: np.warp_intensity,
                scale: 1.24,
                rotate: time_secs * 0.02 * np.speed,
                saturation: np.saturation,
                contrast: np.contrast,
                dim: np.dim,
                alpha: 1.0,
                bass_pulse: bass_energy * np.bass_reactivity,
            },
            tokens.accent,
        );
    }

    let inner = rect.shrink2(vec2(28.0, 20.0));
    let mut content = clipped.new_child(egui::UiBuilder::new().max_rect(inner));

    // 2. Minimal stage top bar: Collapse + segmented tabs on left; compact Theme dropdown + Visualizer toggle on right
    let mut theme_btn_rect = Rect::NOTHING;
    content.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if stage_btn(ui, Some(Icon::ChevronDown), "Back", false).clicked() {
            data.theme_picker_open = false;
            actions.push(UiAction::CloseNowPlaying);
        }

        if let Some(tab) = stage_segmented(
            ui,
            &[
                (NowPlayingTab::Lyrics, "Lyrics"),
                (NowPlayingTab::ArtOnly, "Art"),
                (NowPlayingTab::Queue, "Queue"),
            ],
            data.now_playing_tab,
        ) {
            actions.push(UiAction::SetNowPlayingTab(tab));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let vis_resp = controls::icon_btn(
                ui,
                Icon::AudioLines,
                16.0,
                vec2(32.0, 32.0),
                if settings.show_visualizer {
                    Color32::WHITE
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 130)
                },
                Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                settings
                    .show_visualizer
                    .then_some(Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
                8.0,
                if settings.show_visualizer {
                    "Hide spectrum visualizer"
                } else {
                    "Show spectrum visualizer"
                },
            );
            if vis_resp.clicked() {
                actions.push(UiAction::SetShowVisualizer(!settings.show_visualizer));
            }

            let theme_resp = stage_btn(
                ui,
                Some(Icon::Palette),
                &preset.name,
                data.theme_picker_open,
            );
            theme_btn_rect = theme_resp.rect;
            if theme_resp.clicked() {
                data.theme_picker_open = !data.theme_picker_open;
            }
        });
    });

    // Floating compact Theme Picker popover
    if data.theme_picker_open && theme_btn_rect != Rect::NOTHING {
        let presets_snapshot = data.presets.clone();
        let active_id = preset.id.clone();
        let mut pick_action: Option<String> = None;
        let area_resp = egui::Area::new(egui::Id::unique("np_theme_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(
                (theme_btn_rect.right() - 210.0).max(rect.left() + 16.0),
                theme_btn_rect.bottom() + 6.0,
            ))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(22, 22, 24, 242))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(204.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for p in &presets_snapshot {
                            let selected = p.id == active_id;
                            let (r, resp) = ui.allocate_exact_size(vec2(192.0, 32.0), Sense::click());
                            if ui.is_rect_visible(r) {
                                if selected || resp.hovered() {
                                    ui.painter().rect_filled(
                                        r,
                                        CornerRadius::same(6),
                                        Color32::from_rgba_unmultiplied(
                                            255,
                                            255,
                                            255,
                                            if selected { 30 } else { 16 },
                                        ),
                                    );
                                }
                                let swatch = p.palette.default_accent_color();
                                ui.painter().circle_filled(pos2(r.left() + 14.0, r.center().y), 4.5, swatch);
                                ui.painter().text(
                                    pos2(r.left() + 26.0, r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    &p.name,
                                    fonts::semibold(12.5),
                                    Color32::WHITE,
                                );
                                if selected {
                                    icons::paint_icon(
                                        ui.painter(),
                                        pos2(r.right() - 14.0, r.center().y),
                                        13.0,
                                        Icon::Check,
                                        Color32::WHITE,
                                    );
                                }
                            }
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                pick_action = Some(p.id.clone());
                            }
                        }
                    });
            });
        if let Some(id) = pick_action {
            data.theme_picker_open = false;
            if id != active_id {
                actions.push(UiAction::SetTheme(id));
            }
        } else if ui.input(|i| i.pointer.any_click())
            && !area_resp.response.contains_pointer()
            && !theme_btn_rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default()))
        {
            data.theme_picker_open = false;
        }
    }

    content.add_space(16.0);

    let vis_h = if settings.show_visualizer && preset.palette.visualizer_bars {
        52.0
    } else {
        0.0
    };
    let body_h = (content.available_height() - vis_h - 8.0).max(200.0);

    // 3. Main Stage: Left Artwork/Controls + Right Lyrics/Queue
    content.allocate_ui_with_layout(
        vec2(content.available_width(), body_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            let show_side_panel = data.now_playing_tab != NowPlayingTab::ArtOnly;
            let left_w = if show_side_panel {
                (ui.available_width() * 0.42).clamp(280.0, 440.0)
            } else {
                ui.available_width()
            };

            ui.allocate_ui_with_layout(
                vec2(left_w, body_h),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.add_space((body_h - 500.0).max(0.0) * 0.35);
                    draw_art_and_controls(
                        ui,
                        data,
                        covers,
                        preset,
                        tokens,
                        bass_energy,
                        actions,
                    );
                },
            );

            if show_side_panel {
                ui.add_space(28.0);
                let right_w = ui.available_width().max(220.0);
                ui.allocate_ui_with_layout(
                    vec2(right_w, body_h),
                    Layout::top_down(Align::LEFT),
                    |ui| match data.now_playing_tab {
                        NowPlayingTab::Lyrics => {
                            karaoke::draw(
                                ui,
                                data,
                                karaoke_state,
                                &preset.lyrics,
                                tokens,
                                false,
                                true,
                                actions,
                            );
                        }
                        NowPlayingTab::Queue => {
                            queue::draw(ui, data, covers, tokens, actions);
                        }
                        NowPlayingTab::ArtOnly => {}
                    },
                );
            }
        },
    );

    // 4. Bottom 24-Band Spectrum Visualizer
    if vis_h > 0.0 {
        ui.add_space(8.0);
        let (vis_rect, _) =
            content.allocate_exact_size(vec2(content.available_width(), 40.0), Sense::hover());
        draw_visualizer(&content, vis_rect, bars, tokens.accent);
    }
}

fn draw_art_and_controls(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    preset: &ThemePreset,
    tokens: &ThemeTokens,
    bass_energy: f32,
    actions: &mut Vec<UiAction>,
) {
    let art_dim = (ui.available_width() - 32.0).clamp(260.0, 332.0)
        + bass_energy * preset.now_playing.bass_reactivity * 8.0;
    let track_opt = data.current_track().cloned();

    if let Some(track) = &track_opt {
        if preset.now_playing.spinning_record {
            draw_spinning_record(ui, covers, &track.cover_url, art_dim, data.spin_angle, tokens);
        } else {
            let (art_rect, _) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::hover());
            // Soft neutral ambient drop shadow behind artwork
            ui.painter().rect_filled(
                art_rect.expand(4.0).translate(vec2(0.0, 8.0)),
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(0, 0, 0, 100),
            );
            let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(art_rect));
            cover_box(
                &mut art_ui,
                covers,
                &track.cover_url,
                vec2(art_dim, art_dim),
                14.0,
                tokens,
            );
        }
    } else {
        cover_box(ui, covers, "", vec2(art_dim, art_dim), 14.0, tokens);
    }

    ui.add_space(20.0);
    let ctrl_w = art_dim.min(340.0).max(220.0);
    ui.allocate_ui_with_layout(vec2(ctrl_w, 168.0), Layout::top_down(Align::LEFT), |ui| {
        if let Some(track) = &track_opt {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.set_max_width((ctrl_w - 40.0).max(120.0));
                    ui.add(
                        egui::Label::new(fonts::rich_semibold(&track.name, 20.0, Color32::WHITE))
                            .truncate(),
                    );
                    let artists = track.artist_names.join(", ");
                    if !track.artist_id.is_empty() {
                        if link_label(ui, &artists, Color32::from_gray(200), 14.0).clicked() {
                            actions.push(UiAction::CloseNowPlaying);
                            actions.push(UiAction::Navigate(Route::Artist(track.artist_id.clone())));
                        }
                    } else {
                        ui.label(fonts::rich_regular(artists, 14.0, Color32::from_gray(200)));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let is_saved = data.saved_uris.get(&track.uri).copied().unwrap_or(false);
                    let icon = if is_saved { Icon::HeartFilled } else { Icon::Heart };
                    let color = if is_saved {
                        tokens.accent
                    } else {
                        Color32::from_gray(215)
                    };
                    if controls::icon_btn(
                        ui,
                        icon,
                        18.0,
                        vec2(32.0, 32.0),
                        color,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                        None,
                        8.0,
                        if is_saved { "Remove from Liked Songs" } else { "Save to Liked Songs" },
                    )
                    .clicked()
                    {
                        if data.personal_api.connected {
                            actions.push(UiAction::ToggleSaved {
                                uri: track.uri.clone(),
                                saved: !is_saved,
                            });
                        } else {
                            actions.push(UiAction::CloseNowPlaying);
                            actions.push(UiAction::Navigate(Route::Settings));
                        }
                    }
                });
            });
        } else {
            ui.label(fonts::rich_semibold("Nothing playing", 20.0, Color32::WHITE));
        }

        ui.add_space(12.0);
        let duration = data.display_duration_ms();
        let pos = data.display_position_ms();
        let res = controls::scrubber(
            ui,
            "np_stage_seek",
            pos,
            duration,
            ctrl_w,
            Color32::WHITE,
            Color32::from_rgba_unmultiplied(255, 255, 255, 42),
            Color32::WHITE,
            track_opt.is_some() && duration > 0,
        );
        if res.dragging {
            data.drag_seek_ms = Some(res.value);
        }
        if let Some(target) = res.committed {
            data.drag_seek_ms = None;
            actions.push(UiAction::Seek(target));
        }

        ui.horizontal(|ui| {
            ui.label(fonts::rich_mono(format_ms(pos), 11.5, Color32::from_gray(190)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(fonts::rich_mono(
                    format_ms(duration),
                    11.5,
                    Color32::from_gray(190),
                ));
            });
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let shuf_col = if data.playback.shuffle {
                tokens.accent
            } else {
                Color32::from_gray(195)
            };
            if controls::icon_btn(
                ui,
                Icon::Shuffle,
                16.0,
                vec2(32.0, 32.0),
                shuf_col,
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                None,
                8.0,
                "Shuffle",
            )
            .clicked()
            {
                actions.push(UiAction::SetShuffle(!data.playback.shuffle));
            }
            if controls::icon_btn(
                ui,
                Icon::SkipBack,
                18.0,
                vec2(32.0, 32.0),
                Color32::WHITE,
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                None,
                8.0,
                "Previous",
            )
            .clicked()
            {
                actions.push(UiAction::Previous);
            }

            let (play_rect, play_resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
            if ui.is_rect_visible(play_rect) {
                ui.painter().circle_filled(play_rect.center(), 22.0, Color32::WHITE);
                let icon = if data.playback.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                };
                icons::paint_icon(
                    ui.painter(),
                    play_rect.center(),
                    18.0,
                    icon,
                    Color32::from_rgb(17, 17, 19),
                );
            }
            if play_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if play_resp.clicked() {
                actions.push(UiAction::TogglePlayPause);
            }

            if controls::icon_btn(
                ui,
                Icon::SkipForward,
                18.0,
                vec2(32.0, 32.0),
                Color32::WHITE,
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                None,
                8.0,
                "Next",
            )
            .clicked()
            {
                actions.push(UiAction::Next);
            }

            let (rep_icon, rep_col) = match data.playback.repeat.as_str() {
                "track" => (Icon::RepeatOne, tokens.accent),
                "context" => (Icon::Repeat, tokens.accent),
                _ => (Icon::Repeat, Color32::from_gray(195)),
            };
            if controls::icon_btn(
                ui,
                rep_icon,
                16.0,
                vec2(32.0, 32.0),
                rep_col,
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                None,
                8.0,
                "Repeat",
            )
            .clicked()
            {
                actions.push(UiAction::CycleRepeat);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let vol_res = controls::scrubber(
                    ui,
                    "np_stage_vol",
                    u32::from(data.volume),
                    100,
                    72.0,
                    Color32::WHITE,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 42),
                    Color32::WHITE,
                    true,
                );
                if vol_res.dragging || vol_res.committed.is_some() {
                    let v = vol_res.committed.unwrap_or(vol_res.value).min(100) as u8;
                    if v != data.volume {
                        actions.push(UiAction::SetVolume(v));
                    }
                }
                let v_icon = if data.volume == 0 {
                    Icon::VolumeMute
                } else {
                    Icon::VolumeHigh
                };
                if controls::icon_btn(
                    ui,
                    v_icon,
                    15.0,
                    vec2(28.0, 28.0),
                    Color32::from_gray(205),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                    None,
                    8.0,
                    "Mute",
                )
                .clicked()
                {
                    actions.push(UiAction::ToggleMute);
                }
            });
        });
    });
}

fn draw_spinning_record(
    ui: &mut Ui,
    covers: &mut CoverCache,
    cover_url: &str,
    size: f32,
    angle: f32,
    tokens: &ThemeTokens,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let center = rect.center();
    let r = size * 0.48;
    let p = ui.painter();

    p.circle_filled(
        center + vec2(0.0, 8.0),
        r + 3.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 110),
    );
    p.circle_filled(center, r, Color32::from_rgb(16, 16, 18));
    p.circle_stroke(
        center,
        r,
        Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
    );

    for frac in [0.88, 0.78, 0.68, 0.58] {
        p.circle_stroke(
            center,
            r * frac,
            Stroke::new(0.8, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
        );
    }

    let label_r = r * 0.48;
    if let Some(tex) = covers.get(cover_url) {
        draw_rotated_circle_tex(p, center, label_r, angle, tex.id());
    } else {
        p.circle_filled(center, label_r, tokens.accent);
    }
    p.circle_stroke(center, label_r, Stroke::new(2.0, Color32::from_rgb(24, 24, 26)));

    p.circle_filled(center, 10.0, Color32::from_rgb(12, 12, 14));
    p.circle_stroke(center, 10.0, Stroke::new(1.5, Color32::from_gray(180)));
}

fn draw_rotated_circle_tex(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    angle: f32,
    tex_id: TextureId,
) {
    const SEGMENTS: usize = 48;
    let mut mesh = Mesh::with_texture(tex_id);
    mesh.vertices.push(Vertex {
        pos: center,
        uv: pos2(0.5, 0.5),
        color: Color32::WHITE,
    });
    for i in 0..=SEGMENTS {
        let theta = (i as f32 / SEGMENTS as f32) * TAU;
        let world_angle = theta + angle;
        let pos = pos2(
            center.x + radius * world_angle.cos(),
            center.y + radius * world_angle.sin(),
        );
        let uv = pos2(0.5 + 0.5 * theta.cos(), 0.5 + 0.5 * theta.sin());
        mesh.vertices.push(Vertex {
            pos,
            uv,
            color: Color32::WHITE,
        });
    }
    for i in 1..=SEGMENTS {
        mesh.indices.push(0);
        mesh.indices.push(i as u32);
        mesh.indices.push((i + 1) as u32);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn draw_visualizer(ui: &Ui, rect: Rect, bars: &[f32; SPECTRUM_BARS], accent: Color32) {
    let n = SPECTRUM_BARS as f32;
    let gap = 5.0;
    let bar_w = ((rect.width() - gap * (n - 1.0)) / n).max(3.0);
    let total_w = bar_w * n + gap * (n - 1.0);
    let start_x = rect.center().x - total_w * 0.5;
    let base_color = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 195);

    for (i, &amp) in bars.iter().enumerate() {
        let h = (rect.height() * amp.clamp(0.03, 1.0)).max(3.0);
        let x = start_x + (i as f32) * (bar_w + gap);
        let bar_rect = Rect::from_min_max(
            pos2(x, rect.bottom() - h),
            pos2(x + bar_w, rect.bottom()),
        );
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same((bar_w * 0.45) as u8), base_color);
    }
}

fn stage_btn(ui: &mut Ui, icon: Option<Icon>, label: &str, active: bool) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(12.5), Color32::WHITE);
    let icon_w = if icon.is_some() { 14.0 + 6.0 } else { 0.0 };
    let size = vec2((24.0 + icon_w + galley.size().x).ceil(), 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let alpha = if active {
            42
        } else if resp.hovered() {
            28
        } else {
            16
        };
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
        );
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, if active { 64 } else { 24 }),
            ),
            egui::StrokeKind::Inside,
        );
        let mut cx = rect.left() + 12.0;
        if let Some(ic) = icon {
            icons::paint_icon(
                ui.painter(),
                pos2(cx + 7.0, rect.center().y),
                14.0,
                ic,
                Color32::WHITE,
            );
            cx += 20.0;
        }
        ui.painter().galley(
            pos2(cx, rect.center().y - galley.size().y * 0.5),
            galley,
            Color32::WHITE,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn stage_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    items: &[(T, &str)],
    active: T,
) -> Option<T> {
    let mut picked = None;
    egui::Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 16))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for &(value, label) in items {
                    let is_active = value == active;
                    let text_col = if is_active {
                        Color32::WHITE
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 165)
                    };
                    let galley = ui
                        .painter()
                        .layout_no_wrap(label.to_owned(), fonts::semibold(12.5), text_col);
                    let size = vec2(galley.size().x + 20.0, 26.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    if ui.is_rect_visible(rect) {
                        if is_active {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                            );
                        }
                        ui.painter().galley(
                            pos2(
                                rect.center().x - galley.size().x * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            text_col,
                        );
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() && !is_active {
                        picked = Some(value);
                    }
                }
            });
        });
    picked
}
