use egui::{Align, Color32, CornerRadius, Image, Layout, Margin, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
use spite_core::{AlbumSummary, PlaylistSummary, TrackRef};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{Route, UiState};
use crate::theme::{ThemeTokens, format_ms};

pub struct ScrubberResult {
    pub value: u32,
    pub dragging: bool,
    pub committed: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
pub fn scrubber(
    ui: &mut Ui,
    _id_salt: &str,
    value: u32,
    max: u32,
    width: f32,
    fill_color: Color32,
    track_color: Color32,
    thumb_color: Color32,
    enabled: bool,
) -> ScrubberResult {
    let hit_h = 18.0;
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width.max(40.0), hit_h), sense);
    let safe_max = max.max(1);

    let pointer_x = ui.input(|i| i.pointer.interact_pos().map(|p| p.x));
    let mut active_val = value.min(safe_max);
    let mut committed = None;

    if enabled
        && (resp.dragged() || resp.clicked())
        && let Some(px) = pointer_x
    {
        let frac = ((px - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        active_val = (frac * safe_max as f32).round() as u32;
    }
    if enabled && (resp.drag_stopped() || (resp.clicked() && !resp.dragged())) {
        committed = Some(active_val);
    }

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let hovered_or_drag = enabled && (resp.hovered() || resp.dragged());
        let bar_h = if hovered_or_drag { 5.0 } else { 3.5 };
        let bar_rect = Rect::from_center_size(rect.center(), vec2(rect.width(), bar_h));
        let frac = (active_val as f32 / safe_max as f32).clamp(0.0, 1.0);
        let fill_w = (bar_rect.width() * frac).max(if frac > 0.0 { bar_h } else { 0.0 });
        let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_h));

        let painter = ui.painter();
        painter.rect_filled(bar_rect, CornerRadius::same(3), track_color);
        if fill_w > 0.0 {
            painter.rect_filled(fill_rect, CornerRadius::same(3), fill_color);
        }
        if hovered_or_drag {
            let thumb_x = (bar_rect.left() + bar_rect.width() * frac)
                .clamp(bar_rect.left() + 5.0, bar_rect.right() - 5.0);
            let thumb_pos = pos2(thumb_x, bar_rect.center().y);
            painter.circle_filled(thumb_pos, 5.5, thumb_color);
        }
    }

    ScrubberResult {
        value: active_val,
        dragging: enabled && resp.dragged(),
        committed,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn icon_btn(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    box_size: Vec2,
    color: Color32,
    hover_fill: Color32,
    active_fill: Option<Color32>,
    rounding: f32,
    tooltip: &str,
) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(box_size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if let Some(active) = active_fill {
            Some(active)
        } else if resp.hovered() {
            Some(hover_fill)
        } else {
            None
        };
        if let Some(fill) = bg {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(rounding.round() as u8), fill);
        }
        let scale = if resp.is_pointer_button_down_on() {
            0.94
        } else {
            1.0
        };
        icons::paint_icon(ui.painter(), rect.center(), icon_size * scale, icon, color);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if !tooltip.is_empty() {
        resp = resp.on_hover_text(tooltip);
    }
    resp
}

pub fn primary_btn(ui: &mut Ui, label: &str, tokens: &ThemeTokens) -> Response {
    let btn = egui::Button::new(fonts::rich_semibold(label, 12.5, tokens.primary_btn_fg))
        .fill(tokens.primary_btn_bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(0.0, 32.0));
    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn secondary_btn(ui: &mut Ui, label: &str, tokens: &ThemeTokens) -> Response {
    let btn = egui::Button::new(fonts::rich_semibold(label, 12.5, tokens.text))
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border_strong))
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(0.0, 32.0));
    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn pill_tab(ui: &mut Ui, label: &str, active: bool, tokens: &ThemeTokens) -> Response {
    let fill = if active {
        tokens.primary_btn_bg
    } else {
        tokens.surface
    };
    let fg = if active {
        tokens.primary_btn_fg
    } else {
        tokens.text_muted
    };
    let stroke = if active {
        Stroke::NONE
    } else {
        Stroke::new(1.0, tokens.border)
    };
    let resp = ui.add(
        egui::Button::new(fonts::rich_semibold(label, 12.0, fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(255))
            .min_size(vec2(0.0, 28.0)),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn keycap(ui: &mut Ui, text: &str, tokens: &ThemeTokens) {
    egui::Frame::NONE
        .fill(tokens.card_bg)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(fonts::rich_mono(text, 10.5, tokens.text_faint));
        });
}

pub fn link_label(ui: &mut Ui, text: &str, color: Color32, size: f32) -> Response {
    let resp = ui.add(
        egui::Label::new(fonts::rich_regular(text, size, color))
            .sense(Sense::click())
            .truncate(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn cover_box(
    ui: &mut Ui,
    covers: &mut CoverCache,
    url: &str,
    size: Vec2,
    radius: u8,
    tokens: &ThemeTokens,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        if let Some(tex) = covers.get(ui.ctx(), url) {
            Image::new(tex)
                .fit_to_exact_size(size)
                .corner_radius(CornerRadius::same(radius))
                .paint_at(ui, rect);
        } else {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(radius), tokens.surface);
            icons::paint_icon(
                ui.painter(),
                rect.center(),
                (size.x.min(size.y) * 0.42).clamp(12.0, 32.0),
                Icon::MusicNote,
                tokens.text_faint,
            );
        }
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(radius),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

/// Strict horizontal row-chunked grid preventing stair-stepped vertical misalignment.
pub fn card_grid<T>(
    ui: &mut Ui,
    items: &[T],
    min_card_w: f32,
    card_h: f32,
    gap: f32,
    mut draw_card: impl FnMut(&mut Ui, usize, &T, f32),
) {
    if items.is_empty() {
        return;
    }
    let avail_w = ui.available_width().max(min_card_w);
    let cols = ((avail_w + gap) / (min_card_w + gap)).floor().max(1.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);

    for (row_idx, chunk) in items.chunks(cols).enumerate() {
        if row_idx > 0 {
            ui.add_space(gap);
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_idx, item) in chunk.iter().enumerate() {
                let global_idx = row_idx * cols + col_idx;
                ui.allocate_ui_with_layout(
                    vec2(card_w, card_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        draw_card(ui, global_idx, item, card_w);
                    },
                );
            }
        });
    }
}

pub fn section_heading(ui: &mut Ui, title: &str, tokens: &ThemeTokens) {
    ui.label(fonts::rich_semibold(title, 16.0, tokens.text));
    ui.add_space(4.0);
}

#[allow(clippy::too_many_arguments)]
pub fn track_row(
    ui: &mut Ui,
    index: usize,
    track: &TrackRef,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
    playlist_remove_ctx: Option<(&str, Option<&str>)>,
) {
    let is_playing = state
        .app
        .playback
        .current_track
        .as_ref()
        .is_some_and(|cur| !cur.uri.is_empty() && cur.uri == track.uri);
    let is_saved = !track.id.is_empty() && state.saved_track_ids.contains(&track.id);
    let row_h = 54.0;
    let width = ui.available_width().max(300.0);
    let (rect, row_resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());

    if ui.is_rect_visible(rect) {
        let bg = if is_playing {
            tokens.surface
        } else if row_resp.hovered() {
            tokens.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), bg);
        }
        if is_playing {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border_strong),
                egui::StrokeKind::Inside,
            );
        }
    }

    let mut played_from_row = false;
    let mut action_rect_hovered = false;

    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 5.0))), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;

            // Column 1: Track # or active play indicator
            ui.allocate_ui_with_layout(vec2(26.0, 36.0), Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                if is_playing {
                    icons::icon_widget(ui, 15.0, Icon::Play, tokens.accent);
                } else {
                    ui.label(fonts::rich_mono(format!("{:>2}", index + 1), 12.0, tokens.text_faint));
                }
            });

            // Column 2: Cover thumbnail with hover play overlay
            let cov = cover_box(ui, covers, &track.cover_url, vec2(40.0, 40.0), 6, tokens);
            if row_resp.hovered() || cov.hovered() {
                ui.painter().rect_filled(
                    cov.rect,
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                );
                icons::paint_icon(ui.painter(), cov.rect.center(), 15.0, Icon::Play, Color32::WHITE);
            }

            // Column 3: Right actions first? No, reserve exact width on right so title truncates cleanly!
            let avail = ui.available_width();
            let right_w = if playlist_remove_ctx.is_some() { 188.0 } else { 156.0 };
            let show_album = avail > 520.0 && !track.album_name.is_empty();
            let album_w = if show_album { (avail * 0.28).clamp(110.0, 210.0) } else { 0.0 };
            let title_w = (avail - right_w - album_w - if show_album { 20.0 } else { 10.0 }).max(110.0);

            ui.allocate_ui_with_layout(vec2(title_w, 40.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let title_color = if is_playing { tokens.accent } else { tokens.text };
                ui.add(
                    egui::Label::new(fonts::rich_semibold(&track.name, 13.5, title_color))
                        .selectable(false)
                        .truncate(),
                );
                let artist_text = track.artist_line();
                if let Some(aid) = track.artist_ids.first().map(String::as_str).filter(|s| !s.is_empty()) {
                    let a_resp = link_label(ui, &artist_text, tokens.text_muted, 12.0);
                    if a_resp.hovered() {
                        action_rect_hovered = true;
                    }
                    if a_resp.clicked() {
                        state.loading_detail = true;
                        state.navigate(Route::Artist(aid.to_owned()));
                        reqs.push(UiRequest::LoadArtist(aid.to_owned()));
                    }
                } else {
                    ui.add(
                        egui::Label::new(fonts::rich_regular(artist_text, 12.0, tokens.text_muted))
                            .selectable(false)
                            .truncate(),
                    );
                }
            });

            if show_album {
                ui.allocate_ui_with_layout(vec2(album_w, 36.0), Layout::left_to_right(Align::Center), |ui| {
                    if !track.album_id.is_empty() {
                        let alb_resp = link_label(ui, &track.album_name, tokens.text_faint, 12.0);
                        if alb_resp.hovered() {
                            action_rect_hovered = true;
                        }
                        if alb_resp.clicked() {
                            state.loading_detail = true;
                            state.navigate(Route::Album(track.album_id.clone()));
                            reqs.push(UiRequest::LoadAlbum(track.album_id.clone()));
                        }
                    } else {
                        ui.add(
                            egui::Label::new(fonts::rich_regular(&track.album_name, 12.0, tokens.text_faint))
                                .selectable(false)
                                .truncate(),
                        );
                    }
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some((pl_id, snap)) = playlist_remove_ctx {
                    let rem = icon_btn(
                        ui,
                        Icon::Trash,
                        14.0,
                        vec2(28.0, 28.0),
                        tokens.text_faint,
                        tokens.surface,
                        None,
                        6.0,
                        "Remove from playlist",
                    );
                    if rem.hovered() {
                        action_rect_hovered = true;
                    }
                    if rem.clicked() {
                        reqs.push(UiRequest::RemoveFromPlaylist {
                            playlist_id: pl_id.to_owned(),
                            track_uri: track.uri.clone(),
                            snapshot_id: snap.map(str::to_owned),
                        });
                    }
                }

                let q_btn = icon_btn(
                    ui,
                    Icon::Queue,
                    14.0,
                    vec2(28.0, 28.0),
                    tokens.text_muted,
                    tokens.surface,
                    None,
                    6.0,
                    "Add to queue",
                );
                if q_btn.hovered() {
                    action_rect_hovered = true;
                }
                if q_btn.clicked() && !track.uri.is_empty() {
                    reqs.push(UiRequest::AddToQueue(track.uri.clone()));
                }

                let pl_btn = icon_btn(
                    ui,
                    Icon::Plus,
                    14.0,
                    vec2(28.0, 28.0),
                    tokens.text_muted,
                    tokens.surface,
                    None,
                    6.0,
                    "Add to playlist",
                );
                if pl_btn.hovered() {
                    action_rect_hovered = true;
                }
                if pl_btn.clicked() && !track.uri.is_empty() {
                    state.add_to_playlist_uri = Some(track.uri.clone());
                }

                if !track.id.is_empty() {
                    let heart_btn = icon_btn(
                        ui,
                        if is_saved { Icon::HeartFilled } else { Icon::Heart },
                        14.5,
                        vec2(28.0, 28.0),
                        if is_saved { tokens.accent } else { tokens.text_muted },
                        tokens.surface,
                        None,
                        6.0,
                        if is_saved { "Remove from Liked Songs" } else { "Save to Liked Songs" },
                    );
                    if heart_btn.hovered() {
                        action_rect_hovered = true;
                    }
                    if heart_btn.clicked() {
                        reqs.push(UiRequest::ToggleSaveTrack(track.id.clone()));
                    }
                }

                ui.add_space(6.0);
                ui.label(fonts::rich_mono(format_ms(track.duration_ms), 12.0, tokens.text_faint));
            });
        });
    });

    if row_resp.hovered() && !action_rect_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if row_resp.clicked() && !action_rect_hovered && !track.uri.is_empty() {
        played_from_row = true;
    }
    if played_from_row {
        reqs.push(UiRequest::PlayUri(track.uri.clone()));
    }
}

pub fn card_frame(ui: &mut Ui, tokens: &ThemeTokens, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(tokens.card_bg)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, add);
}

pub fn empty_box(ui: &mut Ui, msg: &str, tokens: &ThemeTokens) {
    card_frame(ui, tokens, |ui| {
        ui.label(fonts::rich_regular(msg, 13.0, tokens.text_muted));
    });
}

pub fn playlist_card(
    ui: &mut Ui,
    pl: &PlaylistSummary,
    width: f32,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let cover_dim = (width - 20.0).clamp(96.0, 168.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, cover_dim + 64.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            tokens.surface_hover
        } else {
            tokens.card_bg
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, if resp.hovered() { tokens.border_strong } else { tokens.border }),
            egui::StrokeKind::Inside,
        );
    }

    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
    let cov = cover_box(
        &mut inner,
        covers,
        &pl.cover_url,
        vec2(cover_dim, cover_dim),
        8,
        tokens,
    );
    if resp.hovered() {
        inner.painter().rect_filled(
            cov.rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(0, 0, 0, 95),
        );
        icons::paint_icon(
            inner.painter(),
            cov.rect.center(),
            22.0,
            Icon::Play,
            Color32::WHITE,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    inner.add_space(8.0);
    inner.add(
        egui::Label::new(fonts::rich_semibold(&pl.name, 13.0, tokens.text))
            .selectable(false)
            .truncate(),
    );
    inner.add(
        egui::Label::new(fonts::rich_regular(
            format!("{} tracks", pl.track_count),
            11.5,
            tokens.text_muted,
        ))
        .selectable(false)
        .truncate(),
    );

    if resp.clicked() {
        state.loading_detail = true;
        state.navigate(Route::Playlist(pl.id.clone()));
        reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
    }
}

pub fn album_card(
    ui: &mut Ui,
    album: &AlbumSummary,
    width: f32,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let cover_dim = (width - 20.0).clamp(96.0, 168.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, cover_dim + 68.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            tokens.surface_hover
        } else {
            tokens.card_bg
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, if resp.hovered() { tokens.border_strong } else { tokens.border }),
            egui::StrokeKind::Inside,
        );
    }

    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
    let cov = cover_box(
        &mut inner,
        covers,
        &album.cover_url,
        vec2(cover_dim, cover_dim),
        8,
        tokens,
    );
    if resp.hovered() {
        inner.painter().rect_filled(
            cov.rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(0, 0, 0, 95),
        );
        icons::paint_icon(
            inner.painter(),
            cov.rect.center(),
            22.0,
            Icon::Play,
            Color32::WHITE,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    inner.add_space(8.0);
    inner.add(
        egui::Label::new(fonts::rich_semibold(&album.name, 13.0, tokens.text))
            .selectable(false)
            .truncate(),
    );
    let sub = if album.artists.is_empty() {
        album.release_date.clone()
    } else {
        album.artists.join(", ")
    };
    inner.add(
        egui::Label::new(fonts::rich_regular(sub, 11.5, tokens.text_muted))
            .selectable(false)
            .truncate(),
    );

    if resp.clicked() {
        state.loading_detail = true;
        state.navigate(Route::Album(album.id.clone()));
        reqs.push(UiRequest::LoadAlbum(album.id.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn artist_card(
    ui: &mut Ui,
    id: &str,
    name: &str,
    image_url: &str,
    width: f32,
    state: &mut UiState,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
    let cover_dim = (width - 20.0).clamp(88.0, 152.0);
    let radius = (cover_dim * 0.5).round().min(255.0) as u8;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, cover_dim + 48.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            tokens.surface_hover
        } else {
            tokens.card_bg
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, if resp.hovered() { tokens.border_strong } else { tokens.border }),
            egui::StrokeKind::Inside,
        );
    }

    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
    cover_box(
        &mut inner,
        covers,
        image_url,
        vec2(cover_dim, cover_dim),
        radius,
        tokens,
    );
    inner.add_space(8.0);
    inner.add(
        egui::Label::new(fonts::rich_semibold(name, 13.0, tokens.text))
            .selectable(false)
            .truncate(),
    );

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() && !id.is_empty() {
        state.loading_detail = true;
        state.navigate(Route::Artist(id.to_owned()));
        reqs.push(UiRequest::LoadArtist(id.to_owned()));
    }
}
