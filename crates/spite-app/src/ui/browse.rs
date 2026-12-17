use egui::{
    Align, Color32, CornerRadius, Layout, Mesh, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    pos2, vec2,
};
use spite_engine::types::{Album, Artist, Playlist, Track};
use spite_visuals::theme::ThemeTokens;

use crate::images::CoverCache;

use super::controls;
use super::fonts;
use super::icons::{self, Icon};
use super::state::{
    AppData, Route, TrackSort, UiAction, cover_box, format_ms, link_label, playlist_cover_url,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardClick {
    None,
    Open,
    Play,
}

pub fn draw(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    match data.route.clone() {
        Route::LikedSongs => draw_liked_songs(ui, data, covers, tokens, actions),
        Route::LocalFiles => draw_local_files(ui, data, covers, tokens, actions),
        Route::Playlist(id) => draw_playlist(ui, &id, data, covers, tokens, actions),
        Route::Album(id) => draw_album(ui, &id, data, covers, tokens, actions),
        Route::Artist(id) => draw_artist(ui, &id, data, covers, tokens, actions),
        Route::Search(q) => draw_search(ui, &q, data, covers, tokens, actions),
        Route::Home | Route::Library(_) | Route::Settings => {
            unreachable!("route handled by top-level router")
        }
    }
}

fn paint_hero_wash(ui: &Ui, tint: Color32, height: f32, tokens: &ThemeTokens) {
    let top_left = ui.cursor().min;
    let w = ui.available_width();
    let rect = Rect::from_min_size(
        pos2(top_left.x - 24.0, top_left.y - 20.0),
        vec2(w + 48.0, height + 20.0),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let alpha = if tokens.dark { 46 } else { 24 };
    let top_col = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), alpha);
    let mid_col = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), alpha / 3);
    let bot_col = Color32::TRANSPARENT;

    let mid_y = rect.top() + rect.height() * 0.58;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(pos2(rect.left(), rect.top()), top_col);
    mesh.colored_vertex(pos2(rect.right(), rect.top()), top_col);
    mesh.colored_vertex(pos2(rect.left(), mid_y), mid_col);
    mesh.colored_vertex(pos2(rect.right(), mid_y), mid_col);
    mesh.colored_vertex(pos2(rect.left(), rect.bottom()), bot_col);
    mesh.colored_vertex(pos2(rect.right(), rect.bottom()), bot_col);
    mesh.add_triangle(0, 1, 3);
    mesh.add_triangle(0, 3, 2);
    mesh.add_triangle(2, 3, 5);
    mesh.add_triangle(2, 5, 4);
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn hero_tint(covers: &mut CoverCache, cover_url: &str, tokens: &ThemeTokens) -> Color32 {
    covers
        .get_processed_art(cover_url)
        .map(|art| art.accent)
        .unwrap_or(tokens.surface_hover)
}

fn draw_error_retry(ui: &mut Ui, err: &str, tokens: &ThemeTokens, actions: &mut Vec<UiAction>) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(fonts::rich_regular(err, 13.0, tokens.danger));
        if controls::secondary_btn(ui, Some(Icon::Refresh), "Retry", tokens).clicked() {
            actions.push(UiAction::RetryCurrentRoute);
        }
    });
}

fn draw_liked_songs(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    paint_hero_wash(ui, tokens.accent, 232.0, tokens);

    ui.horizontal_top(|ui| {
        let (art_rect, _) = ui.allocate_exact_size(vec2(200.0, 200.0), Sense::hover());
        ui.painter()
            .rect_filled(art_rect, CornerRadius::same(12), tokens.card_bg);
        ui.painter().rect_stroke(
            art_rect,
            CornerRadius::same(12),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
        icons::paint_icon(
            ui.painter(),
            art_rect.center(),
            64.0,
            Icon::HeartFilled,
            tokens.accent,
        );

        ui.add_space(24.0);
        ui.vertical(|ui| {
            ui.add_space(18.0);
            ui.label(fonts::rich_semibold("Collection", 12.5, tokens.text_muted));
            ui.add_space(4.0);
            ui.label(fonts::rich_semibold("Liked Songs", 32.0, tokens.text));
            ui.add_space(6.0);
            ui.label(fonts::rich_mono(
                format!("{} loaded tracks", data.liked_tracks.len()),
                12.5,
                tokens.text_muted,
            ));
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !data.liked_tracks.is_empty() {
                    if controls::accent_play_btn(ui, "Play", tokens).clicked() {
                        actions.push(UiAction::PlayQueue {
                            tracks: data.liked_tracks.clone(),
                            index: 0,
                            context: "liked".to_owned(),
                        });
                    }
                    if controls::secondary_btn(ui, Some(Icon::Shuffle), "Shuffle", tokens).clicked() {
                        actions.push(UiAction::SetShuffle(true));
                        actions.push(UiAction::PlayQueue {
                            tracks: data.liked_tracks.clone(),
                            index: 0,
                            context: "liked".to_owned(),
                        });
                    }
                }
                if data.liked_next_cursor.is_some()
                    && !data.liked_loading
                    && controls::secondary_btn(ui, None, "Load more", tokens).clicked()
                {
                    actions.push(UiAction::LoadMoreLikedSongs);
                }
            });
        });
    });
    ui.add_space(18.0);

    draw_liked_songs_body(ui, data, covers, tokens, actions);
}

pub fn draw_liked_songs_body(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    if data.liked_loading && data.liked_tracks.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular("Loading Liked Songs", 13.0, tokens.text_muted));
        });
        return;
    }
    if let Some(err) = &data.liked_error {
        draw_error_retry(ui, err, tokens, actions);
        return;
    }

    let visible = filter_and_sort_tracks(&data.liked_tracks, &data.list_filter, data.list_sort);
    draw_list_toolbar(ui, data, data.liked_tracks.len(), visible.len(), tokens);
    ui.add_space(10.0);

    if visible.is_empty() {
        let msg = if data.liked_tracks.is_empty() {
            "No Liked Songs found"
        } else {
            "No tracks match your filter"
        };
        ui.label(fonts::rich_regular(msg, 13.0, tokens.text_muted));
        return;
    }

    draw_track_table(
        ui,
        "liked_songs_table",
        &visible,
        data,
        covers,
        tokens,
        true,
        None,
        actions,
        |idx| UiAction::PlayQueue {
            tracks: visible.clone(),
            index: idx,
            context: "liked".to_owned(),
        },
    );
}

fn draw_local_files(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    paint_hero_wash(ui, tokens.accent, 232.0, tokens);

    ui.horizontal_top(|ui| {
        let (art_rect, _) = ui.allocate_exact_size(vec2(200.0, 200.0), Sense::hover());
        ui.painter()
            .rect_filled(art_rect, CornerRadius::same(12), tokens.card_bg);
        ui.painter().rect_stroke(
            art_rect,
            CornerRadius::same(12),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
        icons::paint_icon(
            ui.painter(),
            art_rect.center(),
            64.0,
            Icon::FolderOpen,
            tokens.accent,
        );

        ui.add_space(24.0);
        ui.vertical(|ui| {
            ui.add_space(18.0);
            ui.label(fonts::rich_semibold("Device", 12.5, tokens.text_muted));
            ui.add_space(4.0);
            ui.label(fonts::rich_semibold("Local Files", 32.0, tokens.text));
            ui.add_space(6.0);
            ui.label(fonts::rich_mono(
                format!("{} local tracks", data.local_tracks.len()),
                12.5,
                tokens.text_muted,
            ));
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !data.local_tracks.is_empty() {
                    if controls::accent_play_btn(ui, "Play", tokens).clicked() {
                        actions.push(UiAction::PlayQueue {
                            tracks: data.local_tracks.clone(),
                            index: 0,
                            context: "local".to_owned(),
                        });
                    }
                    if controls::secondary_btn(ui, Some(Icon::Shuffle), "Shuffle", tokens).clicked() {
                        actions.push(UiAction::SetShuffle(true));
                        actions.push(UiAction::PlayQueue {
                            tracks: data.local_tracks.clone(),
                            index: 0,
                            context: "local".to_owned(),
                        });
                    }
                }
                if controls::secondary_btn(ui, Some(Icon::Folder), "Add folder...", tokens).clicked() {
                    actions.push(UiAction::AddLocalFolder);
                }
                if controls::secondary_btn(ui, Some(Icon::Refresh), "Rescan", tokens).clicked() {
                    actions.push(UiAction::RescanLocalFiles);
                }
            });
        });
    });
    ui.add_space(18.0);

    draw_local_files_body(ui, data, covers, tokens, actions);
}

pub fn draw_local_files_body(
    ui: &mut Ui,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    if data.local_scanning && data.local_tracks.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(fonts::rich_regular("Scanning local music folders", 13.0, tokens.text_muted));
        });
        return;
    }

    if data.local_tracks.is_empty() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(fonts::rich_semibold("No local audio files indexed yet", 15.0, tokens.text));
            ui.label(fonts::rich_regular(
                "Add folders containing MP3, FLAC, M4A, OGG, or WAV files to browse and auto-match spotify:local: tracks in your playlists.",
                13.0,
                tokens.text_muted,
            ));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if controls::primary_btn(ui, Some(Icon::Folder), "Add folder...", tokens).clicked() {
                    actions.push(UiAction::AddLocalFolder);
                }
                if controls::secondary_btn(ui, None, "Use Windows Music folder", tokens).clicked() {
                    actions.push(UiAction::AddDefaultMusicFolder);
                }
            });
        });
        return;
    }

    let visible = filter_and_sort_tracks(&data.local_tracks, &data.list_filter, data.list_sort);
    draw_list_toolbar(ui, data, data.local_tracks.len(), visible.len(), tokens);
    ui.add_space(10.0);

    if visible.is_empty() {
        ui.label(fonts::rich_regular("No tracks match your filter", 13.0, tokens.text_muted));
        return;
    }

    draw_track_table(
        ui,
        "local_files_table",
        &visible,
        data,
        covers,
        tokens,
        true,
        None,
        actions,
        |idx| UiAction::PlayQueue {
            tracks: visible.clone(),
            index: idx,
            context: "local".to_owned(),
        },
    );
}

fn draw_playlist(
    ui: &mut Ui,
    id: &str,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let loading = data.loading_playlists.contains(id);
    let res = data.playlists.get(id).cloned();
    match res {
        None => {
            if let Some(pl) = data.playlist_meta.get(id).cloned() {
                let cover = playlist_cover_url(&pl);
                let tint = hero_tint(covers, cover, tokens);
                paint_hero_wash(ui, tint, 232.0, tokens);

                ui.horizontal_top(|ui| {
                    cover_box(ui, covers, cover, vec2(200.0, 200.0), 12.0, tokens);
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.add_space(14.0);
                        ui.label(fonts::rich_semibold("Playlist", 12.5, tokens.text_muted));
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(fonts::rich_semibold(&pl.name, 30.0, tokens.text))
                                .truncate(),
                        );
                        if !pl.description.is_empty() {
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(fonts::rich_regular(
                                    &pl.description,
                                    13.0,
                                    tokens.text_muted,
                                ))
                                .truncate(),
                            );
                        }
                        let meta_line = if pl.tracks_total > 0 {
                            format!("{} · {} tracks", pl.owner, pl.tracks_total)
                        } else {
                            pl.owner.clone()
                        };
                        if !meta_line.is_empty() {
                            ui.add_space(6.0);
                            ui.label(fonts::rich_regular(meta_line, 13.0, tokens.text_muted));
                        }
                    });
                });
                ui.add_space(18.0);
            }
            if loading || data.playlist_meta.contains_key(id) {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(fonts::rich_regular("Loading tracks...", 13.0, tokens.text_muted));
                });
            }
        }
        Some(Err(err)) => {
            draw_error_retry(ui, &err, tokens, actions);
        }
        Some(Ok(detail)) => {
            let pl = &detail.playlist;
            let cover = playlist_cover_url(pl);
            let tint = hero_tint(covers, cover, tokens);
            paint_hero_wash(ui, tint, 232.0, tokens);

            ui.horizontal_top(|ui| {
                cover_box(ui, covers, cover, vec2(200.0, 200.0), 12.0, tokens);
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    ui.label(fonts::rich_semibold("Playlist", 12.5, tokens.text_muted));
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(fonts::rich_semibold(&pl.name, 30.0, tokens.text))
                            .truncate(),
                    );
                    if !pl.description.is_empty() {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(fonts::rich_regular(
                                &pl.description,
                                13.0,
                                tokens.text_muted,
                            ))
                            .truncate(),
                        );
                    }
                    ui.add_space(6.0);
                    ui.label(fonts::rich_regular(
                        format!("{} · {} tracks", pl.owner, detail.tracks.len()),
                        13.0,
                        tokens.text_muted,
                    ));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if !detail.tracks.is_empty() {
                            let ctx_uri = format!("playlist:{}", pl.id);
                            if controls::accent_play_btn(ui, "Play", tokens).clicked() {
                                actions.push(UiAction::PlayPlaylistQueue {
                                    tracks: detail.tracks.to_vec(),
                                    index: 0,
                                    context: ctx_uri.clone(),
                                    shuffle: false,
                                });
                            }
                            if controls::secondary_btn(ui, Some(Icon::Shuffle), "Shuffle", tokens)
                                .clicked()
                            {
                                actions.push(UiAction::PlayPlaylistQueue {
                                    tracks: detail.tracks.to_vec(),
                                    index: 0,
                                    context: ctx_uri,
                                    shuffle: true,
                                });
                            }
                        }
                    });
                });
            });
            ui.add_space(18.0);

            let visible =
                filter_and_sort_tracks(&detail.tracks, &data.list_filter, data.list_sort);
            draw_list_toolbar(ui, data, detail.tracks.len(), visible.len(), tokens);
            ui.add_space(10.0);

            if visible.is_empty() {
                ui.label(fonts::rich_regular(
                    "No tracks match your filter",
                    13.0,
                    tokens.text_muted,
                ));
                return;
            }

            let ctx_uri = format!("playlist:{}", pl.id);
            draw_track_table(
                ui,
                ("playlist_table", id),
                &visible,
                data,
                covers,
                tokens,
                true,
                Some(id),
                actions,
                |idx| UiAction::PlayPlaylistQueue {
                    tracks: visible.clone(),
                    index: idx,
                    context: ctx_uri.clone(),
                    shuffle: false,
                },
            );
        }
    }
}

fn draw_album(
    ui: &mut Ui,
    id: &str,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let loading = data.loading_albums.contains(id);
    match data.albums.get(id) {
        None => {
            if loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(fonts::rich_regular("Loading album", 13.0, tokens.text_muted));
                });
            }
        }
        Some(Err(err)) => {
            draw_error_retry(ui, err, tokens, actions);
        }
        Some(Ok(detail)) => {
            let album = &detail.album;
            let tint = hero_tint(covers, &album.cover_url, tokens);
            paint_hero_wash(ui, tint, 232.0, tokens);

            ui.horizontal_top(|ui| {
                cover_box(ui, covers, &album.cover_url, vec2(200.0, 200.0), 12.0, tokens);
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.add_space(16.0);
                    ui.label(fonts::rich_semibold("Album", 12.5, tokens.text_muted));
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(fonts::rich_semibold(&album.name, 30.0, tokens.text))
                            .truncate(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let artist_name = album.artist_names.join(", ");
                        if let Some(aid) = album.artist_ids.first().filter(|s| !s.is_empty()) {
                            if link_label(ui, &artist_name, tokens.text, 13.5).clicked() {
                                actions.push(UiAction::Navigate(Route::Artist(aid.clone())));
                            }
                        } else {
                            ui.label(fonts::rich_regular(artist_name, 13.5, tokens.text));
                        }
                        if let Some(y) = album.year {
                            ui.label(fonts::rich_regular(format!("· {y}"), 13.0, tokens.text_muted));
                        }
                        ui.label(fonts::rich_regular(
                            format!("· {} tracks", detail.tracks.len()),
                            13.0,
                            tokens.text_muted,
                        ));
                    });
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if !detail.tracks.is_empty() {
                            let ctx_uri = format!("album:{}", album.id);
                            if controls::accent_play_btn(ui, "Play", tokens).clicked() {
                                actions.push(UiAction::PlayQueue {
                                    tracks: detail.tracks.clone(),
                                    index: 0,
                                    context: ctx_uri.clone(),
                                });
                            }
                            if controls::secondary_btn(ui, Some(Icon::Shuffle), "Shuffle", tokens)
                                .clicked()
                            {
                                actions.push(UiAction::SetShuffle(true));
                                actions.push(UiAction::PlayQueue {
                                    tracks: detail.tracks.clone(),
                                    index: 0,
                                    context: ctx_uri,
                                });
                            }
                        }
                    });
                });
            });
            ui.add_space(18.0);

            let ctx_uri = format!("album:{}", album.id);
            draw_track_table(
                ui,
                ("album_table", id),
                &detail.tracks,
                data,
                covers,
                tokens,
                false,
                None,
                actions,
                |idx| UiAction::PlayQueue {
                    tracks: detail.tracks.clone(),
                    index: idx,
                    context: ctx_uri.clone(),
                },
            );
        }
    }
}

fn draw_artist(
    ui: &mut Ui,
    id: &str,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    let loading = data.loading_artists.contains(id);
    match data.artists.get(id) {
        None => {
            if loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(fonts::rich_regular("Loading artist", 13.0, tokens.text_muted));
                });
            }
        }
        Some(Err(err)) => {
            draw_error_retry(ui, err, tokens, actions);
        }
        Some(Ok(detail)) => {
            let tint = hero_tint(covers, &detail.artist.cover_url, tokens);
            ScrollArea::vertical()
                .id_salt(("artist_page", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    paint_hero_wash(ui, tint, 212.0, tokens);
                    let artist = &detail.artist;
                    ui.horizontal_top(|ui| {
                        cover_box(ui, covers, &artist.cover_url, vec2(180.0, 180.0), 90.0, tokens);
                        ui.add_space(24.0);
                        ui.vertical(|ui| {
                            ui.add_space(16.0);
                            ui.label(fonts::rich_semibold("Artist", 12.5, tokens.text_muted));
                            ui.add_space(4.0);
                            ui.label(fonts::rich_semibold(&artist.name, 32.0, tokens.text));
                            if let Some(listeners) = detail
                                .overview
                                .as_ref()
                                .and_then(|o| o.monthly_listeners)
                            {
                                ui.add_space(6.0);
                                ui.label(fonts::rich_mono(
                                    format!("{} monthly listeners", format_count(listeners)),
                                    12.5,
                                    tokens.text_muted,
                                ));
                            }
                            ui.add_space(16.0);
                            if !detail.top_tracks.is_empty()
                                && controls::accent_play_btn(ui, "Play popular", tokens).clicked()
                            {
                                actions.push(UiAction::PlayQueue {
                                    tracks: detail.top_tracks.clone(),
                                    index: 0,
                                    context: format!("artist:{}", artist.id),
                                });
                            }
                        });
                    });

                    ui.add_space(24.0);
                    if !detail.top_tracks.is_empty() {
                        ui.label(fonts::rich_semibold("Popular", 18.0, tokens.text));
                        ui.add_space(8.0);
                        draw_table_header(ui, true, tokens);
                        for (idx, track) in detail.top_tracks.iter().take(10).enumerate() {
                            if track_row(ui, idx, track, data, covers, tokens, true, None, actions) {
                                actions.push(UiAction::PlayQueue {
                                    tracks: detail.top_tracks.clone(),
                                    index: idx,
                                    context: format!("artist:{}", artist.id),
                                });
                            }
                        }
                    }

                    if !detail.releases.albums.is_empty() {
                        ui.add_space(24.0);
                        ui.label(fonts::rich_semibold("Albums", 18.0, tokens.text));
                        ui.add_space(12.0);
                        album_cards_row(ui, &detail.releases.albums, covers, tokens, actions);
                    }
                    if !detail.releases.singles.is_empty() {
                        ui.add_space(24.0);
                        ui.label(fonts::rich_semibold("Singles & EPs", 18.0, tokens.text));
                        ui.add_space(12.0);
                        album_cards_row(ui, &detail.releases.singles, covers, tokens, actions);
                    }
                });
        }
    }
}

pub fn draw_list_toolbar(
    ui: &mut Ui,
    data: &mut AppData,
    total_count: usize,
    shown_count: usize,
    tokens: &ThemeTokens,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;

        let box_w = 224.0;
        let (box_rect, _) = ui.allocate_exact_size(vec2(box_w, 32.0), Sense::hover());
        ui.painter()
            .rect_filled(box_rect, CornerRadius::same(8), tokens.surface);
        ui.painter().rect_stroke(
            box_rect,
            CornerRadius::same(8),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );
        icons::paint_icon(
            ui.painter(),
            pos2(box_rect.left() + 14.0, box_rect.center().y),
            13.5,
            Icon::Filter,
            tokens.text_muted,
        );

        let right_pad = if data.list_filter.is_empty() { 10.0 } else { 28.0 };
        let edit_rect = Rect::from_min_max(
            pos2(box_rect.left() + 26.0, box_rect.top() + 7.0),
            pos2(box_rect.right() - right_pad, box_rect.bottom() - 5.0),
        );
        let mut edit_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        edit_ui.add(
            egui::TextEdit::singleline(&mut data.list_filter)
                .hint_text("Filter tracks...")
                .font(fonts::regular(12.5))
                .frame(egui::Frame::NONE)
                .desired_width(edit_rect.width()),
        );

        if !data.list_filter.is_empty() {
            let clear_rect = Rect::from_center_size(
                pos2(box_rect.right() - 15.0, box_rect.center().y),
                vec2(22.0, 22.0),
            );
            let mut clear_ui = ui.new_child(egui::UiBuilder::new().max_rect(clear_rect));
            if controls::icon_btn(
                &mut clear_ui,
                Icon::WinClose,
                11.0,
                vec2(22.0, 22.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Clear filter",
            )
            .clicked()
            {
                data.list_filter.clear();
            }

            ui.label(fonts::rich_mono(
                format!("{shown_count} of {total_count}"),
                11.5,
                tokens.text_faint,
            ));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(next_sort) = controls::segmented_control(
                ui,
                &[
                    (TrackSort::Default, "Order"),
                    (TrackSort::Title, "Title"),
                    (TrackSort::Artist, "Artist"),
                    (TrackSort::Duration, "Time"),
                ],
                data.list_sort,
                tokens,
            ) {
                data.list_sort = next_sort;
            }
        });
    });
}

fn filter_and_sort_tracks(tracks: &[Track], filter: &str, sort: TrackSort) -> Vec<Track> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<Track> = if needle.is_empty() {
        tracks.to_vec()
    } else {
        tracks
            .iter()
            .filter(|t| {
                t.name.to_lowercase().contains(&needle)
                    || t.album_name.to_lowercase().contains(&needle)
                    || t.artist_names
                        .iter()
                        .any(|a| a.to_lowercase().contains(&needle))
            })
            .cloned()
            .collect()
    };

    match sort {
        TrackSort::Default => {}
        TrackSort::Title => {
            out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        TrackSort::Artist => {
            out.sort_by(|a, b| {
                let aa = a
                    .artist_names
                    .first()
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                let ba = b
                    .artist_names
                    .first()
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                aa.cmp(&ba)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        TrackSort::Duration => {
            out.sort_by_key(|t| t.duration_ms);
        }
    }
    out
}

fn draw_search(
    ui: &mut Ui,
    query: &str,
    data: &mut AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.label(fonts::rich_semibold("Search", 24.0, tokens.text));
        ui.add_space(16.0);
        let edit = egui::TextEdit::singleline(&mut data.search_query)
            .hint_text("Search")
            .font(fonts::regular(13.5))
            .margin(egui::Margin::symmetric(12, 7))
            .desired_width(320.0);
        let resp = ui.add(edit);
        ui.add_space(8.0);
        if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            || controls::primary_btn(ui, Some(Icon::Search), "Search", tokens).clicked()
        {
            let q = data.search_query.trim().to_owned();
            if !q.is_empty() {
                actions.push(UiAction::Search(q));
            }
        }
    });
    ui.add_space(16.0);

    if query.trim().is_empty() {
        ui.label(fonts::rich_regular(
            "Find songs, albums, artists, and playlists",
            13.5,
            tokens.text_muted,
        ));
        return;
    }

    let loading = data.loading_searches.contains(query);
    match data.search_results.get(query) {
        None => {
            if loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(fonts::rich_regular(
                        format!("Searching for \"{query}\""),
                        13.0,
                        tokens.text_muted,
                    ));
                });
            }
        }
        Some(Err(err)) => {
            ui.label(fonts::rich_regular(err, 13.0, tokens.danger));
        }
        Some(Ok(res)) => {
            ScrollArea::vertical()
                .id_salt(("search_results", query))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !res.tracks.is_empty() {
                        ui.label(fonts::rich_semibold("Songs", 18.0, tokens.text));
                        ui.add_space(8.0);
                        draw_table_header(ui, true, tokens);
                        for (idx, track) in res.tracks.iter().take(12).enumerate() {
                            if track_row(ui, idx, track, data, covers, tokens, true, None, actions) {
                                actions.push(UiAction::PlayQueue {
                                    tracks: res.tracks.clone(),
                                    index: idx,
                                    context: format!("search:{query}"),
                                });
                            }
                        }
                    }

                    if !res.artists.is_empty() {
                        ui.add_space(24.0);
                        ui.label(fonts::rich_semibold("Artists", 18.0, tokens.text));
                        ui.add_space(12.0);
                        artist_cards_row(ui, &res.artists, covers, tokens, actions);
                    }

                    if !res.albums.is_empty() {
                        ui.add_space(24.0);
                        ui.label(fonts::rich_semibold("Albums", 18.0, tokens.text));
                        ui.add_space(12.0);
                        album_cards_row(ui, &res.albums, covers, tokens, actions);
                    }

                    if !res.playlists.is_empty() {
                        ui.add_space(24.0);
                        ui.label(fonts::rich_semibold("Playlists", 18.0, tokens.text));
                        ui.add_space(12.0);
                        playlist_cards_row(ui, &res.playlists, covers, tokens, actions);
                    }
                });
        }
    }
}

fn draw_table_header(ui: &mut Ui, show_album: bool, tokens: &ThemeTokens) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let inner = rect.shrink2(vec2(12.0, 0.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.horizontal_centered(|ui| {
            ui.allocate_ui_with_layout(
                vec2(36.0, ui.available_height()),
                Layout::centered_and_justified(egui::Direction::LeftToRight),
                |ui| {
                    ui.label(fonts::rich_mono("#", 11.5, tokens.text_faint));
                },
            );
            let title_w = if show_album {
                (ui.available_width() - 250.0).max(120.0)
            } else {
                (ui.available_width() - 80.0).max(120.0)
            };
            ui.allocate_ui_with_layout(
                vec2(title_w, ui.available_height()),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(fonts::rich_regular("Title", 12.0, tokens.text_faint));
                },
            );
            if show_album {
                let album_w = (ui.available_width() - 84.0).clamp(60.0, 220.0);
                ui.allocate_ui_with_layout(
                    vec2(album_w, ui.available_height()),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(fonts::rich_regular("Album", 12.0, tokens.text_faint));
                    },
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(fonts::rich_regular("Time", 12.0, tokens.text_faint));
            });
        });
        ui.painter().line_segment(
            [pos2(rect.left(), rect.bottom()), pos2(rect.right(), rect.bottom())],
            Stroke::new(1.0, tokens.border),
        );
    }
    ui.add_space(4.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_track_table(
    ui: &mut Ui,
    salt: impl egui::AsIdSalt,
    tracks: &[Track],
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    show_cover: bool,
    playlist_id: Option<&str>,
    actions: &mut Vec<UiAction>,
    on_play: impl Fn(usize) -> UiAction,
) {
    draw_table_header(ui, show_cover, tokens);
    let row_h = 48.0;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ScrollArea::vertical()
            .id_salt(salt)
            .auto_shrink([false, false])
            .show_rows(ui, row_h, tracks.len(), |ui, range| {
                for idx in range {
                    let track = &tracks[idx];
                    if track_row(ui, idx, track, data, covers, tokens, show_cover, playlist_id, actions) {
                        actions.push(on_play(idx));
                    }
                }
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn track_row(
    ui: &mut Ui,
    idx: usize,
    track: &Track,
    data: &AppData,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    show_cover: bool,
    playlist_id: Option<&str>,
    actions: &mut Vec<UiAction>,
) -> bool {
    let is_current = !data.playback.current_uri.is_empty() && data.playback.current_uri == track.uri;
    let is_skipped = playlist_id.is_some_and(|pid| {
        data.skipped_tracks
            .get(pid)
            .is_some_and(|set| set.contains(&track.uri))
    });
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    let mut link_clicked = false;

    if ui.is_rect_visible(rect) {
        if is_current {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface_hover);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, tokens.border),
                egui::StrokeKind::Inside,
            );
            // Signature 3px accent bar on active row
            let bar = egui::Rect::from_min_size(
                pos2(rect.left() + 1.0, rect.top() + 8.0),
                vec2(3.0, rect.height() - 16.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), tokens.accent);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), tokens.surface);
        }

        let inner = rect.shrink2(vec2(12.0, 4.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.horizontal_centered(|ui| {
            // Index / Play / Playing column (36px)
            let (num_rect, _) = ui.allocate_exact_size(vec2(36.0, ui.available_height()), Sense::hover());
            if resp.hovered() && !track.unavailable {
                icons::paint_icon(
                    ui.painter(),
                    num_rect.center(),
                    14.0,
                    Icon::Play,
                    if is_current { tokens.accent } else { tokens.text },
                );
            } else if is_current && data.playback.playing {
                icons::paint_icon(
                    ui.painter(),
                    num_rect.center(),
                    14.0,
                    Icon::AudioLines,
                    tokens.accent,
                );
            } else {
                ui.painter().text(
                    num_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", idx + 1),
                    fonts::mono(12.0),
                    if is_current { tokens.accent } else { tokens.text_faint },
                );
            }

            if show_cover {
                cover_box(ui, covers, &track.cover_url, vec2(40.0, 40.0), 6.0, tokens);
                ui.add_space(12.0);
            }

            let title_w = if show_cover && !track.album_name.is_empty() {
                (ui.available_width() - 250.0).max(120.0)
            } else {
                (ui.available_width() - 80.0).max(120.0)
            };
            ui.allocate_ui_with_layout(
                vec2(title_w, ui.available_height()),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let title_color = if track.unavailable || is_skipped {
                        tokens.text_faint
                    } else if is_current {
                        tokens.accent
                    } else {
                        tokens.text
                    };
                    let mut title_rt = RichText::new(&track.name)
                        .font(fonts::semibold(14.0))
                        .color(title_color);
                    if is_skipped {
                        title_rt = title_rt.strikethrough();
                    }
                    ui.add(
                        egui::Label::new(title_rt)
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
                            egui::Label::new(fonts::rich_regular(
                                artist_line,
                                12.0,
                                tokens.text_muted,
                            ))
                            .selectable(false)
                            .truncate(),
                        );
                    }
                },
            );

            if show_cover && !track.album_name.is_empty() {
                let album_w = (ui.available_width() - 84.0).clamp(60.0, 220.0);
                ui.allocate_ui_with_layout(
                    vec2(album_w, ui.available_height()),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if !track.album_id.is_empty() {
                            if link_label(ui, &track.album_name, tokens.text_muted, 12.5).clicked() {
                                actions.push(UiAction::Navigate(Route::Album(track.album_id.clone())));
                                link_clicked = true;
                            }
                        } else {
                            ui.add(
                                egui::Label::new(fonts::rich_regular(
                                    &track.album_name,
                                    12.5,
                                    tokens.text_muted,
                                ))
                                .selectable(false)
                                .truncate(),
                            );
                        }
                    },
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(fonts::rich_mono(
                    format_ms(track.duration_ms),
                    12.0,
                    tokens.text_muted,
                ));
                if is_skipped {
                    ui.add_space(8.0);
                    ui.label(fonts::rich_mono("SKIP", 10.5, tokens.text_faint));
                }
                if track.is_local {
                    ui.add_space(8.0);
                    if track.local_path.is_none() {
                        if controls::secondary_btn(ui, None, "Relink", tokens).clicked() {
                            link_clicked = true;
                            actions.push(UiAction::RelinkLocalTrack(track.uri.clone()));
                        }
                    } else {
                        ui.label(fonts::rich_mono("LOCAL", 10.5, tokens.text_faint));
                    }
                }
            });
        });
    }

    if !track.unavailable {
        resp.context_menu(|ui| {
            track_context_menu(ui, track, playlist_id, is_skipped, data, actions);
        });
    }

    if resp.hovered() && !track.unavailable {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked() && !link_clicked && !track.unavailable
}

pub fn track_context_menu(
    ui: &mut Ui,
    track: &Track,
    playlist_id: Option<&str>,
    is_skipped: bool,
    data: &AppData,
    actions: &mut Vec<UiAction>,
) {
    ui.set_min_width(180.0);
    if ui.button("Play next").clicked() {
        actions.push(UiAction::PlayNext(track.clone()));
        ui.close();
    }
    if ui.button("Add to queue").clicked() {
        actions.push(UiAction::AddToQueue(track.clone()));
        ui.close();
    }
    if data.personal_api.connected && !track.is_local && !track.uri.is_empty() {
        let is_saved = data.saved_uris.get(&track.uri).copied().unwrap_or(false);
        let label = if is_saved {
            "Remove from Liked Songs"
        } else {
            "Save to Liked Songs"
        };
        if ui.button(label).clicked() {
            actions.push(UiAction::ToggleSaved {
                uri: track.uri.clone(),
                saved: !is_saved,
            });
            ui.close();
        }
    }
    if let Some(pid) = playlist_id {
        ui.separator();
        let label = if is_skipped {
            "Unskip in this playlist"
        } else {
            "Skip in this playlist"
        };
        if ui.button(label).clicked() {
            actions.push(UiAction::ToggleSkipInPlaylist {
                playlist_id: pid.to_owned(),
                track_uri: track.uri.clone(),
            });
            ui.close();
        }
    }
    if !track.artist_id.is_empty() || !track.album_id.is_empty() {
        ui.separator();
        if !track.artist_id.is_empty() && ui.button("Go to artist").clicked() {
            actions.push(UiAction::Navigate(Route::Artist(track.artist_id.clone())));
            ui.close();
        }
        if !track.album_id.is_empty() && ui.button("Go to album").clicked() {
            actions.push(UiAction::Navigate(Route::Album(track.album_id.clone())));
            ui.close();
        }
    }
    if track.is_local {
        ui.separator();
        if ui.button("Relink local file...").clicked() {
            actions.push(UiAction::RelinkLocalTrack(track.uri.clone()));
            ui.close();
        }
    }
}

fn album_cards_row(
    ui: &mut Ui,
    albums: &[Album],
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for album in albums.iter().take(18) {
            let sub = match album.year {
                Some(y) if !album.artist_names.is_empty() => {
                    format!("{y} · {}", album.artist_names.join(", "))
                }
                Some(y) => y.to_string(),
                None => album.artist_names.join(", "),
            };
            if media_card_action(ui, &album.cover_url, &album.name, &sub, 8.0, false, covers, tokens)
                == CardClick::Open
            {
                actions.push(UiAction::Navigate(Route::Album(album.id.clone())));
            }
        }
    });
}

fn artist_cards_row(
    ui: &mut Ui,
    artists: &[Artist],
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for artist in artists.iter().take(12) {
            if media_card_action(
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
    });
}

fn playlist_cards_row(
    ui: &mut Ui,
    playlists: &[Playlist],
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for pl in playlists.iter().take(12) {
            let cover = playlist_cover_url(pl);
            let sub = if pl.owner.is_empty() {
                "Playlist".to_owned()
            } else {
                pl.owner.clone()
            };
            match media_card_action(ui, cover, &pl.name, &sub, 8.0, true, covers, tokens) {
                CardClick::Play => actions.push(UiAction::PlayPlaylistById {
                    id: pl.id.clone(),
                    shuffle: false,
                }),
                CardClick::Open => actions.push(UiAction::Navigate(Route::Playlist(pl.id.clone()))),
                CardClick::None => {}
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn media_card_action(
    ui: &mut Ui,
    cover_url: &str,
    title: &str,
    subtitle: &str,
    cover_rounding: f32,
    show_play_btn: bool,
    covers: &mut CoverCache,
    tokens: &ThemeTokens,
) -> CardClick {
    let card_size = vec2(164.0, 218.0);
    let (rect, resp) = ui.allocate_exact_size(card_size, Sense::click());
    let mut play_clicked = false;
    let mut play_hovered = false;

    if ui.is_rect_visible(rect) {
        let art_rect = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 8.0), vec2(148.0, 148.0));
        let play_rect =
            Rect::from_center_size(pos2(art_rect.right() - 25.0, art_rect.bottom() - 25.0), vec2(38.0, 38.0));

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let pointer_in_card = pointer_pos.is_some_and(|p| rect.contains(p));
        let card_hot = resp.hovered() || pointer_in_card;

        let bg = if card_hot {
            tokens.surface_hover
        } else {
            tokens.card_bg
        };
        ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0, tokens.border),
            egui::StrokeKind::Inside,
        );

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
        child.vertical(|ui| {
            cover_box(ui, covers, cover_url, vec2(148.0, 148.0), cover_rounding, tokens);
            ui.add_space(8.0);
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

        if show_play_btn && card_hot {
            let play_resp = ui.interact(
                play_rect,
                ui.scope_id().with(("card_play", title, subtitle, rect.left() as i32, rect.top() as i32)),
                Sense::click(),
            );
            play_hovered = play_resp.hovered();
            play_clicked = play_resp.clicked();
            let btn_bg = if play_hovered {
                tokens.accent.gamma_multiply(1.08)
            } else {
                tokens.accent
            };
            ui.painter()
                .circle_filled(play_rect.center() + vec2(0.0, 2.0), 19.0, Color32::from_rgba_unmultiplied(0, 0, 0, 90));
            ui.painter().circle_filled(play_rect.center(), 18.0, btn_bg);
            icons::paint_icon(
                ui.painter(),
                play_rect.center(),
                15.0,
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

fn format_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}
