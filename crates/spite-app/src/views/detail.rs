//! Detail views for Playlists, Albums, and Artists matching `ytm-rs` hero headers.

use std::path::PathBuf;

use egui::{Color32, CornerRadius, Frame, Margin, Order, Rect, Stroke, Ui, pos2, vec2};
use spite_api::PlayOffset;
use spite_core::{PlaybackStatus, TrackRef, TrackSource};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::preset;
use crate::state::{ContextMenuTarget, PlaylistDrag, Route, TrackSort, UiState};
use crate::theme;
use crate::views::{home, widgets};

pub fn draw_playlist(
    ui: &mut Ui,
    playlist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(pl) = state
        .playlist_detail
        .clone()
        .filter(|p| p.id == playlist_id)
    else {
        if state.loading_detail {
            loading_row(ui, "Loading playlist…", accent);
        } else {
            home::empty_panel(ui, "Playlist could not be loaded.");
            ui.add_space(10.0);
            if widgets::secondary_btn(ui, "Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadPlaylist(playlist_id.to_owned()));
            }
        }
        return;
    };

    let cover_url = pl
        .images
        .as_ref()
        .and_then(|imgs| imgs.first())
        .map(|i| i.url.clone())
        .unwrap_or_default();
    let owner = pl.owner.display_name.as_deref().unwrap_or(&pl.owner.id);
    let is_owner = state
        .app
        .auth
        .user_id
        .as_deref()
        .is_some_and(|uid| !uid.is_empty() && uid == pl.owner.id);
    let pinned = state.is_pinned(&pl.id);
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;

    hero_header(
        ui,
        covers,
        &cover_url,
        false,
        accent,
        |ui| {
            ui.label(fonts::rich_semibold("PLAYLIST", 11.5, theme::text_dim()));
            ui.label(fonts::rich_bold(&pl.name, 30.0, theme::text()));
            if let Some(ref desc) = pl.description
                && !desc.is_empty()
            {
                ui.label(fonts::rich_regular(desc, 13.5, theme::text_dim()));
            }
            ui.label(fonts::rich_regular(
                format!("{owner} · {} tracks", pl.total_items()),
                12.5,
                theme::text_faint(),
            ));
            ui.add_space(10.0);
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                if widgets::primary_btn(ui, "Play", accent).clicked() {
                    reqs.push(UiRequest::PlayUri(pl.uri.clone()));
                }
                if is_owner {
                    if widgets::secondary_btn(ui, "Edit Details").clicked() {
                        state.edit_playlist_name = pl.name.clone();
                        state.edit_playlist_desc = pl.description.clone().unwrap_or_default();
                        state.edit_playlist_public = pl.public.unwrap_or(false);
                        state.edit_playlist_open = !state.edit_playlist_open;
                    }
                } else {
                    let following = state.playlist_following.unwrap_or(false);
                    let follow_lbl = if following { "Following" } else { "Follow" };
                    if widgets::secondary_btn(ui, follow_lbl).clicked() {
                        reqs.push(UiRequest::ToggleFollowPlaylist(pl.id.clone()));
                    }
                }
                if widgets::secondary_btn(ui, if pinned { "Unpin" } else { "Pin" }).clicked() {
                    let mut next = state.app.settings.pinned_playlists.clone();
                    if let Some(pos) = next.iter().position(|id| id == &pl.id) {
                        next.remove(pos);
                    } else {
                        next.push(pl.id.clone());
                    }
                    state.app.settings.pinned_playlists = next.clone();
                    reqs.push(UiRequest::SetPinnedPlaylists(next));
                }
                if widgets::secondary_btn(ui, "Refresh").clicked() {
                    state.loading_detail = true;
                    reqs.push(UiRequest::LoadPlaylist(pl.id.clone()));
                }
            });
        },
    );

    if is_owner && state.edit_playlist_open {
        ui.add_space(14.0);
        Frame::NONE
            .fill(theme::glass(0.06))
            .stroke(Stroke::new(1.0, theme::glass(0.10)))
            .corner_radius(CornerRadius::same(theme::panel_radius()))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.label(fonts::rich_semibold(
                    "Edit Playlist Details",
                    15.0,
                    theme::text(),
                ));
                ui.add_space(10.0);
                let label_w = 92.0;
                let input_w = (ui.available_width() - label_w - 16.0).clamp(180.0, 360.0);
                widgets::row_centered(ui, 36.0, |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.allocate_ui_with_layout(
                        vec2(label_w, 34.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(fonts::rich_regular("Name", 13.0, theme::text_dim()));
                        },
                    );
                    widgets::text_input(
                        ui,
                        &mut state.edit_playlist_name,
                        input_w,
                        "Playlist name",
                    );
                });
                ui.add_space(6.0);
                widgets::row_centered(ui, 36.0, |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.allocate_ui_with_layout(
                        vec2(label_w, 34.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(fonts::rich_regular("Description", 13.0, theme::text_dim()));
                        },
                    );
                    widgets::text_input(
                        ui,
                        &mut state.edit_playlist_desc,
                        input_w,
                        "Optional description",
                    );
                });
                ui.add_space(8.0);
                widgets::row_centered(ui, 28.0, |ui| {
                    ui.add_space(label_w + 10.0);
                    widgets::toggle_switch(ui, &mut state.edit_playlist_public, accent);
                    ui.add_space(6.0);
                    ui.label(fonts::rich_regular("Public playlist", 13.0, theme::text()));
                });
                ui.add_space(10.0);
                widgets::row_centered(ui, 34.0, |ui| {
                    ui.add_space(label_w + 10.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::primary_btn(ui, "Save", accent).clicked()
                        && !state.edit_playlist_name.trim().is_empty()
                    {
                        reqs.push(UiRequest::UpdatePlaylistDetails {
                            id: pl.id.clone(),
                            name: Some(state.edit_playlist_name.trim().to_owned()),
                            description: Some(state.edit_playlist_desc.clone()),
                            public: Some(state.edit_playlist_public),
                        });
                        state.edit_playlist_open = false;
                    }
                    if widgets::secondary_btn(ui, "Cancel").clicked() {
                        state.edit_playlist_open = false;
                    }
                });
            });
    }

    ui.add_space(18.0);
    let items = pl.item_list();
    if items.is_empty() {
        home::empty_panel(
            ui,
            "No playlist items available (or this editorial playlist omits track listings).",
        );
        return;
    }

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let width = ui.available_width();
    let snap = (!pl.snapshot_id.is_empty()).then_some(pl.snapshot_id.as_str());
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };
    let all_uris: Vec<String> = items
        .iter()
        .filter_map(|item| item.track().map(|t| t.uri.clone()))
        .collect();
    let can_reorder = is_owner && filter.is_empty() && state.playlist_sort == TrackSort::Default;
    widgets::track_sort_chips(ui, &mut state.playlist_sort, accent);
    ui.add_space(6.0);

    let mut entries: Vec<(usize, TrackRef)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| item.track().map(|t| (idx, TrackRef::from_api_track(t))))
        .filter(|(_, tr)| {
            widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line(), &tr.album_name])
        })
        .collect();

    if state.playlist_sort != TrackSort::Default {
        widgets::sort_tracks(&mut entries, state.playlist_sort, |(_, tr)| {
            (
                &tr.name,
                tr.artists.first().map(String::as_str).unwrap_or(""),
                &tr.album_name,
                tr.duration_ms,
            )
        });
    }

    let mut row_rects: Vec<(usize, Rect)> = Vec::with_capacity(entries.len());
    let matched_any = !entries.is_empty();

    for (disp_idx, (idx, tr)) in entries.into_iter().enumerate() {
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = if can_reorder {
            widgets::track_row_reorderable(
                ui,
                covers,
                ("pl_tr", &pl.id, idx, &tr.uri),
                width,
                Some(disp_idx),
                &tr.cover_url,
                &tr.name,
                &tr.artist_line(),
                (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                tr.duration_ms,
                is_cur,
                is_playing,
                is_saved,
                accent,
                true,
            )
        } else {
            widgets::track_row(
                ui,
                covers,
                ("pl_tr", &pl.id, idx, &tr.uri),
                width,
                Some(disp_idx),
                &tr.cover_url,
                &tr.name,
                &tr.artist_line(),
                (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                tr.duration_ms,
                is_cur,
                is_playing,
                is_saved,
                accent,
                true,
            )
        };
        row_rects.push((idx, row.rect));

        if can_reorder && row.drag_started {
            state.playlist_drag = Some(PlaylistDrag {
                playlist_id: pl.id.clone(),
                from_idx: idx,
                track_name: tr.name.clone(),
                snapshot_id: snap.map(str::to_owned),
            });
        }

        if row.play {
            if is_cur {
                if is_playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            } else {
                let fallback_index = all_uris.iter().position(|u| u == &tr.uri).unwrap_or(0);
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: pl.uri.clone(),
                    offset: Some(PlayOffset::Uri(tr.uri.clone())),
                    fallback_uris: all_uris.clone(),
                    start_index: fallback_index,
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
                    track: tr,
                    playlist_ctx: is_owner.then(|| (pl.id.clone(), snap.map(str::to_owned))),
                },
            );
        }
    }

    if !matched_any && !filter.is_empty() {
        home::empty_panel(ui, &format!("No playlist tracks match \"{filter}\"."));
    }

    if items.len() < pl.total_items() as usize {
        ui.add_space(10.0);
        let lbl = if state.loading_more {
            "Loading more tracks…".to_owned()
        } else {
            format!("Load more ({} / {})", items.len(), pl.total_items())
        };
        if widgets::secondary_btn(ui, &lbl).clicked() && !state.loading_more {
            state.loading_more = true;
            reqs.push(UiRequest::LoadPlaylistMore {
                id: pl.id.clone(),
                offset: items.len() as u32,
            });
        }
    }

    if let Some(drag) = state.playlist_drag.clone()
        && drag.playlist_id == pl.id
    {
        if !can_reorder {
            state.playlist_drag = None;
        } else {
            let ptr_pos = ui.input(|i| i.pointer.latest_pos());
            let mut drop_slot = row_rects.last().map_or(0, |(last_idx, _)| last_idx + 1);
            let mut indicator_y = row_rects
                .last()
                .map_or(ui.cursor().top(), |(_, r)| r.bottom());
            if let Some(ptr) = ptr_pos {
                for &(orig_idx, r) in &row_rects {
                    if ptr.y < r.center().y {
                        drop_slot = orig_idx;
                        indicator_y = r.top();
                        break;
                    }
                }
            }

            if drop_slot != drag.from_idx && drop_slot != drag.from_idx + 1
                && let Some((_, first_r)) = row_rects.first()
            {
                let p = ui.painter();
                p.hline(
                    first_r.left()..=first_r.right(),
                    indicator_y,
                    Stroke::new(2.5, accent),
                );
                p.circle_filled(pos2(first_r.left() + 4.0, indicator_y), 4.0, accent);
                p.circle_filled(pos2(first_r.right() - 4.0, indicator_y), 4.0, accent);
            }

            if let Some(ptr) = ptr_pos {
                egui::Area::new(egui::Id::unique("playlist_drag_pill"))
                    .order(Order::Tooltip)
                    .fixed_pos(ptr + vec2(14.0, 10.0))
                    .show(ui.ctx(), |ui| {
                        widgets::popover_frame(&ui.ctx().global_style())
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(icon::LIST_MUSIC.to_string())
                                            .font(fonts::icon_font(13.5))
                                            .color(accent),
                                    );
                                    ui.label(fonts::rich_semibold(
                                        widgets::ellipsis(&drag.track_name, 34),
                                        12.5,
                                        theme::text(),
                                    ));
                                });
                            });
                    });
            }

            if !ui.input(|i| i.pointer.primary_down()) {
                state.playlist_drag = None;
                if let Some(pl_mut) = state
                    .playlist_detail
                    .as_mut()
                    .filter(|p| p.id == drag.playlist_id)
                    && let Some(paging) = pl_mut.items.as_mut()
                    && let Some((range_start, insert_before)) =
                        apply_playlist_reorder(&mut paging.items, drag.from_idx, drop_slot)
                {
                    reqs.push(UiRequest::ReorderPlaylistItems {
                        playlist_id: drag.playlist_id,
                        range_start,
                        insert_before,
                        range_length: 1,
                        snapshot_id: drag.snapshot_id,
                    });
                }
            }
        }
    }
}

/// Applies a drag-reorder from `from_idx` to gap slot `drop_slot` (`0..=len`)
/// and returns `Some((range_start, insert_before))` matching Spotify's
/// `PUT /playlists/{id}/items` semantics, or `None` if it is a no-op.
pub fn apply_playlist_reorder<T>(
    items: &mut Vec<T>,
    from_idx: usize,
    drop_slot: usize,
) -> Option<(u32, u32)> {
    let len = items.len();
    if from_idx >= len || drop_slot > len || drop_slot == from_idx || drop_slot == from_idx + 1 {
        return None;
    }
    let item = items.remove(from_idx);
    let dest = if drop_slot > from_idx {
        drop_slot - 1
    } else {
        drop_slot
    };
    items.insert(dest.min(items.len()), item);
    Some((from_idx as u32, drop_slot as u32))
}

pub fn draw_album(
    ui: &mut Ui,
    album_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(album) = state.album_detail.clone().filter(|a| a.id == album_id) else {
        if state.loading_detail {
            loading_row(ui, "Loading album…", accent);
        } else {
            home::empty_panel(ui, "Album could not be loaded.");
            ui.add_space(10.0);
            if widgets::secondary_btn(ui, "Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadAlbum(album_id.to_owned()));
            }
        }
        return;
    };

    let cover_url = album
        .images
        .first()
        .map(|i| i.url.clone())
        .unwrap_or_default();
    let album_uris: Vec<String> = album
        .tracks
        .as_ref()
        .map(|p| p.items.iter().map(|t| t.uri.clone()).collect())
        .unwrap_or_default();
    let total_ms: u64 = album
        .tracks
        .as_ref()
        .map(|p| p.items.iter().map(|t| u64::from(t.duration_ms)).sum())
        .unwrap_or(0);
    let runtime_part = if total_ms > 0 {
        format!(" · {}", format_album_runtime(total_ms))
    } else {
        String::new()
    };

    hero_header(ui, covers, &cover_url, false, accent, |ui| {
        ui.label(fonts::rich_semibold(
            album.album_type.to_uppercase(),
            11.5,
            theme::text_dim(),
        ));
        ui.label(fonts::rich_bold(&album.name, 30.0, theme::text()));
        widgets::row_wrapped_centered(ui, 22.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            for (i, artist) in album.artists.iter().enumerate() {
                if i > 0 {
                    ui.label(fonts::rich_regular(", ", 14.0, theme::text_dim()));
                }
                if !artist.id.is_empty() {
                    if widgets::link_label(ui, &artist.name, theme::text(), 14.0).clicked() {
                        state.loading_detail = true;
                        state.navigate(Route::Artist(artist.id.clone()));
                        reqs.push(UiRequest::LoadArtist(artist.id.clone()));
                    }
                } else {
                    ui.label(fonts::rich_regular(&artist.name, 14.0, theme::text()));
                }
            }
        });
        ui.label(fonts::rich_regular(
            format!(
                "{} · {} songs{}",
                album.release_date,
                album.total_tracks.max(album_uris.len() as u32),
                runtime_part,
            ),
            12.5,
            theme::text_faint(),
        ));
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if widgets::primary_btn(ui, "Play Album", accent).clicked() {
                if album_uris.is_empty() {
                    reqs.push(UiRequest::PlayUri(album.uri.clone()));
                } else {
                    reqs.push(UiRequest::PlayContextWithFallback {
                        context_uri: album.uri.clone(),
                        offset: Some(PlayOffset::Position(0)),
                        fallback_uris: album_uris.clone(),
                        start_index: 0,
                    });
                }
            }
            if widgets::secondary_btn(ui, "Shuffle").clicked() && !album_uris.is_empty() {
                reqs.push(UiRequest::SetShuffle(true));
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: album.uri.clone(),
                    offset: Some(PlayOffset::Position(0)),
                    fallback_uris: album_uris.clone(),
                    start_index: 0,
                });
            }
            let save_lbl = if state.album_saved {
                "Saved to Library"
            } else {
                "Save Album"
            };
            if widgets::secondary_btn(ui, save_lbl).clicked() {
                reqs.push(UiRequest::ToggleSaveAlbum(album.id.clone()));
            }
        });
    });

    ui.add_space(16.0);
    let Some(ref paging) = album.tracks else {
        home::empty_panel(ui, "No track listing available.");
        return;
    };

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let width = ui.available_width();
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };
    let max_disc = paging
        .items
        .iter()
        .map(|st| st.disc_number.max(1))
        .max()
        .unwrap_or(1);
    let mut prev_disc = 0_u32;
    let mut matched_any = false;

    for (idx, st) in paging.items.iter().enumerate() {
        let tr = TrackRef {
            id: st.id.clone(),
            uri: st.uri.clone(),
            name: st.name.clone(),
            artists: st.artists.iter().map(|a| a.name.clone()).collect(),
            artist_ids: st.artists.iter().map(|a| a.id.clone()).collect(),
            album_id: album.id.clone(),
            album_name: album.name.clone(),
            cover_url: cover_url.clone(),
            duration_ms: st.duration_ms,
            explicit: st.explicit,
            source: if st.is_local {
                TrackSource::Local(PathBuf::new())
            } else {
                TrackSource::Spotify
            },
        };
        if !widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line()]) {
            continue;
        }
        matched_any = true;
        let disc = st.disc_number.max(1);
        if max_disc > 1 && disc != prev_disc {
            if prev_disc > 0 {
                ui.add_space(10.0);
            }
            widgets::row_centered(ui, 26.0, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new(icon::DISC_3.to_string())
                        .font(fonts::icon_font(13.0))
                        .color(theme::text_dim()),
                );
                ui.label(fonts::rich_semibold(
                    format!("Disc {disc}"),
                    12.5,
                    theme::text_dim(),
                ));
            });
            ui.add_space(4.0);
            prev_disc = disc;
        }

        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::album_track_row(
            ui,
            covers,
            ("alb_tr", &album.id, idx, &tr.uri),
            width,
            if st.track_number > 0 {
                st.track_number as usize
            } else {
                idx + 1
            },
            &tr.name,
            &tr.artist_line(),
            tr.duration_ms,
            is_cur,
            is_playing,
            is_saved,
            accent,
            true,
        );
        if row.play {
            if is_cur {
                if is_playing {
                    reqs.push(UiRequest::Pause);
                } else {
                    reqs.push(UiRequest::Play);
                }
            } else {
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: album.uri.clone(),
                    offset: Some(PlayOffset::Position(idx as u32)),
                    fallback_uris: album_uris.clone(),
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
        } else if row.menu {
            let pos = row
                .menu_pos
                .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                .unwrap_or(row.rect.center());
            state.open_context_menu(
                ui.ctx(),
                pos,
                ContextMenuTarget::Track {
                    track: tr,
                    playlist_ctx: None,
                },
            );
        }
    }
    if !matched_any && !filter.is_empty() {
        home::empty_panel(ui, &format!("No album tracks match \"{filter}\"."));
    } else if !album.release_date.is_empty() || album.label.as_ref().is_some_and(|l| !l.is_empty())
    {
        ui.add_space(16.0);
        if !album.release_date.is_empty() {
            ui.label(fonts::rich_regular(
                &album.release_date,
                11.5,
                theme::text_faint(),
            ));
        }
        if let Some(ref label) = album.label
            && !label.is_empty()
        {
            ui.label(fonts::rich_regular(label, 11.5, theme::text_faint()));
        }
    }
}

pub fn draw_mix(
    ui: &mut Ui,
    mix_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let mix = state
        .active_mix
        .as_ref()
        .filter(|m| m.id == mix_id)
        .cloned()
        .or_else(|| {
            state
                .home
                .made_for_you
                .iter()
                .chain(state.discover.made_for_you.iter())
                .find(|m| m.id == mix_id)
                .cloned()
        });
    let Some(mix) = mix else {
        if state.made_for_you_loading {
            loading_row(ui, "Building personalized mix…", accent);
        } else {
            home::empty_panel(ui, "Personalized mix is not loaded yet.");
            ui.add_space(10.0);
            if widgets::primary_btn(ui, "Build Mixes", accent).clicked() {
                state.made_for_you_loading = true;
                reqs.push(UiRequest::LoadMadeForYou {
                    force_refresh: false,
                });
            }
        }
        return;
    };

    let cover_url = mix.cover_urls.first().map(String::as_str).unwrap_or("");
    let uris: Vec<String> = mix.tracks.iter().map(|t| t.uri.clone()).collect();
    let total_ms: u64 = mix.tracks.iter().map(|t| u64::from(t.duration_ms)).sum();
    let runtime_part = if total_ms > 0 {
        format!(" · {}", format_album_runtime(total_ms))
    } else {
        String::new()
    };

    hero_header(ui, covers, cover_url, false, accent, |ui| {
        ui.label(fonts::rich_semibold("MADE FOR YOU", 11.5, theme::text_dim()));
        ui.label(fonts::rich_bold(&mix.title, 30.0, theme::text()));
        if !mix.subtitle.is_empty() {
            ui.label(fonts::rich_regular(&mix.subtitle, 13.5, theme::text_dim()));
        }
        if !mix.description.is_empty() {
            ui.label(fonts::rich_regular(
                &mix.description,
                12.5,
                theme::text_faint(),
            ));
        }
        ui.label(fonts::rich_regular(
            format!("{} songs{}", mix.tracks.len(), runtime_part),
            12.5,
            theme::text_faint(),
        ));
        ui.add_space(10.0);
        widgets::row_wrapped_centered(ui, 34.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if !uris.is_empty() && widgets::primary_btn(ui, "Play Mix", accent).clicked() {
                reqs.push(UiRequest::PlayTrackList {
                    uris: uris.clone(),
                    start_index: 0,
                });
            }
            if !uris.is_empty() && widgets::secondary_btn(ui, "Shuffle").clicked() {
                reqs.push(UiRequest::SetShuffle(true));
                reqs.push(UiRequest::PlayTrackList {
                    uris: uris.clone(),
                    start_index: 0,
                });
            }
            if state.app.auth.connected
                && !uris.is_empty()
                && widgets::secondary_btn(ui, "Save as Spotify Playlist").clicked()
            {
                reqs.push(UiRequest::SaveRadioAsPlaylist {
                    name: mix.title.clone(),
                    description: (!mix.description.is_empty()).then(|| mix.description.clone()),
                    uris: uris.clone(),
                });
            }
            if widgets::secondary_btn(ui, "Refresh Mixes").clicked() {
                state.made_for_you_loading = true;
                reqs.push(UiRequest::LoadMadeForYou {
                    force_refresh: true,
                });
            }
        });
    });

    ui.add_space(18.0);
    if mix.tracks.is_empty() {
        home::empty_panel(ui, "No playable tracks matched this personal mix yet.");
        return;
    }

    let current_uri = state
        .app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.uri.clone())
        .unwrap_or_default();
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
    let width = ui.available_width();
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };
    let mut matched_any = false;

    for (idx, tr) in mix.tracks.iter().enumerate() {
        if !widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line(), &tr.album_name]) {
            continue;
        }
        matched_any = true;
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            ("mix_tr", &mix.id, idx, &tr.uri),
            width,
            Some(idx),
            &tr.cover_url,
            &tr.name,
            &tr.artist_line(),
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            is_saved,
            accent,
            true,
        );
        if row.play {
            if is_cur {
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
    if !matched_any && !filter.is_empty() {
        home::empty_panel(ui, &format!("No mix tracks match \"{filter}\"."));
    }
}

fn format_album_runtime(total_ms: u64) -> String {
    let total_secs = total_ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours} hr {mins} min")
    } else if mins > 0 {
        format!("{mins} min {secs} sec")
    } else {
        format!("{secs} sec")
    }
}

pub fn draw_artist(
    ui: &mut Ui,
    artist_id: &str,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(detail) = state
        .artist_detail
        .clone()
        .filter(|d| d.artist.id == artist_id)
    else {
        if state.loading_detail {
            loading_row(ui, "Loading artist…", accent);
        } else {
            home::empty_panel(ui, "Artist could not be loaded.");
            ui.add_space(10.0);
            if widgets::secondary_btn(ui, "Retry").clicked() {
                state.loading_detail = true;
                reqs.push(UiRequest::LoadArtist(artist_id.to_owned()));
            }
        }
        return;
    };

    hero_header(
        ui,
        covers,
        &detail.artist.image_url,
        true,
        accent,
        |ui| {
            ui.label(fonts::rich_semibold("ARTIST", 11.5, theme::text_dim()));
            ui.label(fonts::rich_bold(&detail.artist.name, 32.0, theme::text()));
            if !detail.artist.genres.is_empty() {
                ui.label(fonts::rich_regular(
                    detail.artist.genres.join(" · "),
                    13.0,
                    theme::text_dim(),
                ));
            }
            ui.add_space(10.0);
            widgets::row_wrapped_centered(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                if widgets::primary_btn(ui, "Play Artist", accent).clicked() {
                    reqs.push(UiRequest::PlayUri(detail.artist.uri.clone()));
                }
                let follow_lbl = if detail.following {
                    "Following"
                } else {
                    "Follow"
                };
                if widgets::secondary_btn(ui, follow_lbl).clicked() {
                    reqs.push(UiRequest::ToggleFollowArtist(detail.artist.id.clone()));
                }
                if widgets::secondary_btn(ui, "Artist Radio").clicked() {
                    crate::views::discover::start_radio(
                        state,
                        spite_discovery::RadioSeed::Artist {
                            name: detail.artist.name.clone(),
                        },
                        false,
                        reqs,
                    );
                }
            });
        },
    );

    ui.add_space(22.0);
    widgets::section_heading(ui, "Popular Tracks", None);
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
    let filter = if state.page_filter_open {
        state.page_filter_query.trim().to_owned()
    } else {
        String::new()
    };

    if detail.top_tracks.is_empty() {
        home::empty_panel(ui, "No top tracks found for this artist.");
    } else {
        let filtered_tracks: Vec<&TrackRef> = detail
            .top_tracks
            .iter()
            .filter(|tr| widgets::matches_filter(&filter, &[&tr.name, &tr.artist_line(), &tr.album_name]))
            .collect();
        if filtered_tracks.is_empty() {
            home::empty_panel(ui, &format!("No tracks match \"{filter}\"."));
        } else {
            let uris: Vec<String> = filtered_tracks.iter().map(|tr| tr.uri.clone()).collect();
            for (idx, tr) in filtered_tracks.iter().enumerate() {
                let is_cur = tr.uri == current_uri;
                let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
                let row = widgets::track_row(
                    ui,
                    covers,
                    ("art_tr", &detail.artist.id, idx, &tr.uri),
                    width,
                    Some(idx),
                    &tr.cover_url,
                    &tr.name,
                    &tr.artist_line(),
                    (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
                    tr.duration_ms,
                    is_cur,
                    is_playing,
                    is_saved,
                    accent,
                    true,
                );
                if row.play {
                    if is_cur {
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
                            track: (*tr).clone(),
                            playlist_ctx: None,
                        },
                    );
                }
            }
        }
    }

    ui.add_space(24.0);
    widgets::section_heading(ui, "Releases", None);
    ui.add_space(10.0);

    if detail.albums.is_empty() {
        home::empty_panel(ui, "No releases returned.");
    } else {
        let filtered_albs: Vec<_> = detail
            .albums
            .iter()
            .filter(|a| widgets::matches_filter(&filter, &[&a.name, &a.release_date]))
            .collect();
        if filtered_albs.is_empty() {
            home::empty_panel(ui, &format!("No releases match \"{filter}\"."));
        } else {
            let playing_ctx = state.app.playback.context_uri.clone().unwrap_or_default();
            let (cols, card_w) = widgets::grid_metrics(ui.available_width(), 168.0, 14.0);
            for chunk in filtered_albs.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for alb in chunk {
                        let card = widgets::media_card(
                            ui,
                            covers,
                            ("art_alb", &alb.id),
                            card_w,
                            &alb.name,
                            &alb.release_date,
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
                                ContextMenuTarget::Album((*alb).clone()),
                            );
                        }
                    }
                });
                ui.add_space(14.0);
            }
        }
    }
}

fn hero_header(
    ui: &mut Ui,
    covers: &mut CoverCache,
    art_url: &str,
    circle: bool,
    accent: Color32,
    body: impl FnOnce(&mut Ui),
) {
    let gradient_amt = preset::active()
        .app
        .header_gradient
        .map_or(0.08, |[a, b]| a.max(b));
    let frame = Frame::NONE
        .fill(theme::with_alpha(accent, gradient_amt.clamp(0.0, 0.25) * 0.45))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18));

    frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let art_dim = 176.0;
            let (rect, resp) = ui.allocate_exact_size(vec2(art_dim, art_dim), egui::Sense::hover());
            let hv = theme::anim_bool(ui.ctx(), resp.id.with("art_h"), resp.hovered(), 0.14);
            if let Some([y_off, _, a]) = preset::active().app.header_art_shadow {
                let r = if circle {
                    CornerRadius::same(255)
                } else {
                    CornerRadius::same(theme::card_radius().clamp(0.0, 255.0) as u8)
                };
                ui.painter().rect_filled(
                    rect.translate(vec2(0.0, y_off * 0.4)).expand(2.0),
                    r,
                    theme::shade(a * 0.45),
                );
            }
            let art_rect = Rect::from_min_size(pos2(rect.left(), rect.top()), vec2(art_dim, art_dim));
            widgets::paint_cover(
                ui,
                covers,
                art_url,
                art_rect,
                theme::card_radius(),
                circle,
                hv,
                (preset::active().app.header_art_hover - 1.0).max(0.0),
                0.0,
                Color32::WHITE,
            );
            ui.add_space(20.0);
            ui.vertical(body);
        });
    });
}

fn loading_row(ui: &mut Ui, msg: &str, accent: Color32) {
    widgets::row_centered(ui, 24.0, |ui| {
        let r = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover()).0;
        widgets::paint_loader(ui, r.center(), 8.0, accent);
        ui.add_space(6.0);
        ui.label(fonts::rich_regular(msg, 13.5, theme::text_dim()));
    });
}

#[cfg(test)]
mod tests {
    use super::apply_playlist_reorder;

    #[test]
    fn playlist_reorder_computes_spotify_indices_correctly() {
        // Move item 0 ("A") down before gap 3 -> ["B", "C", "A", "D"], Spotify (0, 3).
        let mut items = vec!["A", "B", "C", "D"];
        assert_eq!(apply_playlist_reorder(&mut items, 0, 3), Some((0, 3)));
        assert_eq!(items, vec!["B", "C", "A", "D"]);

        // Move item 3 ("D") up to start (gap 0) -> ["D", "B", "C", "A"], Spotify (3, 0).
        assert_eq!(apply_playlist_reorder(&mut items, 3, 0), Some((3, 0)));
        assert_eq!(items, vec!["D", "B", "C", "A"]);

        // Move item 0 ("D") to end (gap 4) -> ["B", "C", "A", "D"], Spotify (0, 4).
        assert_eq!(apply_playlist_reorder(&mut items, 0, 4), Some((0, 4)));
        assert_eq!(items, vec!["B", "C", "A", "D"]);

        // No-ops: dropping into own slot (from or from + 1) or out-of-bounds.
        assert_eq!(apply_playlist_reorder(&mut items, 1, 1), None);
        assert_eq!(apply_playlist_reorder(&mut items, 1, 2), None);
        assert_eq!(apply_playlist_reorder(&mut items, 4, 0), None);
        assert_eq!(items, vec!["B", "C", "A", "D"]);
    }
}
