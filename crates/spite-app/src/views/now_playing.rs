use std::f32::consts::TAU;

use egui::epaint::{Mesh, Vertex};
use egui::{
    Align, Color32, CornerRadius, Image, Layout, Pos2, Rect, ScrollArea, Sense, Stroke, TextureId,
    Ui, pos2, vec2,
};
use spite_soloist::RepeatMode;

use crate::backdrop::{BackdropParams, BackdropRenderer, BackdropStyle};
use crate::bridge::UiRequest;
use crate::controls::{self, cover_box, link_label};
use crate::covers::CoverCache;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{NowPlayingTab, Route, UiState};
use crate::theme::{ThemePreset, ThemeTokens, format_ms};

use super::karaoke::{self, KaraokeState};

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    rect: Rect,
    state: &mut UiState,
    covers: &mut CoverCache,
    backdrop: &BackdropRenderer,
    presets: &[ThemePreset],
    preset: &ThemePreset,
    tokens: &ThemeTokens,
    karaoke_state: &mut KaraokeState,
    time_secs: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    clipped.set_clip_rect(rect);

    let (_, _, is_playing) = state.playback_progress();
    if is_playing || backdrop.is_crossfading() {
        ui.ctx().request_repaint();
    }

    // 1. Background stage: full-bleed cover or animated Kawarp wgpu shader.
    let np = &preset.now_playing;
    if np.fullbleed_cover || np.style == BackdropStyle::CoverFullbleed {
        let mut painted_cover = false;
        if let Some(track) = state.app.playback.current_track.clone()
            && let Some(tex) = covers.get(clipped.ctx(), &track.cover_url)
        {
            let tex_size = tex.resolution_vec2();
            let scale = (rect.width() / tex_size.x.max(1.0))
                .max(rect.height() / tex_size.y.max(1.0));
            let draw_size = tex_size * scale;
            let draw_rect = Rect::from_center_size(rect.center(), draw_size);
            Image::new(tex)
                .fit_to_exact_size(draw_size)
                .paint_at(&clipped, draw_rect);
            painted_cover = true;
        }
        if !painted_cover {
            clipped
                .painter()
                .rect_filled(rect, 0.0, Color32::from_rgb(13, 13, 15));
        }
        let scrim_alpha = ((1.0 - np.dim.clamp(0.1, 0.85)) * 224.0) as u8;
        clipped.painter().rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(11, 11, 13, scrim_alpha),
        );
    } else {
        clipped
            .painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(11, 11, 13));
        backdrop.paint(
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
                bass_pulse: 0.0,
            },
            tokens.accent,
        );
    }

    let inner = rect.shrink2(vec2(28.0, 20.0));
    let mut content = clipped.new_child(egui::UiBuilder::new().max_rect(inner));

    // 2. Stage top bar: Back + segmented tabs on left; compact Theme switcher on right
    let mut theme_btn_rect = Rect::NOTHING;
    content.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if stage_btn(ui, Some(Icon::ChevronDown), "Back", false).clicked() {
            state.theme_picker_open = false;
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
            let theme_resp = stage_btn(
                ui,
                Some(Icon::Palette),
                &preset.name,
                state.theme_picker_open,
            );
            theme_btn_rect = theme_resp.rect;
            if theme_resp.clicked() {
                state.theme_picker_open = !state.theme_picker_open;
            }
        });
    });

    // Floating compact Theme Picker popover inside stage
    if state.theme_picker_open && theme_btn_rect != Rect::NOTHING {
        let active_id = preset.id.clone();
        let mut picked_id: Option<String> = None;
        let area_resp = egui::Area::new(ui.make_persistent_id("np_theme_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(
                (theme_btn_rect.right() - 210.0).max(rect.left() + 16.0),
                theme_btn_rect.bottom() + 6.0,
            ))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(22, 22, 24, 244))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(204.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for p in presets {
                            let selected = p.id == active_id;
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(192.0, 32.0), Sense::click());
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
                                ui.painter().circle_filled(
                                    pos2(r.left() + 14.0, r.center().y),
                                    4.5,
                                    swatch,
                                );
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
                                picked_id = Some(p.id.clone());
                            }
                        }
                    });
            });
        if let Some(id) = picked_id {
            state.theme_picker_open = false;
            if id != active_id {
                state.app.settings.theme_id = id.clone();
                reqs.push(UiRequest::SetTheme(id));
            }
        } else if ui.input(|i| i.pointer.any_click())
            && !area_resp.response.contains_pointer()
            && !theme_btn_rect.contains(ui.input(|i| i.pointer.interact_pos().unwrap_or_default()))
        {
            state.theme_picker_open = false;
        }
    }

    content.add_space(16.0);

    let body_h = content.available_height().max(220.0);

    // 3. Asymmetric Stage Split (or centered Art view)
    content.allocate_ui_with_layout(
        vec2(content.available_width(), body_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            let show_side_panel = state.now_playing_tab != NowPlayingTab::Art;
            let left_w = if show_side_panel {
                (ui.available_width() * 0.42).clamp(280.0, 440.0)
            } else {
                ui.available_width()
            };

            ui.allocate_ui_with_layout(vec2(left_w, body_h), Layout::top_down(Align::Center), |ui| {
                ui.add_space((body_h - 500.0).max(0.0) * 0.35);
                draw_art_and_controls(ui, state, covers, preset, tokens, reqs);
            });

            if show_side_panel {
                ui.add_space(28.0);
                let right_w = ui.available_width().max(220.0);
                ui.allocate_ui_with_layout(vec2(right_w, body_h), Layout::top_down(Align::LEFT), |ui| {
                    match state.now_playing_tab {
                        NowPlayingTab::Lyrics => {
                            karaoke::draw(
                                ui,
                                state,
                                karaoke_state,
                                &preset.lyrics,
                                tokens,
                                false,
                                true,
                                reqs,
                            );
                        }
                        NowPlayingTab::Queue => {
                            draw_stage_queue(ui, state, covers, tokens, reqs);
                        }
                        NowPlayingTab::Art => {}
                    }
                });
            }
        },
    );
}

fn draw_art_and_controls(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    preset: &ThemePreset,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let (pos_ms, duration_ms, is_playing) = state.playback_progress();
    let art_dim = (ui.available_width() - 32.0).clamp(260.0, 336.0);
    let track_opt = state.app.playback.current_track.clone();

    if let Some(track) = &track_opt {
        if preset.now_playing.spinning_record {
            let spin_angle = (pos_ms as f32 / 1000.0) * 0.72;
            draw_spinning_record(ui, covers, &track.cover_url, art_dim, spin_angle, tokens);
        } else {
            let (art_rect, _) = ui.allocate_exact_size(vec2(art_dim, art_dim), Sense::hover());
            ui.painter().rect_filled(
                art_rect.expand(4.0).translate(vec2(0.0, 8.0)),
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(0, 0, 0, 108),
            );
            let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(art_rect));
            cover_box(
                &mut art_ui,
                covers,
                &track.cover_url,
                vec2(art_dim, art_dim),
                14,
                tokens,
            );
        }
    } else {
        cover_box(ui, covers, "", vec2(art_dim, art_dim), 14, tokens);
    }

    ui.add_space(20.0);
    let ctrl_w = art_dim.clamp(220.0, 340.0);
    ui.allocate_ui_with_layout(vec2(ctrl_w, 176.0), Layout::top_down(Align::LEFT), |ui| {
        if let Some(track) = &track_opt {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.set_max_width((ctrl_w - 40.0).max(120.0));
                    ui.add(
                        egui::Label::new(fonts::rich_semibold(&track.name, 20.0, Color32::WHITE))
                            .selectable(false)
                            .truncate(),
                    );
                    let artists = track.artist_line();
                    if let Some(aid) = track.artist_ids.first().map(String::as_str).filter(|s| !s.is_empty()) {
                        if link_label(ui, &artists, Color32::from_gray(200), 14.0).clicked() {
                            state.now_playing_open = false;
                            state.loading_detail = true;
                            state.navigate(Route::Artist(aid.to_owned()));
                            reqs.push(UiRequest::LoadArtist(aid.to_owned()));
                        }
                    } else {
                        ui.label(fonts::rich_regular(
                            artists,
                            14.0,
                            Color32::from_gray(200),
                        ));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !track.id.is_empty() {
                        let is_saved = state.saved_track_ids.contains(&track.id);
                        let icon = if is_saved {
                            Icon::HeartFilled
                        } else {
                            Icon::Heart
                        };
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
                });
            });
        } else {
            ui.label(fonts::rich_semibold(
                "Nothing playing",
                20.0,
                Color32::WHITE,
            ));
        }

        ui.add_space(12.0);
        let scrub = controls::scrubber(
            ui,
            "np_stage_seek",
            pos_ms,
            duration_ms.max(1),
            ctrl_w,
            Color32::WHITE,
            Color32::from_rgba_unmultiplied(255, 255, 255, 42),
            Color32::WHITE,
            track_opt.is_some() && duration_ms > 0,
        );
        if let Some(seek_to) = scrub.committed {
            reqs.push(UiRequest::Seek(seek_to));
        }

        ui.horizontal(|ui| {
            ui.label(fonts::rich_mono(
                format_ms(scrub.value),
                11.0,
                Color32::from_gray(185),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(fonts::rich_mono(
                    format_ms(duration_ms),
                    11.0,
                    Color32::from_gray(185),
                ));
            });
        });

        ui.add_space(10.0);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let shuf = state.app.playback.shuffle;
            if controls::icon_btn(
                ui,
                Icon::Shuffle,
                16.0,
                vec2(32.0, 32.0),
                if shuf {
                    tokens.accent
                } else {
                    Color32::from_gray(195)
                },
                Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                None,
                8.0,
                "Shuffle",
            )
            .clicked()
            {
                reqs.push(UiRequest::SetShuffle(!shuf));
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
                reqs.push(UiRequest::Prev);
            }

            let (play_rect, play_resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
            if ui.is_rect_visible(play_rect) {
                ui.painter()
                    .circle_filled(play_rect.center(), 22.0, Color32::WHITE);
                let icon = if is_playing {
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
                if is_playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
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
                reqs.push(UiRequest::Next);
            }

            let rep = state.app.playback.repeat;
            let (rep_icon, rep_col) = match rep {
                RepeatMode::Track => (Icon::RepeatOne, tokens.accent),
                RepeatMode::Context => (Icon::Repeat, tokens.accent),
                RepeatMode::Off => (Icon::Repeat, Color32::from_gray(195)),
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
                let next_rep = match rep {
                    RepeatMode::Off => RepeatMode::Context,
                    RepeatMode::Context => RepeatMode::Track,
                    RepeatMode::Track => RepeatMode::Off,
                };
                reqs.push(UiRequest::SetRepeat(next_rep));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let vol = state.app.settings.volume;
                let vol_res = controls::scrubber(
                    ui,
                    "np_stage_vol",
                    u32::from(vol),
                    100,
                    68.0,
                    Color32::WHITE,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 42),
                    Color32::WHITE,
                    true,
                );
                if vol_res.dragging || vol_res.committed.is_some() {
                    let v = vol_res.committed.unwrap_or(vol_res.value).min(100) as u8;
                    if v != vol {
                        state.app.settings.volume = v;
                        reqs.push(UiRequest::SetVolume(v));
                    }
                }
                let v_icon = if vol == 0 {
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
                    if vol == 0 {
                        let restore = state.volume_muted_restore.take().unwrap_or(75);
                        state.app.settings.volume = restore;
                        reqs.push(UiRequest::SetVolume(restore));
                    } else {
                        state.volume_muted_restore = Some(vol);
                        state.app.settings.volume = 0;
                        reqs.push(UiRequest::SetVolume(0));
                    }
                }
            });
        });
    });
}

fn draw_stage_queue(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold("Up Next", 16.0, Color32::WHITE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if controls::icon_btn(
                ui,
                Icon::Refresh,
                14.0,
                vec2(28.0, 28.0),
                Color32::from_gray(210),
                Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                None,
                6.0,
                "Refresh queue",
            )
            .clicked()
            {
                state.loading_queue = true;
                reqs.push(UiRequest::LoadQueue);
            }
        });
    });
    ui.add_space(10.0);

    if state.loading_queue {
        ui.spinner();
    }

    let items = state
        .connect_queue
        .as_ref()
        .map(|q| q.queue.clone())
        .unwrap_or_default();
    if items.is_empty() && !state.loading_queue {
        ui.label(fonts::rich_regular(
            "Upcoming queue is empty",
            13.5,
            Color32::from_gray(175),
        ));
        return;
    }

    ScrollArea::vertical()
        .id_salt("np_stage_queue_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, item) in items.iter().enumerate() {
                let tr = spite_core::TrackRef::from_api_track(item);
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(8),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 4.0))), |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(fonts::rich_mono(
                            format!("{:>2}", i + 1),
                            11.5,
                            Color32::from_gray(165),
                        ));
                        cover_box(ui, covers, &tr.cover_url, vec2(36.0, 36.0), 6, tokens);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(
                                egui::Label::new(fonts::rich_semibold(
                                    &tr.name,
                                    13.0,
                                    Color32::WHITE,
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(fonts::rich_regular(
                                    tr.artist_line(),
                                    11.5,
                                    Color32::from_gray(180),
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                        });
                    });
                });
                if resp.clicked() && !tr.uri.is_empty() {
                    reqs.push(UiRequest::PlayUri(tr.uri.clone()));
                }
            }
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
    if let Some(tex) = covers.get(ui.ctx(), cover_url) {
        draw_rotated_circle_tex(p, center, label_r, angle, tex.id());
    } else {
        p.circle_filled(center, label_r, tokens.accent);
    }
    p.circle_stroke(
        center,
        label_r,
        Stroke::new(2.0, Color32::from_rgb(24, 24, 26)),
    );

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
                    let galley =
                        ui.painter()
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
