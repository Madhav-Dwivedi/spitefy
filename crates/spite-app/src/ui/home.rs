use std::collections::HashSet;

use egui::scroll_area::ScrollBarVisibility;
use egui::{Color32, CornerRadius, Id, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use spite_engine::types::Track;
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::browse::{self, CardClick};
use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{
    AppData, LibraryTab, Route, UiAction, cover_box, format_ms, link_label, playlist_cover_url,
};

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ScrollArea::vertical()
        .id_salt("home_page_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Top Home header
            ui.horizontal(|ui| {
                ui.label(fonts::rich_semibold("Home", 26.0, tokens.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if controls::icon_btn(
                        ui,
                        Icon::Refresh,
                        15.0,
                        vec2(30.0, 30.0),
                        tokens.text_muted,
                        tokens.surface_hover,
                        None,
                        8.0,
                        "Refresh Home",
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshHome);
                    }
                });
            });
            ui.add_space(16.0);

            // 1. Speed Dial quick-access grid (Liked Songs + top playlists)
            draw_speed_dial(ui, data, covers, tokens, actions);
            if !data.saved_queues.is_empty() {
                ui.add_space(16.0);
                draw_continue_listening(ui, data, covers, tokens, actions);
            }
            ui.add_space(24.0);

            // 2. Quick Picks compact track grid
            draw_quick_picks(ui, data, covers, tokens, actions);

            // 3. Listen again (recent local history)
            if !data.recent_tracks.is_empty() {
                ui.add_space(24.0);
                let tracks = data.recent_tracks.clone();
                draw_shelf(
                    ui,
                    "home_shelf_recent",
                    "Listen again",
                    None,
                    tokens,
                    actions,
                    |ui, actions| {
                        for (idx, track) in tracks.iter().take(18).enumerate() {
                            let artist = track.artist_names.join(", ");
                            match browse::media_card_action(
                                ui,
                                &track.cover_url,
                                &track.name,
                                &artist,
                                8.0,
                                true,
                                covers,
                                tokens,
                            ) {
                                CardClick::Play | CardClick::Open => {
                                    actions.push(UiAction::PlayQueue {
                                        tracks: tracks.clone(),
                                        index: idx,
                                        context: "home:recent".to_owned(),
                                    });
                                }
                                CardClick::None => {}
                            }
                        }
                    },
                );
            }

            // 4. Your playlists shelf
            let playlists = data.flattened_playlists();
            if !playlists.is_empty() {
                ui.add_space(24.0);
                draw_shelf(
                    ui,
                    "home_shelf_playlists",
                    "Your playlists",
                    Some(Route::Library(LibraryTab::Playlists)),
                    tokens,
                    actions,
                    |ui, actions| {
                        for pl in playlists.iter().take(18) {
                            let cover = playlist_cover_url(pl);
                            let sub = if pl.owner.is_empty() {
                                "Playlist".to_owned()
                            } else {
                                pl.owner.clone()
                            };
                            match browse::media_card_action(
                                ui,
                                cover,
                                &pl.name,
                                &sub,
                                8.0,
                                true,
                                covers,
                                tokens,
                            ) {
                                CardClick::Play => actions.push(UiAction::PlayPlaylistById {
                                    id: pl.id.clone(),
                                    shuffle: false,
                                }),
                                CardClick::Open => {
                                    actions.push(UiAction::Navigate(Route::Playlist(pl.id.clone())))
                                }
                                CardClick::None => {}
                            }
                        }
                    },
                );
            }

            // 5. Followed artists shelf
            if !data.followed_artists.is_empty() {
                ui.add_space(24.0);
                let artists = data.followed_artists.clone();
                draw_shelf(
                    ui,
                    "home_shelf_artists",
                    "Followed artists",
                    Some(Route::Library(LibraryTab::Artists)),
                    tokens,
                    actions,
                    |ui, actions| {
                        for artist in artists.iter().take(18) {
                            if browse::media_card_action(
                                ui,
                                &artist.cover_url,
                                &artist.name,
                                "Artist",
                                74.0,
                                false,
                                covers,
                                tokens,
                            ) == CardClick::Open
                            {
                                actions.push(UiAction::Navigate(Route::Artist(artist.id.clone())));
                            }
                        }
                    },
                );
            }

            // 6. Recommended for you shelf
            if !data.home_recommendations.is_empty() || data.home_recs_loading {
                ui.add_space(24.0);
                if data.home_recommendations.is_empty() {
                    ui.label(fonts::rich_semibold("Recommended for you", 18.0, tokens.text));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(fonts::rich_regular(
                            "Loading recommendations",
                            12.5,
                            tokens.text_muted,
                        ));
                    });
                } else {
                    let recs = data.home_recommendations.clone();
                    draw_shelf(
                        ui,
                        "home_shelf_recs",
                        "Recommended for you",
                        None,
                        tokens,
                        actions,
                        |ui, actions| {
                            for (idx, track) in recs.iter().take(18).enumerate() {
                                let artist = track.artist_names.join(", ");
                                match browse::media_card_action(
                                    ui,
                                    &track.cover_url,
                                    &track.name,
                                    &artist,
                                    8.0,
                                    true,
                                    covers,
                                    tokens,
                                ) {
                                    CardClick::Play | CardClick::Open => {
                                        actions.push(UiAction::PlayQueue {
                                            tracks: recs.clone(),
                                            index: idx,
                                            context: "home:recommendations".to_owned(),
                                        });
                                    }
                                    CardClick::None => {}
                                }
                            }
                        },
                    );
                }
            }

            ui.add_space(16.0);
        });
}

enum SpeedDialKind {
    Liked,
    Playlist(String, String, String, String),
}

fn draw_speed_dial(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let playlists = data.flattened_playlists();
    let avail_w = ui.available_width();
    let cols: usize = if avail_w >= 1100.0 {
        4
    } else if avail_w >= 720.0 {
        3
    } else {
        2
    };
    let max_tiles = cols * 2;

    let mut tiles = Vec::with_capacity(max_tiles);
    tiles.push(SpeedDialKind::Liked);
    for pl in playlists.into_iter().take(max_tiles.saturating_sub(1)) {
        let cover = playlist_cover_url(&pl).to_owned();
        let sub = if pl.owner.is_empty() {
            "Playlist".to_owned()
        } else {
            pl.owner.clone()
        };
        tiles.push(SpeedDialKind::Playlist(pl.id, pl.name, sub, cover));
    }

    let gap = 10.0;
    let tile_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(160.0);

    for chunk in tiles.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_idx, tile) in chunk.iter().enumerate() {
                match tile {
                    SpeedDialKind::Liked => {
                        let sub = format!("{} tracks", data.liked_tracks.len());
                        match speed_dial_tile(
                            ui,
                            ("speed_dial_liked", col_idx),
                            tile_w,
                            None,
                            "Liked Songs",
                            &sub,
                            !data.liked_tracks.is_empty(),
                            covers,
                            tokens,
                        ) {
                            CardClick::Play => {
                                if !data.liked_tracks.is_empty() {
                                    actions.push(UiAction::PlayQueue {
                                        tracks: data.liked_tracks.clone(),
                                        index: 0,
                                        context: "liked".to_owned(),
                                    });
                                }
                            }
                            CardClick::Open => actions.push(UiAction::Navigate(Route::LikedSongs)),
                            CardClick::None => {}
                        }
                    }
                    SpeedDialKind::Playlist(id, name, sub, cover) => {
                        match speed_dial_tile(
                            ui,
                            ("speed_dial_pl", id.as_str()),
                            tile_w,
                            Some(cover.as_str()),
                            name,
                            sub,
                            true,
                            covers,
                            tokens,
                        ) {
                            CardClick::Play => actions.push(UiAction::PlayPlaylistById {
                                id: id.clone(),
                                shuffle: false,
                            }),
                            CardClick::Open => {
                                actions.push(UiAction::Navigate(Route::Playlist(id.clone())))
                            }
                            CardClick::None => {}
                        }
                    }
                }
            }
        });
        ui.add_space(gap);
    }
}

#[allow(clippy::too_many_arguments)]
fn speed_dial_tile(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    cover_url: Option<&str>,
    title: &str,
    subtitle: &str,
    can_play: bool,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
) -> CardClick {
    let tile_h = 64.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, tile_h), Sense::click());
    let mut play_clicked = false;
    let mut play_hovered = false;

    if ui.is_rect_visible(rect) {
        let pointer_in = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
        let hot = resp.hovered() || pointer_in;

        let bg = if hot { tokens.surface_hover } else { tokens.card_bg };
        ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );

        let thumb_rect = Rect::from_min_size(pos2(rect.left() + 4.0, rect.top() + 4.0), vec2(56.0, 56.0));
        if let Some(url) = cover_url {
            let mut thumb_ui = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
            cover_box(&mut thumb_ui, covers, url, vec2(56.0, 56.0), 7.0, tokens);
        } else {
            ui.painter()
                .rect_filled(thumb_rect, CornerRadius::same(7), tokens.surface);
            icons::paint_icon(
                ui.painter(),
                thumb_rect.center(),
                22.0,
                Icon::HeartFilled,
                tokens.accent,
            );
        }

        let play_reserve = if can_play && hot { 44.0 } else { 10.0 };
        let text_rect = Rect::from_min_max(
            pos2(thumb_rect.right() + 12.0, rect.top() + 12.0),
            pos2((rect.right() - play_reserve).max(thumb_rect.right() + 20.0), rect.bottom() - 8.0),
        );
        let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        text_ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(fonts::rich_semibold(title, 13.5, tokens.text))
                    .selectable(false)
                    .truncate(),
            );
            ui.add(
                egui::Label::new(fonts::rich_regular(subtitle, 12.0, tokens.text_muted))
                    .selectable(false)
                    .truncate(),
            );
        });

        if can_play && hot {
            let play_rect = Rect::from_center_size(
                pos2(rect.right() - 24.0, rect.center().y),
                vec2(34.0, 34.0),
            );
            let play_resp = ui.interact(play_rect, ui.scope_id().with(salt), Sense::click());
            play_hovered = play_resp.hovered();
            play_clicked = play_resp.clicked();
            let fill = if play_hovered {
                tokens.accent.gamma_multiply(1.08)
            } else {
                tokens.accent
            };
            ui.painter().circle_filled(play_rect.center(), 17.0, fill);
            icons::paint_icon(
                ui.painter(),
                play_rect.center(),
                14.0,
                Icon::Play,
                tokens.accent_fg,
            );
        }
    }

    if resp.hovered() || play_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if play_clicked {
        CardClick::Play
    } else if resp.clicked() {
        CardClick::Open
    } else {
        CardClick::None
    }
}

fn draw_quick_picks(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let mut picks: Vec<Track> = Vec::with_capacity(12);
    let mut seen = HashSet::new();
    for track in data.recent_tracks.iter().chain(data.liked_tracks.iter()) {
        if track.uri.is_empty() || track.unavailable {
            continue;
        }
        if seen.insert(track.uri.clone()) {
            picks.push(track.clone());
            if picks.len() == 12 {
                break;
            }
        }
    }

    if picks.is_empty() {
        if data.liked_loading || data.recent_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(fonts::rich_regular("Loading quick picks", 13.0, tokens.text_muted));
            });
        }
        return;
    }

    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold("Quick picks", 18.0, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if controls::secondary_btn(ui, Some(Icon::Play), "Play all", tokens).clicked() {
                actions.push(UiAction::PlayQueue {
                    tracks: picks.clone(),
                    index: 0,
                    context: "home:quick_picks".to_owned(),
                });
            }
        });
    });
    ui.add_space(10.0);

    let avail_w = ui.available_width();
    let cols: usize = if avail_w >= 1020.0 {
        3
    } else if avail_w >= 640.0 {
        2
    } else {
        1
    };
    let rows = (picks.len() + cols - 1) / cols;
    let gap_x = 14.0;
    let col_w = ((avail_w - gap_x * (cols as f32 - 1.0)) / cols as f32).max(200.0);

    for row in 0..rows.min(4) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap_x;
            for col in 0..cols {
                let idx = row + col * rows.min(4);
                let Some(track) = picks.get(idx) else {
                    continue;
                };
                if quick_pick_cell(ui, col_w, track, data, covers, tokens, actions) {
                    actions.push(UiAction::PlayQueue {
                        tracks: picks.clone(),
                        index: idx,
                        context: "home:quick_picks".to_owned(),
                    });
                }
            }
        });
        ui.add_space(2.0);
    }
}

fn quick_pick_cell(
    ui: &mut Ui,
    width: f32,
    track: &Track,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) -> bool {
    let is_current = !data.playback.current_uri.is_empty() && data.playback.current_uri == track.uri;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 54.0), Sense::click());
    let mut link_clicked = false;

    if ui.is_rect_visible(rect) {
        let hot = resp.hovered()
            || ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
        if is_current {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
        } else if hot {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface);
        }

        let inner = rect.shrink2(vec2(8.0, 6.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.horizontal_centered(|ui| {
            let art_resp = cover_box(ui, covers, &track.cover_url, vec2(42.0, 42.0), 6.0, tokens);
            if hot || is_current {
                ui.painter().rect_filled(
                    art_resp.rect,
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                );
                let icon = if is_current && data.playback.playing {
                    Icon::AudioLines
                } else {
                    Icon::Play
                };
                icons::paint_icon(
                    ui.painter(),
                    art_resp.rect.center(),
                    14.0,
                    icon,
                    if is_current { tokens.accent } else { Color32::WHITE },
                );
            }
            ui.add_space(10.0);

            let dur_reserve = 48.0;
            let text_w = (ui.available_width() - dur_reserve).max(60.0);
            ui.allocate_ui_with_layout(
                vec2(text_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let title_col = if is_current { tokens.accent } else { tokens.text };
                    ui.add(
                        egui::Label::new(fonts::rich_semibold(&track.name, 13.5, title_col))
                            .selectable(false)
                            .truncate(),
                    );
                    let artist_line = track.artist_names.join(", ");
                    if !track.artist_id.is_empty() {
                        if link_label(ui, &artist_line, tokens.text_muted, 12.0).clicked() {
                            actions.push(UiAction::Navigate(Route::Artist(track.artist_id.clone())));
                            link_clicked = true;
                        }
                    } else {
                        ui.add(
                            egui::Label::new(fonts::rich_regular(artist_line, 12.0, tokens.text_muted))
                                .selectable(false)
                                .truncate(),
                        );
                    }
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(fonts::rich_mono(
                    format_ms(track.duration_ms),
                    11.5,
                    tokens.text_faint,
                ));
            });
        });
    }

    if !track.unavailable {
        resp.context_menu(|ui| {
            browse::track_context_menu(ui, track, None, false, data, actions);
        });
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked() && !link_clicked
}

fn draw_continue_listening(
    ui: &mut Ui,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.label(fonts::rich_semibold("Continue listening", 16.0, tokens.text));
    ui.add_space(8.0);
    let avail_w = ui.available_width();
    let cols = if avail_w >= 1060.0 {
        4
    } else if avail_w >= 720.0 {
        3
    } else {
        2
    };
    let gap = 10.0;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(180.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (idx, entry) in data.saved_queues.iter().take(cols).enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(card_w, 58.0), Sense::click());
            let mut dismiss_clicked = false;
            if ui.is_rect_visible(rect) {
                let hot = resp.hovered()
                    || ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
                let bg = if hot { tokens.surface_hover } else { tokens.card_bg };
                ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0, tokens.border),
                    egui::StrokeKind::Inside,
                );

                let inner = rect.shrink2(vec2(8.0, 6.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                child.horizontal_centered(|ui| {
                    let cover_url = if !entry.cover_url.is_empty() {
                        entry.cover_url.as_str()
                    } else {
                        entry
                            .tracks
                            .get(entry.current_index)
                            .map_or("", |t| t.cover_url.as_str())
                    };
                    cover_box(ui, covers, cover_url, vec2(44.0, 44.0), 6.0, tokens);
                    ui.add_space(10.0);

                    let right_pad = if hot { 26.0 } else { 4.0 };
                    let text_w = (ui.available_width() - right_pad).max(60.0);
                    ui.allocate_ui_with_layout(
                        vec2(text_w, ui.available_height()),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let title = if entry.title.is_empty() {
                                "Saved session"
                            } else {
                                entry.title.as_str()
                            };
                            ui.add(
                                egui::Label::new(fonts::rich_semibold(title, 13.0, tokens.text))
                                    .selectable(false)
                                    .truncate(),
                            );
                            let track_num = entry.current_index.saturating_add(1).min(entry.tracks.len());
                            let sub = if entry.position_ms > 2_000 {
                                format!(
                                    "Track {track_num}/{} · {}",
                                    entry.tracks.len(),
                                    format_ms(entry.position_ms)
                                )
                            } else {
                                format!("Track {track_num}/{}", entry.tracks.len())
                            };
                            ui.add(
                                egui::Label::new(fonts::rich_regular(sub, 11.5, tokens.text_muted))
                                    .selectable(false)
                                    .truncate(),
                            );
                        },
                    );
                });

                if hot {
                    let close_rect = Rect::from_center_size(
                        pos2(rect.right() - 16.0, rect.center().y),
                        vec2(22.0, 22.0),
                    );
                    let close_resp = ui.interact(
                        close_rect,
                        ui.scope_id().with(("resume_dismiss", idx)),
                        Sense::click(),
                    );
                    if close_resp.hovered() {
                        ui.painter().rect_filled(
                            close_rect,
                            CornerRadius::same(6),
                            tokens.surface,
                        );
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    icons::paint_icon(
                        ui.painter(),
                        close_rect.center(),
                        10.0,
                        Icon::WinClose,
                        tokens.text_muted,
                    );
                    if close_resp.clicked() {
                        dismiss_clicked = true;
                        actions.push(UiAction::RemoveSavedQueue(idx));
                    }
                }
            }
            if resp.hovered() && !dismiss_clicked {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() && !dismiss_clicked {
                actions.push(UiAction::ResumeSavedQueue(idx));
            }
        }
    });
}

fn draw_shelf(
    ui: &mut Ui,
    shelf_id: &str,
    title: &str,
    see_all: Option<Route>,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
    add_cards: impl FnOnce(&mut Ui, &mut Vec<UiAction>),
) {
    let mem_id = Id::unique(("home_shelf_offset", shelf_id));
    let mut offset_x: f32 = ui.data_mut(|d| d.get_temp(mem_id)).unwrap_or(0.0);
    let step = 352.0;

    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold(title, 18.0, tokens.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if controls::icon_btn(
                ui,
                Icon::ChevronRight,
                14.0,
                vec2(28.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                8.0,
                "Scroll right",
            )
            .clicked()
            {
                offset_x += step;
            }
            if controls::icon_btn(
                ui,
                Icon::ChevronLeft,
                14.0,
                vec2(28.0, 28.0),
                if offset_x > 1.0 {
                    tokens.text_muted
                } else {
                    tokens.text_faint
                },
                tokens.surface_hover,
                None,
                8.0,
                "Scroll left",
            )
            .clicked()
            {
                offset_x = (offset_x - step).max(0.0);
            }
            if let Some(route) = see_all {
                ui.add_space(6.0);
                if link_label(ui, "See all", tokens.text_muted, 12.5).clicked() {
                    actions.push(UiAction::Navigate(route));
                }
            }
        });
    });
    ui.add_space(10.0);

    let out = ScrollArea::horizontal()
        .id_salt(shelf_id)
        .horizontal_scroll_offset(offset_x)
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                add_cards(ui, actions);
            });
        });

    let max_offset = (out.content_size.x - out.inner_rect.width()).max(0.0);
    let clamped = out.state.unclamped_offset().x.clamp(0.0, max_offset);
    ui.data_mut(|d| d.insert_temp(mem_id, clamped));
}
