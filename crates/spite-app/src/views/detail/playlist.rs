use std::sync::Arc;

use egui::{Color32, CornerRadius, Frame, Margin, Rect, Stroke, Ui, pos2, vec2};
use spite_api::{PlayOffset, Playlist};
use spite_core::{PlaybackStatus, TrackRef};

use super::{hero_header, loading_row};
use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{ContextMenuTarget, PlaylistDrag, Route, TrackSort, UiState};
use crate::theme;
use crate::views::track_table::{self, TableQuery, TrackList};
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
                let (positions, tracks): (Vec<usize>, Vec<TrackRef>) = pl
                    .item_list()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| Some((i, TrackRef::from_api_track(item.track()?))))
                    .unzip();
                let hits = spite_core::find_playlist_duplicates(&tracks);
                state.duplicate_selected = hits
                    .iter()
                    .filter(|h| !h.exact_uri)
                    .map(|h| h.index)
                    .collect();
                state.duplicate_hits = hits;
                state.duplicate_tracks_ref = tracks;
                state.duplicate_playlist_id = pl.id.clone();
                state.duplicate_positions = positions;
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
                    let complete = pl.item_list().len() >= pl.total_items() as usize;
                    reqs.push(UiRequest::ExportPlaylistFile {
                        load_from: (!complete).then(|| pl.id.clone()),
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
                widgets::text_input(ui, &mut state.edit_playlist_name, input_w, "Playlist name");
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

fn playlist_fallback(pl: &Playlist, selected: usize) -> (Vec<String>, usize) {
    let mut uris = Vec::new();
    let mut start = 0;
    for (index, entry) in pl.item_list().iter().enumerate() {
        if let Some(track) = entry.track() {
            if index == selected {
                start = uris.len();
            }
            uris.push(track.uri.clone());
        }
    }
    (uris, start)
}

fn draw_playlist_tracks(
    ui: &mut Ui,
    pl: &Arc<Playlist>,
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
    let snap = (!pl.snapshot_id.is_empty()).then_some(pl.snapshot_id.as_str());
    let filter = state.page_filter();
    let can_reorder = is_owner
        && !state.pending_playlist_edits.contains(&pl.id)
        && filter.is_empty()
        && state.playlist_sort == TrackSort::Default;
    widgets::track_sort_chips(ui, &mut state.playlist_sort, accent);
    ui.add_space(6.0);

    let table = state.track_table(TableQuery {
        list: TrackList::Playlist(Arc::clone(pl)),
        filter: filter.clone(),
        sort: state.playlist_sort,
        group: None,
        show_unavailable: state.app.settings.show_unavailable_tracks,
    });
    let removed = track_table::selection_controls(ui, state, &table, accent, is_owner, reqs);
    if !removed.is_empty() {
        state.remove_playlist_entries(&pl.id, &removed, reqs);
    }

    let (mod_ctrl, mod_shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
    let mut row_rects: Vec<(usize, Rect)> = Vec::new();
    let total = table.rows.len();
    track_table::visible_rows(ui, total, widgets::track_row_height(), |ui, disp_idx| {
        let entry = &table.rows[disp_idx];
        let (idx, tr) = (entry.index, &entry.track);
        let is_cur = tr.uri == current_uri;
        let is_saved = !tr.id.is_empty() && state.saved_track_ids.contains(&tr.id);
        let row = widgets::track_row(
            ui,
            covers,
            ("pl_tr", &pl.id, idx, &tr.uri),
            ui.available_width(),
            Some(disp_idx),
            &tr.cover_url,
            &tr.name,
            &entry.artist_line,
            (!tr.album_name.is_empty()).then_some(tr.album_name.as_str()),
            tr.duration_ms,
            is_cur,
            is_playing,
            is_saved,
            accent,
            true,
        );
        widgets::paint_row_selection(
            ui,
            row.rect,
            state.track_selection.contains(disp_idx),
            accent,
        );
        row_rects.push((idx, row.rect));

        if row.drag_started {
            // Dropped inside the list it moves; dropped on a playlist or the queue it is added.
            if can_reorder && !state.track_selection.contains(disp_idx) {
                state.playlist_drag = Some(PlaylistDrag {
                    playlist_id: pl.id.clone(),
                    from_idx: idx,
                    snapshot_id: snap.map(str::to_owned),
                });
            }
            state.start_track_drag(&table, disp_idx);
        }

        if row.play {
            if mod_ctrl || mod_shift {
                state
                    .track_selection
                    .handle_click(disp_idx, mod_ctrl, mod_shift);
            } else if is_cur
                && items
                    .iter()
                    .filter_map(|item| item.track())
                    .filter(|t| t.uri == tr.uri)
                    .nth(1)
                    .is_none()
            {
                reqs.push(if is_playing {
                    UiRequest::Pause
                } else {
                    UiRequest::Play
                });
            } else {
                let (all_uris, fallback_index) = playlist_fallback(pl, idx);
                reqs.push(UiRequest::PlayContextWithFallback {
                    context_uri: pl.uri.clone(),
                    offset: Some(PlayOffset::Position(idx as u32)),
                    fallback_uris: all_uris,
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
                    track: tr.clone(),
                    playlist_ctx: is_owner.then(|| (pl.id.clone(), idx)),
                },
            );
        }
    });

    if table.rows.is_empty() && !filter.is_empty() {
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

    // Outside the visible list the drag belongs to the sidebar or queue drop targets.
    let ptr_pos = ui
        .input(|i| i.pointer.latest_pos())
        .filter(|p| ui.clip_rect().contains(*p));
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

    if ptr_pos.is_some()
        && drop_slot != drag.from_idx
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

    if !ui.input(|i| i.pointer.primary_down()) {
        state.playlist_drag = None;
        if ptr_pos.is_some()
            && let Some(pl) = state
                .playlist_detail
                .as_ref()
                .filter(|p| p.id == drag.playlist_id)
            && drag.snapshot_id.as_deref() == Some(&pl.snapshot_id)
            && let Some((range_start, insert_before)) =
                reorder_indices(pl.item_list().len(), drag.from_idx, drop_slot)
            && state.begin_playlist_edit(&drag.playlist_id)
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

fn reorder_indices(len: usize, from_idx: usize, drop_slot: usize) -> Option<(u32, u32)> {
    if from_idx >= len || drop_slot > len || drop_slot == from_idx || drop_slot == from_idx + 1 {
        return None;
    }
    Some((from_idx as u32, drop_slot as u32))
}

#[cfg(test)]
mod tests {
    #[test]
    fn fallback_uses_clicked_copy_even_with_missing_rows() {
        let list = spite_api::Playlist {
            items: Some(spite_api::Paging {
                items: ["a", "", "b", "a", "c"]
                    .iter()
                    .map(|u| spite_api::PlaylistTrackItem {
                        item: (!u.is_empty()).then(|| spite_api::Track {
                            uri: u.to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (uris, start) = super::playlist_fallback(&list, 3);
        assert_eq!(start, 2);
        assert_eq!(uris[start..], ["a", "c"]);
    }

    fn apply_playlist_reorder<T>(
        items: &mut Vec<T>,
        from: usize,
        slot: usize,
    ) -> Option<(u32, u32)> {
        let indices = super::reorder_indices(items.len(), from, slot)?;
        let item = items.remove(from);
        items.insert(slot - usize::from(slot > from), item);
        Some(indices)
    }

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
