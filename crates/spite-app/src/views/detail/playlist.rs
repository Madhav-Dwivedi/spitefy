use egui::{Color32, CornerRadius, Frame, Margin, Order, Rect, Stroke, Ui, pos2, vec2};
use spite_api::{PlayOffset, Playlist};
use spite_core::{PlaybackStatus, TrackRef};

use super::{hero_header, loading_row};
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::{self, icon};
use crate::state::{ContextMenuTarget, PlaylistDrag, Route, TrackDrag, TrackSort, UiState};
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

    let is_owner = state
        .app
        .auth
        .user_id
        .as_deref()
        .is_some_and(|uid| !uid.is_empty() && uid == pl.owner.id);

    draw_playlist_header(ui, &pl, is_owner, state, covers, accent, reqs);

    if is_owner && state.edit_playlist_open {
        draw_edit_playlist_panel(ui, &pl.id, state, accent, reqs);
    }

    ui.add_space(18.0);
    draw_playlist_tracks(ui, &pl, is_owner, state, covers, accent, reqs);
}

fn draw_playlist_header(
    ui: &mut Ui,
    pl: &Playlist,
    is_owner: bool,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let cover_url = pl
        .images
        .as_ref()
        .and_then(|imgs| imgs.first())
        .map(|i| i.url.clone())
        .unwrap_or_default();
    let owner = pl.owner.display_name.as_deref().unwrap_or(&pl.owner.id);
    let pinned = state.is_pinned(&pl.id);

    hero_header(ui, covers, &cover_url, false, accent, |ui| {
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
            if widgets::secondary_btn(ui, "Duplicates").clicked() {
                let tracks: Vec<TrackRef> = pl
                    .item_list()
                    .iter()
                    .filter_map(|i| i.track())
                    .map(TrackRef::from_api_track)
                    .collect();
                let hits = spite_core::find_playlist_duplicates(&tracks);
                state.duplicate_selected = hits.iter().map(|h| h.index).collect();
                state.duplicate_hits = hits;
                state.duplicate_tracks_ref = tracks;
                state.duplicate_playlist_id = pl.id.clone();
                state.duplicate_playlist_snapshot = Some(pl.snapshot_id.clone());
                state.duplicate_playlist_owned = is_owner;
                state.duplicate_modal_open = true;
            }
            for (fmt, label) in [("csv", "CSV"), ("m3u8", "M3U8"), ("xspf", "XSPF")] {
                if widgets::secondary_btn(ui, &format!("Export {label}")).clicked() {
                    let tracks: Vec<TrackRef> = pl
                        .item_list()
                        .iter()
                        .filter_map(|i| i.track())
                        .map(TrackRef::from_api_track)
                        .collect();
                    reqs.push(UiRequest::ExportPlaylistFile {
                        name: pl.name.clone(),
                        format: fmt.to_owned(),
                        tracks,
                    });
                }
            }
        });
    });
}

fn draw_edit_playlist_panel(
    ui: &mut Ui,
    playlist_id: &str,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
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
                        id: playlist_id.to_owned(),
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

fn draw_playlist_tracks(
    ui: &mut Ui,
    pl: &Playlist,
    is_owner: bool,
    state: &mut UiState,
    covers: &mut CoverCache,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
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
    let is_playing = state.app.playback.status == PlaybackStatus::Playing;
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
    let entry_tracks: Vec<TrackRef> = entries.iter().map(|(_, t)| t.clone()).collect();

    if !ui.ctx().egui_wants_keyboard_input() {
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
            state.track_selection.select_all(entry_tracks.len());
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape))
            && !state.track_selection.is_empty()
        {
            state.track_selection.clear();
        }
    }

    if state.track_selection.len() >= 2 {
        let choice = widgets::bulk_action_bar(ui, state.track_selection.len(), accent, is_owner);
        let selected_tracks: Vec<TrackRef> = state
            .track_selection
            .selected
            .iter()
            .filter_map(|&i| entry_tracks.get(i).cloned())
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
        } else if choice.remove_from_playlist && is_owner {
            for tr in &selected_tracks {
                if !tr.uri.is_empty() {
                    reqs.push(UiRequest::RemoveFromPlaylist {
                        playlist_id: pl.id.clone(),
                        track_uri: tr.uri.clone(),
                        snapshot_id: snap.map(str::to_owned),
                    });
                }
            }
            state.track_selection.clear();
        } else if choice.clear {
            state.track_selection.clear();
        }
        ui.add_space(6.0);
    }

    let (mod_ctrl, mod_shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));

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
        widgets::paint_row_selection(
            ui,
            row.rect,
            state.track_selection.contains(disp_idx),
            accent,
        );
        row_rects.push((idx, row.rect));

        if row.drag_started {
            if can_reorder && !state.track_selection.contains(disp_idx) {
                state.playlist_drag = Some(PlaylistDrag {
                    playlist_id: pl.id.clone(),
                    from_idx: idx,
                    track_name: tr.name.clone(),
                    snapshot_id: snap.map(str::to_owned),
                });
            } else {
                let dragged = if state.track_selection.contains(disp_idx)
                    && state.track_selection.len() > 1
                {
                    state
                        .track_selection
                        .selected
                        .iter()
                        .filter_map(|&i| entry_tracks.get(i).cloned())
                        .collect()
                } else {
                    vec![tr.clone()]
                };
                state.track_drag = Some(TrackDrag {
                    label: tr.name.clone(),
                    tracks: dragged,
                });
            }
        }

        if row.play {
            if mod_ctrl || mod_shift {
                state
                    .track_selection
                    .handle_click(disp_idx, mod_ctrl, mod_shift);
            } else if is_cur {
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

    handle_playlist_drag_overlay(ui, &pl.id, can_reorder, &row_rects, state, accent, reqs);
}

fn handle_playlist_drag_overlay(
    ui: &mut Ui,
    playlist_id: &str,
    can_reorder: bool,
    row_rects: &[(usize, Rect)],
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let Some(drag) = state.playlist_drag.clone() else {
        return;
    };
    if drag.playlist_id != playlist_id {
        return;
    }
    if !can_reorder {
        state.playlist_drag = None;
        return;
    }

    let ptr_pos = ui.input(|i| i.pointer.latest_pos());
    let mut drop_slot = row_rects.last().map_or(0, |(last_idx, _)| last_idx + 1);
    let mut indicator_y = row_rects
        .last()
        .map_or(ui.cursor().top(), |(_, r)| r.bottom());
    if let Some(ptr) = ptr_pos {
        for &(orig_idx, r) in row_rects {
            if ptr.y < r.center().y {
                drop_slot = orig_idx;
                indicator_y = r.top();
                break;
            }
        }
    }

    if drop_slot != drag.from_idx
        && drop_slot != drag.from_idx + 1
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

#[cfg(test)]
mod tests {
    use super::apply_playlist_reorder;

    #[test]
    fn playlist_reorder_computes_spotify_indices_correctly() {
        let mut items = vec!["A", "B", "C", "D"];
        assert_eq!(apply_playlist_reorder(&mut items, 0, 3), Some((0, 3)));
        assert_eq!(items, vec!["B", "C", "A", "D"]);

        assert_eq!(apply_playlist_reorder(&mut items, 3, 0), Some((3, 0)));
        assert_eq!(items, vec!["D", "B", "C", "A"]);

        assert_eq!(apply_playlist_reorder(&mut items, 0, 4), Some((0, 4)));
        assert_eq!(items, vec!["B", "C", "A", "D"]);

        assert_eq!(apply_playlist_reorder(&mut items, 1, 1), None);
        assert_eq!(apply_playlist_reorder(&mut items, 1, 2), None);
        assert_eq!(apply_playlist_reorder(&mut items, 4, 0), None);
        assert_eq!(items, vec!["B", "C", "A", "D"]);
    }
}
