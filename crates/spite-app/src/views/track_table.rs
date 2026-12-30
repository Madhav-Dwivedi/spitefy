//! Cached track tables for long lists.
//!
//! Filtering, sorting and converting thousands of tracks is done once per change instead of once
//! per frame, and only the rows on screen are drawn.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Ui, UiBuilder, vec2};
use spite_api::Playlist;
use spite_core::{TrackRef, TrackSource};

use crate::bridge::UiRequest;
use crate::state::{TrackDrag, TrackSort, UiState};
use crate::views::widgets;

/// Where the rows of a table come from. A changed list is a new `Arc`.
#[derive(Clone)]
pub enum TrackList {
    Tracks(Arc<Vec<TrackRef>>),
    Playlist(Arc<Playlist>),
}

impl TrackList {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tracks(a), Self::Tracks(b)) => Arc::ptr_eq(a, b),
            (Self::Playlist(a), Self::Playlist(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct TableQuery {
    pub list: TrackList,
    pub filter: String,
    pub sort: TrackSort,
    /// Only tracks of this album, artist or folder.
    pub group: Option<(GroupBy, String)>,
    pub show_unavailable: bool,
}

impl TableQuery {
    fn is_same(&self, other: &Self) -> bool {
        self.list.is_same(&other.list)
            && self.filter == other.filter
            && self.sort == other.sort
            && self.group == other.group
            && self.show_unavailable == other.show_unavailable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupBy {
    Album,
    Artist,
    Folder,
}

impl GroupBy {
    pub fn from_sub_tab(sub_tab: u8) -> Option<Self> {
        match sub_tab {
            1 => Some(Self::Album),
            2 => Some(Self::Artist),
            3 => Some(Self::Folder),
            _ => None,
        }
    }

    fn name_of(self, track: &TrackRef) -> String {
        let or = |name: &str, fallback: &str| {
            if name.trim().is_empty() {
                fallback
            } else {
                name
            }
            .to_owned()
        };
        match self {
            Self::Album => or(&track.album_name, "Unknown Album"),
            Self::Artist => or(
                track.artists.first().map_or("", String::as_str),
                "Unknown Artist",
            ),
            Self::Folder => match &track.source {
                TrackSource::Local(path) => path
                    .parent()
                    .map_or_else(|| "Local".to_owned(), |d| d.to_string_lossy().into_owned()),
                TrackSource::Spotify => "Spotify".to_owned(),
            },
        }
    }
}

pub struct TrackRow {
    /// Position in the unfiltered, unsorted list.
    pub index: usize,
    pub track: TrackRef,
    pub artist_line: String,
}

pub struct TrackTable {
    query: TableQuery,
    pub rows: Vec<TrackRow>,
}

/// Albums, artists or folders with their tracks, in name order.
pub type TrackGroups = Vec<(String, Vec<TrackRef>)>;

impl TrackTable {
    fn build(query: TableQuery) -> Self {
        let mut rows = Vec::new();
        let mut add = |index: usize, track: TrackRef| {
            if !query.show_unavailable && track.is_unavailable {
                return;
            }
            let artist_line = track.artist_line();
            if widgets::matches_filter(
                &query.filter,
                &[&track.name, &artist_line, &track.album_name],
            ) && query
                .group
                .as_ref()
                .is_none_or(|(by, name)| by.name_of(&track) == *name)
            {
                rows.push(TrackRow {
                    index,
                    track,
                    artist_line,
                });
            }
        };
        match &query.list {
            TrackList::Tracks(tracks) => {
                for (index, track) in tracks.iter().enumerate() {
                    add(index, track.clone());
                }
            }
            TrackList::Playlist(playlist) => {
                for (index, item) in playlist.item_list().iter().enumerate() {
                    if let Some(track) = item.track() {
                        add(index, TrackRef::from_api_track(track));
                    }
                }
            }
        }
        widgets::sort_tracks(&mut rows, query.sort, |row| {
            (
                &row.track.name,
                row.track.artists.first().map_or("", String::as_str),
                &row.track.album_name,
                row.track.duration_ms,
            )
        });
        Self { query, rows }
    }

    /// The table for `query`, rebuilt only when something in it changed.
    pub fn cached(slot: &mut Option<Arc<Self>>, query: TableQuery) -> Arc<Self> {
        match slot {
            Some(table) if table.query.is_same(&query) => Arc::clone(table),
            _ => Arc::clone(slot.insert(Arc::new(Self::build(query)))),
        }
    }

    pub fn groups(&self, by: GroupBy) -> TrackGroups {
        let mut groups = std::collections::BTreeMap::<String, Vec<TrackRef>>::new();
        for row in &self.rows {
            groups
                .entry(by.name_of(&row.track))
                .or_default()
                .push(row.track.clone());
        }
        groups.into_iter().collect()
    }

    /// Whether `longer` shows the same rows first, e.g. after "Load more".
    fn is_prefix_of(&self, longer: &Self) -> bool {
        self.rows.len() <= longer.rows.len()
            && self
                .rows
                .iter()
                .zip(&longer.rows)
                .all(|(a, b)| a.index == b.index && a.track.uri == b.track.uri)
    }

    pub fn tracks(&self) -> Vec<TrackRef> {
        self.rows.iter().map(|row| row.track.clone()).collect()
    }
}

impl UiState {
    /// The current track table. The selection refers to its rows, so it is dropped when they
    /// move; otherwise an action would hit other tracks than the highlighted ones.
    pub fn track_table(&mut self, query: TableQuery) -> Arc<TrackTable> {
        let before = self.track_table.clone();
        let table = TrackTable::cached(&mut self.track_table, query);
        let same_rows = before
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &table) || old.is_prefix_of(&table));
        if !same_rows {
            self.track_selection.clear();
        }
        table
    }

    pub fn page_filter(&self) -> String {
        if self.page_filter_open {
            self.page_filter_query.trim().to_owned()
        } else {
            String::new()
        }
    }

    fn selected_tracks(&self, table: &TrackTable) -> Vec<TrackRef> {
        self.track_selection
            .selected
            .iter()
            .filter_map(|&i| table.rows.get(i).map(|row| row.track.clone()))
            .collect()
    }

    /// Starts dragging one row, or the whole selection when the row is part of it.
    pub fn start_track_drag(&mut self, table: &TrackTable, row: usize) {
        let track = &table.rows[row].track;
        let tracks = if self.track_selection.contains(row) && self.track_selection.len() > 1 {
            self.selected_tracks(table)
        } else {
            vec![track.clone()]
        };
        self.track_drag = Some(TrackDrag {
            label: track.name.clone(),
            tracks,
        });
    }
}

/// Ctrl+A / Esc and the action bar for the selected rows. Returns the positions (in the original
/// list) of the rows to remove when "Remove from Playlist" was clicked.
pub fn selection_controls(
    ui: &mut Ui,
    state: &mut UiState,
    table: &TrackTable,
    accent: Color32,
    can_remove: bool,
    reqs: &mut Vec<UiRequest>,
) -> Vec<usize> {
    let overlay_open = state.command_palette_open
        || state.settings_overlay_open
        || state.context_menu.is_some()
        || state.eq_popover_open
        || state.sleep_menu_open
        || state.create_playlist_open
        || state.add_to_playlist_uri.is_some()
        || state.edit_playlist_open
        || state.create_folder_open
        || state.rename_folder_id.is_some()
        || state.import_folders_open
        || state.smart_playlist_modal_open
        || state.duplicate_modal_open
        || state.page_filter_open;
    if !ui.ctx().egui_wants_keyboard_input() && !overlay_open {
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
            state.track_selection.select_all(table.rows.len());
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.track_selection.clear();
        }
    }
    let count = state.track_selection.len();
    if count < 2 {
        return Vec::new();
    }
    let choice = widgets::bulk_action_bar(ui, count, accent, can_remove);
    ui.add_space(6.0);
    let mut removed = Vec::new();
    if choice.play_next {
        for track in state.selected_tracks(table).into_iter().rev() {
            reqs.push(UiRequest::PlayNext(track));
        }
        state.set_toast(format!("Added {count} track(s) to Up Next."));
    } else if choice.add_to_queue {
        for track in state.selected_tracks(table) {
            reqs.push(UiRequest::AddToQueue(track.uri));
        }
        state.set_toast(format!("Queued {count} track(s)."));
    } else if choice.remove_from_playlist {
        removed = state
            .track_selection
            .selected
            .iter()
            .filter_map(|&i| table.rows.get(i).map(|row| row.index))
            .collect();
    } else if !choice.clear {
        return removed;
    }
    state.track_selection.clear();
    removed
}

/// Draws only the rows inside the visible area and reserves the space of the others.
pub fn visible_rows(
    ui: &mut Ui,
    total: usize,
    row_height: f32,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    // Every drawn row takes one ID for its space and one for its child `Ui`. The skipped rows
    // take the same number, so IDs stay the same while scrolling.
    const IDS_PER_ROW: usize = 2;
    let pitch = row_height + ui.spacing().item_spacing.y;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let row_at = |y: f32| ((y - top) / pitch).floor().max(0.0) as usize;
    let first = row_at(clip.top()).min(total);
    let last = (row_at(clip.bottom()) + 1).clamp(first, total);

    ui.skip_ahead_auto_ids(first * IDS_PER_ROW);
    ui.add_space(first as f32 * pitch);
    for index in first..last {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row_height));
        let mut row_ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(index));
        draw(&mut row_ui, index);
    }
    ui.add_space((total - last) as f32 * pitch);
    ui.skip_ahead_auto_ids((total - last) * IDS_PER_ROW);
}

/// Playlist entries to remove, in the form `UiRequest::RemoveFromPlaylist` needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistPicks {
    /// URI and which occurrence of it (0 = first).
    pub entries: Vec<(String, usize)>,
    /// Verify all occurrences before deleting from a partial list or a repeated URI.
    pub keep_other_copies: bool,
}

impl PlaylistPicks {
    pub fn new(playlist: &Playlist, positions: &[usize]) -> Self {
        let items = playlist.item_list();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut picked: HashMap<&str, usize> = HashMap::new();
        let mut entries = Vec::new();
        for (position, item) in items.iter().enumerate() {
            let uri = item.track().map_or("", |t| t.uri.as_str());
            if uri.is_empty() {
                continue;
            }
            let nth = seen.entry(uri).or_insert(0);
            if positions.contains(&position) {
                entries.push((uri.to_owned(), *nth));
                *picked.entry(uri).or_insert(0) += 1;
            }
            *nth += 1;
        }
        let fully_loaded = items.len() >= playlist.total_items() as usize;
        let keep_other_copies = !fully_loaded || picked.iter().any(|(uri, n)| seen[uri] > *n);
        Self {
            entries,
            keep_other_copies,
        }
    }
}

impl UiState {
    pub fn begin_playlist_edit(&mut self, id: &str) -> bool {
        if !self.pending_playlist_edits.insert(id.to_owned()) {
            self.set_error("Wait for the playlist edit to finish.");
            return false;
        }
        true
    }

    pub fn finish_playlist_edit(&mut self, id: &str) {
        self.pending_playlist_edits.remove(id);
        if self.playlist_detail.as_ref().is_some_and(|pl| pl.id == id) {
            self.playlist_detail = None;
            self.playlist_drag = None;
            self.track_selection.clear();
        }
    }

    /// Keep the last acknowledged rows until the server confirms the edit.
    pub fn remove_playlist_entries(
        &mut self,
        playlist_id: &str,
        positions: &[usize],
        reqs: &mut Vec<UiRequest>,
    ) {
        let Some(playlist) = self
            .playlist_detail
            .as_mut()
            .filter(|p| p.id == playlist_id)
        else {
            self.set_error("The playlist changed. Open it again to remove tracks.");
            return;
        };
        let picks = PlaylistPicks::new(playlist, positions);
        if picks.entries.is_empty() {
            return;
        }
        let snapshot_id = (!playlist.snapshot_id.is_empty()).then(|| playlist.snapshot_id.clone());
        if !self.begin_playlist_edit(playlist_id) {
            return;
        }
        reqs.push(UiRequest::RemoveFromPlaylist {
            playlist_id: playlist_id.to_owned(),
            entries: picks.entries,
            keep_other_copies: picks.keep_other_copies,
            snapshot_id,
        });
    }
}

#[cfg(test)]
mod tests {
    use spite_api::{Paging, PlaylistTrackItem, Track};
    use spite_core::AppState;

    use super::*;

    fn playlist(uris: &[&str], total: u32) -> Arc<Playlist> {
        let items = uris
            .iter()
            .map(|uri| PlaylistTrackItem {
                item: (!uri.is_empty()).then(|| Track {
                    id: (*uri).to_owned(),
                    uri: (*uri).to_owned(),
                    name: format!("Song {uri}"),
                    ..Track::default()
                }),
                ..PlaylistTrackItem::default()
            })
            .collect();
        Arc::new(Playlist {
            id: "p".to_owned(),
            items: Some(Paging {
                items,
                total,
                ..Paging::default()
            }),
            ..Playlist::default()
        })
    }

    fn query(list: &Arc<Playlist>, sort: TrackSort, filter: &str) -> TableQuery {
        TableQuery {
            list: TrackList::Playlist(Arc::clone(list)),
            filter: filter.to_owned(),
            sort,
            group: None,
            show_unavailable: true,
        }
    }

    #[test]
    fn selection_survives_load_more_but_not_sorting_or_filtering() {
        let mut state = UiState::new(AppState::default(), None);
        let short = playlist(&["c", "a", "b"], 4);
        state.track_table(query(&short, TrackSort::Default, ""));
        state.track_selection.select_all(2);
        state.track_table(query(&short, TrackSort::Default, ""));
        assert_eq!(state.track_selection.len(), 2);

        let longer = playlist(&["c", "a", "b", "d"], 4);
        state.track_table(query(&longer, TrackSort::Default, ""));
        assert_eq!(state.track_selection.len(), 2);

        let table = state.track_table(query(&longer, TrackSort::Title, ""));
        assert!(state.track_selection.is_empty());
        // Rows keep their place in the playlist, whatever the order on screen.
        assert_eq!(table.rows[0].track.uri, "a");
        assert_eq!(table.rows[0].index, 1);

        state.track_selection.select_all(2);
        state.track_table(query(&longer, TrackSort::Title, "song b"));
        assert!(state.track_selection.is_empty());
    }

    #[test]
    fn removing_one_copy_names_the_occurrence_and_keeps_the_others() {
        let mut state = UiState::new(AppState::default(), None);
        state.playlist_detail = Some(playlist(&["x", "", "y", "x"], 4));
        let mut reqs = Vec::new();
        state.remove_playlist_entries("p", &[3], &mut reqs);
        assert!(matches!(
            &reqs[0],
            UiRequest::RemoveFromPlaylist { entries, keep_other_copies: true, .. }
                if *entries == [("x".to_owned(), 1)]
        ));
        let shown = state.playlist_detail.as_ref().unwrap();
        assert_eq!(shown.item_list().len(), 4);
        assert_eq!(shown.total_items(), 4);
        assert!(!state.begin_playlist_edit("p"));
        state.remove_playlist_entries("p", &[0], &mut reqs);
        assert_eq!(reqs.len(), 1);
        state.finish_playlist_edit("p");
        assert!(state.playlist_detail.is_none());
        assert!(state.pending_playlist_edits.is_empty());

        // All copies picked and everything loaded: a plain removal is enough.
        let all = PlaylistPicks::new(&playlist(&["x", "y", "x"], 3), &[0, 2]);
        assert!(!all.keep_other_copies);
        // More copies may follow in the part that is not loaded yet.
        assert!(PlaylistPicks::new(&playlist(&["x", "y"], 9), &[0]).keep_other_copies);
    }

    #[test]
    fn only_visible_rows_are_drawn_and_the_height_stays_the_same() {
        let ctx = egui::Context::default();
        let mut drawn = Vec::new();
        let mut height = 0.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(400.0, 300.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            drawn.clear();
            egui::ScrollArea::vertical()
                .vertical_scroll_offset(5_000.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let top = ui.cursor().top();
                    visible_rows(ui, 1_000, 46.0, |_, index| drawn.push(index));
                    height = ui.cursor().top() - top;
                });
        });
        output.textures_delta.clear();
        assert_eq!(height, 50_000.0);
        assert!(drawn.contains(&100) && drawn.contains(&105), "{drawn:?}");
        assert!(drawn.len() < 12, "{drawn:?}");
    }
}
