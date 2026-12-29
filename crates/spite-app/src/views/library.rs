//! Library view with responsive card grids, Liked Songs table, and playlist pinning.

use egui::{Color32, Ui, vec2};
use spite_core::PlaybackStatus;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, LibraryTab, Route, TrackDrag, TrackSort, UiState};
use crate::theme;
use crate::views::{arrive, home, widgets};

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    widgets::row_centered(ui, 36.0, |ui| {
        ui.label(fonts::rich_bold("Your Library", 26.0, theme::text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().interact_size.y = 34.0;
            if widgets::secondary_btn(ui, "+ Smart Playlist").clicked() {
                state.smart_playlist_draft = spite_core::SmartPlaylistSpec {
                    id: String::new(),
                    name: String::new(),
                    match_mode: spite_core::MatchMode::All,
                    rules: vec![spite_core::SmartRule::MinPlayCount { count: 2 }],
                    limit: Some(50),
                };
                state.smart_playlist_limit_input = "50".to_owned();
                state.smart_playlist_modal_open = true;
            }
            if state.app.auth.connected {
                if widgets::secondary_btn(ui, "Refresh").clicked() {
                    state.loading_library = true;
                    reqs.push(UiRequest::LoadLibrary);
                }
                if widgets::primary_btn(ui, "+ New Playlist", accent).clicked() {
                    state.new_playlist_name.clear();
                    state.new_playlist_desc.clear();
                    state.new_playlist_public = false;
                    state.create_playlist_open = true;
                }
            }
        });
    });
    ui.add_space(12.0);

    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (tab, label) in [
            (LibraryTab::Playlists, "Playlists"),
            (LibraryTab::SavedTracks, "Liked Songs"),
            (LibraryTab::SavedAlbums, "Albums"),
            (LibraryTab::FollowedArtists, "Artists"),
            (LibraryTab::LocalFiles, "Local Files"),
        ] {
            if widgets::chip(ui, label, state.library_tab == tab, accent).clicked() {
                state.library_tab = tab;
            }
        }
    });
    ui.add_space(16.0);

    if state.library_tab == LibraryTab::LocalFiles {
        draw_local_files(ui, state, covers, accent, reqs);
        return;
    }

    if !state.app.auth.connected {
        home::empty_panel(ui, "Sign in with Spotify to browse your Spotify library, or switch to Local Files to play local audio.");
        return;
    }

    if state.loading_library && !state.library_loaded {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Loading your library…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    let now = state.last_frame;
    let entered = state.page_changed_secs;
    let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    match state.library_tab {
        LibraryTab::Playlists => {
            if !state.smart_playlists_loaded {
                reqs.push(UiRequest::LoadSmartPlaylists);
            }
            if !state.smart_playlists.is_empty() {
                draw_smart_playlists_section(
                    ui,
                    state,
                    covers,
                    accent,
                    &current_uri,
                    is_playing,
                    reqs,
                );
                ui.add_space(16.0);
            }
            if state.library.playlists.is_empty() {
                home::empty_panel(ui, "No playlists found in your library.");
                return;
            }
            let pls: Vec<_> = state
                .library
                .playlists
                .iter()
                .filter(|p| widgets::matches_filter(&filter, &[&p.name, &p.owner_name]))
                .cloned()
                .collect();
            if pls.is_empty() {
                home::empty_panel(ui, &format!("No playlists match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 150.0, 12.0);
            for (row_idx, chunk) in pls.chunks(cols).enumerate() {
                let _ = arrive::step(ui, entered, now, row_idx);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for pl in chunk {
                        let pinned = state.is_pinned(&pl.id);
                        let sub = if pinned {
                            format!("Pinned · {} tracks", pl.track_count)
                        } else {
                            format!("{} tracks", pl.track_count)
                        };
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_pl", &pl.id),
                            card_w,
                            &pl.name,
                            &sub,
                            &pl.cover_url,
                            false,
                            playing_ctx == pl.uri,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Playlist(pl.id.clone()));
                            reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Playlist(pl.clone()),
                            );
                        }
                    }
                });
                ui.add_space(12.0);
            }
            if state.library.playlists.len() < state.library.playlists_total as usize {
                let lbl = if state.loading_more {
                    "Loading more playlists…".to_owned()
                } else {
                    format!(
                        "Load more ({} / {})",
                        state.library.playlists.len(),
                        state.library.playlists_total
                    )
                };
                if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
                    state.loading_more = true;
                    reqs.push(UiRequest::LoadPlaylistsMore {
                        offset: state.library.playlists.len() as u32,
                    });
                }
            }
        }
        LibraryTab::SavedTracks => {
            if state.library.saved_tracks.is_empty() {
                home::empty_panel(ui, "No liked songs found.");
                return;
            }
            let mut tracks: Vec<_> = state
                .library
                .saved_tracks
                .iter()
                .filter(|t| {
                    widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name])
                })
                .cloned()
                .collect();
            if tracks.is_empty() {
                home::empty_panel(ui, &format!("No liked songs match \"{filter}\"."));
                return;
            }
            widgets::track_sort_chips(ui, &mut state.liked_sort, accent);
            ui.add_space(6.0);
            if state.liked_sort != TrackSort::Default {
                widgets::sort_tracks(&mut tracks, state.liked_sort, |t| {
                    (
                        &t.name,
                        t.artists.first().map(String::as_str).unwrap_or(""),
                        &t.album_name,
                        t.duration_ms,
                    )
                });
            }
            let uris: Vec<String> = tracks.iter().map(|t| t.uri.clone()).collect();
            let width = ui.available_width();
            if !ui.ctx().egui_wants_keyboard_input() {
                if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
                    state.track_selection.select_all(tracks.len());
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape))
                    && !state.track_selection.is_empty()
                {
                    state.track_selection.clear();
                }
            }
            if state.track_selection.len() >= 2 {
                let choice =
                    widgets::bulk_action_bar(ui, state.track_selection.len(), accent, false);
                let selected_tracks: Vec<spite_core::TrackRef> = state
                    .track_selection
                    .selected
                    .iter()
                    .filter_map(|&i| tracks.get(i).cloned())
                    .collect();
                if choice.play_next {
                    for tr in selected_tracks.iter().rev() {
                        reqs.push(UiRequest::PlayNext(tr.clone()));
                    }
                    state.set_toast(format!(
                        "Added {} track(s) to Up Next.",
                        selected_tracks.len()
                    ));
                    state.track_selection.clear();
                } else if choice.add_to_queue {
                    for tr in &selected_tracks {
                        reqs.push(UiRequest::AddToQueue(tr.uri.clone()));
                    }
                    state.set_toast(format!("Queued {} track(s).", selected_tracks.len()));
                    state.track_selection.clear();
                } else if choice.clear {
                    state.track_selection.clear();
                }
                ui.add_space(6.0);
            }
            for (idx, tr) in tracks.iter().enumerate() {
                let is_cur = tr.uri == current_uri;
                let row = widgets::track_row(
                    ui,
                    covers,
                    ("lib_tr", idx, &tr.uri),
                    width,
                    Some(idx),
                    &tr.cover_url,
                    &tr.name,
                    &tr.artist_line(),
                    (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                    tr.duration_ms,
                    is_cur,
                    is_playing,
                    state.saved_track_ids.contains(&tr.id),
                    accent,
                    true,
                );
                widgets::paint_row_selection(
                    ui,
                    row.rect,
                    state.track_selection.contains(idx),
                    accent,
                );
                if row.drag_started {
                    let dragged = if state.track_selection.contains(idx)
                        && state.track_selection.len() > 1
                    {
                        state
                            .track_selection
                            .selected
                            .iter()
                            .filter_map(|&i| tracks.get(i).cloned())
                            .collect()
                    } else {
                        vec![tr.clone()]
                    };
                    state.track_drag = Some(TrackDrag {
                        label: tr.name.clone(),
                        tracks: dragged,
                    });
                }
                let (mod_ctrl, mod_shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
                if row.play {
                    if mod_ctrl || mod_shift {
                        state.track_selection.handle_click(idx, mod_ctrl, mod_shift);
                    } else if is_cur {
                        if is_playing {
                            reqs.push(UiRequest::Pause);
                        } else {
                            reqs.push(UiRequest::Play);
                        }
                    } else {
                        reqs.push(UiRequest::PlayTrackList {
                            uris: uris.clone(),
                            start_index: idx,
                        });
                    }
                } else if row.toggle_save && !tr.id.is_empty() {
                    reqs.push(UiRequest::ToggleSaveTrack(tr.id.clone()));
                } else if row.artist_clicked
                    && let Some(aid) = tr.artist_ids.first().filter(|s| !s.is_empty())
                {
                    state.loading_detail = true;
                    state.navigate(Route::Artist(aid.clone()));
                    reqs.push(UiRequest::LoadArtist(aid.clone()));
                } else if row.album_clicked && !tr.album_id.is_empty() {
                    state.loading_detail = true;
                    state.navigate(Route::Album(tr.album_id.clone()));
                    reqs.push(UiRequest::LoadAlbum(tr.album_id.clone()));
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
            if state.library.saved_tracks.len() < state.library.saved_tracks_total as usize {
                ui.add_space(10.0);
                let lbl = if state.loading_more {
                    "Loading more liked songs…".to_owned()
                } else {
                    format!(
                        "Load more ({} / {})",
                        state.library.saved_tracks.len(),
                        state.library.saved_tracks_total
                    )
                };
                if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
                    state.loading_more = true;
                    reqs.push(UiRequest::LoadSavedTracksMore {
                        offset: state.library.saved_tracks.len() as u32,
                    });
                }
            }
        }
        LibraryTab::SavedAlbums => {
            if state.library.saved_albums.is_empty() {
                home::empty_panel(ui, "No saved albums found.");
                return;
            }
            let albums: Vec<_> = state
                .library
                .saved_albums
                .iter()
                .filter(|a| widgets::matches_filter(&filter, &[&a.name, &a.artists.join(" ")]))
                .cloned()
                .collect();
            if albums.is_empty() {
                home::empty_panel(ui, &format!("No saved albums match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 150.0, 12.0);
            for chunk in albums.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for alb in chunk {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_alb", &alb.id),
                            card_w,
                            &alb.name,
                            &alb.artists.join(", "),
                            &alb.cover_url,
                            false,
                            playing_ctx == alb.uri,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(alb.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Album(alb.id.clone()));
                            reqs.push(UiRequest::LoadAlbum(alb.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Album(alb.clone()),
                            );
                        }
                    }
                });
                ui.add_space(12.0);
            }
            if state.library.saved_albums.len() < state.library.saved_albums_total as usize {
                let lbl = if state.loading_more {
                    "Loading more albums…".to_owned()
                } else {
                    format!(
                        "Load more ({} / {})",
                        state.library.saved_albums.len(),
                        state.library.saved_albums_total
                    )
                };
                if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
                    state.loading_more = true;
                    reqs.push(UiRequest::LoadSavedAlbumsMore {
                        offset: state.library.saved_albums.len() as u32,
                    });
                }
            }
        }
        LibraryTab::FollowedArtists => {
            if state.library.followed_artists.is_empty() {
                home::empty_panel(ui, "No followed artists found.");
                return;
            }
            let artists: Vec<_> = state
                .library
                .followed_artists
                .iter()
                .filter(|a| widgets::matches_filter(&filter, &[&a.name]))
                .cloned()
                .collect();
            if artists.is_empty() {
                home::empty_panel(ui, &format!("No followed artists match \"{filter}\"."));
                return;
            }
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 138.0, 12.0);
            for chunk in artists.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for artist in chunk {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("lib_art", &artist.id),
                            card_w,
                            &artist.name,
                            "Artist",
                            &artist.image_url,
                            true,
                            playing_ctx == artist.uri,
                            accent,
                        );
                        if card.play {
                            reqs.push(UiRequest::PlayUri(artist.uri.clone()));
                        } else if card.open {
                            state.loading_detail = true;
                            state.navigate(Route::Artist(artist.id.clone()));
                            reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                        } else if card.menu {
                            let pos = card
                                .menu_pos
                                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                                .unwrap_or(ui.cursor().min);
                            state.open_context_menu(
                                ui.ctx(),
                                pos,
                                ContextMenuTarget::Artist(artist.clone()),
                            );
                        }
                    }
                });
                ui.add_space(12.0);
            }
            if let Some(after) = state.library.artists_next_after.clone() {
                let lbl = if state.loading_more {
                    "Loading more artists…".to_owned()
                } else {
                    "Load more artists".to_owned()
                };
                if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
                    state.loading_more = true;
                    reqs.push(UiRequest::LoadFollowedArtistsMore { after });
                }
            }
        }
        LibraryTab::LocalFiles => {}
    }
}

fn draw_local_files(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    if !state.local_loaded && !state.local_scan_loading {
        state.local_scan_loading = true;
        reqs.push(UiRequest::ScanLocalFiles);
    }

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    let mut tracks: Vec<_> = state
        .local_tracks
        .iter()
        .filter(|t| widgets::matches_filter(&filter, &[&t.name, &t.artist_line(), &t.album_name]))
        .cloned()
        .collect();
    if state.local_sort != TrackSort::Default {
        widgets::sort_tracks(&mut tracks, state.local_sort, |t| {
            (
                &t.name,
                t.artists.first().map(String::as_str).unwrap_or(""),
                &t.album_name,
                t.duration_ms,
            )
        });
    }

    egui::Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(egui::Stroke::new(1.0, theme::glass(0.09)))
        .corner_radius(egui::CornerRadius::same(theme::panel_radius()))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            widgets::row_wrapped_centered(ui, 36.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let input_w = (ui.available_width() - 310.0).clamp(180.0, 420.0);
                let r = widgets::text_input(
                    ui,
                    &mut state.local_dir_input,
                    input_w,
                    "Add music folder path (e.g. D:\\Music\\FLAC)",
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (widgets::secondary_btn(ui, "+ Add Folder").clicked() || enter)
                    && !state.local_dir_input.trim().is_empty()
                {
                    let dir = state.local_dir_input.trim().to_owned();
                    state.local_dir_input.clear();
                    state.local_scan_loading = true;
                    reqs.push(UiRequest::AddLocalMusicDir(dir));
                }
                let rescan_label = if state.local_scan_loading {
                    "Scanning…"
                } else {
                    "Rescan"
                };
                if widgets::secondary_btn(ui, rescan_label).clicked() && !state.local_scan_loading {
                    state.local_scan_loading = true;
                    reqs.push(UiRequest::ScanLocalFiles);
                }
                if !tracks.is_empty() && widgets::primary_btn(ui, "Play All", accent).clicked() {
                    reqs.push(UiRequest::PlayLocalTracks {
                        tracks: tracks.clone(),
                        start_index: 0,
                    });
                }
            });

            if !state.app.settings.local_music_dirs.is_empty() {
                ui.add_space(10.0);
                let dirs = state.app.settings.local_music_dirs.clone();
                widgets::row_wrapped_centered(ui, 30.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    ui.label(fonts::rich_regular("Folders:", 12.5, theme::text_dim()));
                    for dir in &dirs {
                        egui::Frame::NONE
                            .fill(theme::glass(0.07))
                            .stroke(egui::Stroke::new(1.0, theme::glass(0.11)))
                            .corner_radius(egui::CornerRadius::same(14))
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(fonts::rich_mono(dir, 11.5, theme::text()));
                                    if widgets::ghost_icon_btn(
                                        ui,
                                        crate::fonts::icon::X,
                                        12.0,
                                        18.0,
                                        "Remove folder",
                                    )
                                    .clicked()
                                    {
                                        state.local_scan_loading = true;
                                        reqs.push(UiRequest::RemoveLocalMusicDir(dir.clone()));
                                    }
                                });
                            });
                    }
                });
            }

            ui.add_space(8.0);
            ui.label(fonts::rich_regular(
                format!(
                    "{} track(s) indexed · Supports FLAC, MP3, OGG, WAV, M4A, AAC · Embedded cover art & Gapless local audio engine",
                    state.local_tracks.len()
                ),
                12.0,
                theme::text_faint(),
            ));
        });

    ui.add_space(12.0);

    if state.local_scan_loading && state.local_tracks.is_empty() {
        widgets::row_centered(ui, 24.0, |ui| {
            let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
            widgets::paint_loader(ui, r.center(), 8.0, accent);
            ui.add_space(6.0);
            ui.label(fonts::rich_regular(
                "Scanning local audio folders…",
                13.5,
                theme::text_dim(),
            ));
        });
        return;
    }

    if state.local_tracks.is_empty() {
        home::empty_panel(
            ui,
            "No local audio tracks indexed yet. Add a folder containing FLAC, MP3, OGG, WAV, M4A, or AAC files above.",
        );
        return;
    }

    if tracks.is_empty() {
        home::empty_panel(ui, &format!("No local tracks match \"{filter}\"."));
        return;
    }

    widgets::row_wrapped_centered(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        for (idx, label) in [
            (0u8, "Tracks"),
            (1u8, "Albums"),
            (2u8, "Artists"),
            (3u8, "Folders"),
        ] {
            if widgets::chip(ui, label, state.local_sub_tab == idx, accent).clicked() {
                state.local_sub_tab = idx;
                state.local_group_filter = None;
            }
        }
        if let Some(ref group) = state.local_group_filter.clone() {
            ui.add_space(6.0);
            if widgets::secondary_btn(ui, &format!("✕ {group}")).clicked() {
                state.local_group_filter = None;
            }
        }
    });
    ui.add_space(8.0);

    if state.local_sub_tab != 0 && state.local_group_filter.is_none() {
        let mut groups: std::collections::BTreeMap<String, Vec<spite_core::TrackRef>> =
            std::collections::BTreeMap::new();
        for tr in &tracks {
            let key = match state.local_sub_tab {
                1 => {
                    if tr.album_name.trim().is_empty() {
                        "Unknown Album".to_owned()
                    } else {
                        tr.album_name.clone()
                    }
                }
                2 => tr
                    .artists
                    .first()
                    .filter(|a| !a.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| "Unknown Artist".to_owned()),
                _ => match &tr.source {
                    spite_core::TrackSource::Local(p) => p
                        .parent()
                        .map(|d| d.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Local".to_owned()),
                    spite_core::TrackSource::Spotify => "Spotify".to_owned(),
                },
            };
            groups.entry(key).or_default().push(tr.clone());
        }
        for (name, group_tracks) in groups {
            egui::Frame::NONE
                .fill(theme::glass(0.05))
                .stroke(egui::Stroke::new(1.0, theme::glass(0.09)))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    widgets::row_centered(ui, 30.0, |ui| {
                        ui.label(fonts::rich_semibold(&name, 13.5, theme::text()));
                        ui.label(fonts::rich_regular(
                            format!("· {} track(s)", group_tracks.len()),
                            12.0,
                            theme::text_dim(),
                        ));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if widgets::primary_btn(ui, "Play", accent).clicked() {
                                reqs.push(UiRequest::PlayLocalTracks {
                                    tracks: group_tracks.clone(),
                                    start_index: 0,
                                });
                            }
                            if widgets::secondary_btn(ui, "Open").clicked() {
                                state.local_group_filter = Some(name.clone());
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        return;
    }

    let tracks: Vec<spite_core::TrackRef> = if let Some(ref group) = state.local_group_filter {
        tracks
            .into_iter()
            .filter(|tr| match state.local_sub_tab {
                1 => {
                    let a = if tr.album_name.trim().is_empty() {
                        "Unknown Album"
                    } else {
                        tr.album_name.as_str()
                    };
                    a == group.as_str()
                }
                2 => tr
                    .artists
                    .first()
                    .map(String::as_str)
                    .unwrap_or("Unknown Artist")
                    == group.as_str(),
                3 => match &tr.source {
                    spite_core::TrackSource::Local(p) => {
                        p.parent()
                            .map(|d| d.to_string_lossy() == group.as_str())
                            .unwrap_or(false)
                    }
                    _ => false,
                },
                _ => true,
            })
            .collect()
    } else {
        tracks
    };

    widgets::track_sort_chips(ui, &mut state.local_sort, accent);
    ui.add_space(6.0);

    let width = ui.available_width();
    if state.track_selection.len() >= 2 {
        let choice = widgets::bulk_action_bar(ui, state.track_selection.len(), accent, false);
        let selected_tracks: Vec<spite_core::TrackRef> = state
            .track_selection
            .selected
            .iter()
            .filter_map(|&i| tracks.get(i).cloned())
            .collect();
        if choice.play_next {
            for tr in selected_tracks.iter().rev() {
                reqs.push(UiRequest::PlayNext(tr.clone()));
            }
            state.set_toast(format!("Added {} track(s) to Up Next.", selected_tracks.len()));
            state.track_selection.clear();
        } else if choice.add_to_queue {
            for tr in &selected_tracks {
                reqs.push(UiRequest::AddToQueue(tr.uri.clone()));
            }
            state.set_toast(format!("Queued {} track(s).", selected_tracks.len()));
            state.track_selection.clear();
        } else if choice.clear {
            state.track_selection.clear();
        }
        ui.add_space(6.0);
    }
    let (mod_ctrl, mod_shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
    for (idx, tr) in tracks.iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let row = widgets::track_row(
            ui,
            covers,
            ("lib_local", idx, &tr.uri),
            width,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &tr.artist_line(),
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            false,
            accent,
            true,
        );
        widgets::paint_row_selection(
            ui,
            row.rect,
            state.track_selection.contains(idx),
            accent,
        );
        if row.drag_started {
            let dragged = if state.track_selection.contains(idx) && state.track_selection.len() > 1
            {
                state
                    .track_selection
                    .selected
                    .iter()
                    .filter_map(|&i| tracks.get(i).cloned())
                    .collect()
            } else {
                vec![tr.clone()]
            };
            state.track_drag = Some(TrackDrag {
                label: tr.name.clone(),
                tracks: dragged,
            });
        }
        if row.play {
            if mod_ctrl || mod_shift {
                state.track_selection.handle_click(idx, mod_ctrl, mod_shift);
            } else if is_cur {
                if is_playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            } else {
                reqs.push(UiRequest::PlayLocalTracks {
                    tracks: tracks.clone(),
                    start_index: idx,
                });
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

fn draw_smart_playlists_section(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    current_uri: &str,
    is_playing: bool,
    reqs: &mut Vec<UiRequest>,
) {
    let specs = state.smart_playlists.clone();
    ui.label(fonts::rich_semibold("Smart Playlists", 15.0, theme::text()));
    ui.add_space(8.0);
    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for spec in &specs {
            let active = state.active_smart_playlist_id.as_deref() == Some(spec.id.as_str());
            if widgets::chip(
                ui,
                &format!("{} ({} rules)", spec.name, spec.rules.len()),
                active,
                accent,
            )
            .clicked()
            {
                if active {
                    state.active_smart_playlist_id = None;
                    state.active_smart_tracks.clear();
                } else {
                    state.active_smart_playlist_id = Some(spec.id.clone());
                    state.active_smart_tracks.clear();
                    let mut extra = state.library.saved_tracks.clone();
                    extra.extend(state.local_tracks.iter().cloned());
                    reqs.push(UiRequest::EvaluateSmartPlaylist {
                        spec: spec.clone(),
                        extra_candidates: extra,
                    });
                }
            }
        }
    });

    if let Some(active_id) = state.active_smart_playlist_id.clone()
        && let Some(spec) = specs.into_iter().find(|s| s.id == active_id)
    {
        ui.add_space(10.0);
        egui::Frame::NONE
            .fill(theme::glass(0.05))
            .stroke(egui::Stroke::new(1.0, theme::glass(0.09)))
            .corner_radius(egui::CornerRadius::same(theme::panel_radius()))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                widgets::row_centered(ui, 32.0, |ui| {
                    ui.label(fonts::rich_bold(&spec.name, 16.0, theme::text()));
                    ui.label(fonts::rich_regular(
                        format!("· {} matching track(s)", state.active_smart_tracks.len()),
                        12.5,
                        theme::text_dim(),
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if widgets::secondary_btn(ui, "Delete").clicked() {
                            state.active_smart_playlist_id = None;
                            state.active_smart_tracks.clear();
                            reqs.push(UiRequest::DeleteSmartPlaylist(spec.id.clone()));
                        }
                        if widgets::secondary_btn(ui, "Edit").clicked() {
                            state.smart_playlist_draft = spec.clone();
                            state.smart_playlist_limit_input =
                                spec.limit.map(|v| v.to_string()).unwrap_or_default();
                            state.smart_playlist_modal_open = true;
                        }
                        if !state.active_smart_tracks.is_empty()
                            && widgets::primary_btn(ui, "Play All", accent).clicked()
                        {
                            let uris: Vec<String> = state
                                .active_smart_tracks
                                .iter()
                                .map(|t| t.uri.clone())
                                .collect();
                            reqs.push(UiRequest::PlayTrackList {
                                uris,
                                start_index: 0,
                            });
                        }
                    });
                });
                ui.add_space(8.0);
                let tracks = state.active_smart_tracks.clone();
                if tracks.is_empty() {
                    ui.label(fonts::rich_regular(
                        "No tracks from your history, liked songs, or local files match these rules yet.",
                        12.5,
                        theme::text_dim(),
                    ));
                } else {
                    let width = ui.available_width();
                    for (idx, tr) in tracks.iter().take(50).enumerate() {
                        let is_cur = tr.uri == current_uri;
                        let row = widgets::track_row(
                            ui,
                            covers,
                            ("smart_pl", idx, &tr.uri),
                            width,
                            Some(idx),
                            &tr.cover_url,
                            &tr.name,
                            &tr.artist_line(),
                            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                            tr.duration_ms,
                            is_cur,
                            is_playing,
                            false,
                            accent,
                            false,
                        );
                        if row.play {
                            reqs.push(UiRequest::PlaySearchTrack(tr.clone()));
                        }
                    }
                }
            });
    }
}
