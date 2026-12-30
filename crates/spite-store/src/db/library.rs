use std::sync::atomic::Ordering;

use rusqlite::{OptionalExtension, params};
use serde::Deserialize;

use super::{
    FOLDER_SEQ, LocalTrackRow, PlaylistFolder, PlaylistSnapshotRow, SmartPlaylistRow, Store,
    StoreError,
};
use crate::time::now_epoch_secs;

impl Store {
    // -----------------------------------------------------------------------
    // Playlist Snapshots & Tracks
    // -----------------------------------------------------------------------

    pub fn get_playlist_snapshot(
        &self,
        playlist_id: &str,
    ) -> Result<Option<PlaylistSnapshotRow>, StoreError> {
        let guard = self.reader.lock();
        guard
            .query_row(
                "SELECT snapshot_id, metadata_json, updated_at
                 FROM playlist_snapshots
                 WHERE playlist_id = ?1",
                params![playlist_id],
                |r| {
                    Ok(PlaylistSnapshotRow {
                        playlist_id: playlist_id.to_owned(),
                        snapshot_id: r.get(0)?,
                        metadata_json: r.get(1)?,
                        updated_at: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    pub fn get_playlist_tracks(&self, playlist_id: &str) -> Result<Vec<String>, StoreError> {
        let guard = self.reader.lock();
        let mut stmt = guard.prepare(
            "SELECT track_json FROM playlist_tracks
             WHERE playlist_id = ?1
             ORDER BY position ASC",
        )?;
        let rows = stmt
            .query_map(params![playlist_id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    pub fn replace_playlist_snapshot(
        &self,
        playlist_id: &str,
        snapshot_id: &str,
        metadata_json: &str,
        track_jsons: &[String],
    ) -> Result<(), StoreError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let now = now_epoch_secs();
        tx.execute(
            "INSERT INTO playlist_snapshots (playlist_id, snapshot_id, metadata_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(playlist_id) DO UPDATE SET
               snapshot_id = excluded.snapshot_id,
               metadata_json = excluded.metadata_json,
               updated_at = excluded.updated_at",
            params![playlist_id, snapshot_id, metadata_json, now],
        )?;
        tx.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO playlist_tracks (playlist_id, position, track_json)
                 VALUES (?1, ?2, ?3)",
            )?;
            for (idx, json) in track_jsons.iter().enumerate() {
                stmt.execute(params![playlist_id, idx as i64, json])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Upserts a fetched page of playlist tracks at `[offset .. offset + tracks.len()]`
    /// so playlists longer than page 1 (100 items) remain complete in SQLite.
    pub fn upsert_playlist_tracks_page(
        &self,
        playlist_id: &str,
        offset: usize,
        track_jsons: &[String],
    ) -> Result<(), StoreError> {
        if track_jsons.is_empty() {
            return Ok(());
        }
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO playlist_tracks (playlist_id, position, track_json)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(playlist_id, position) DO UPDATE SET
                   track_json = excluded.track_json",
            )?;
            for (i, json) in track_jsons.iter().enumerate() {
                stmt.execute(params![playlist_id, (offset + i) as i64, json])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Playlist Folders (Schema v4)
    // -----------------------------------------------------------------------

    pub fn list_playlist_folders(&self) -> Result<Vec<PlaylistFolder>, StoreError> {
        let guard = self.reader.lock();
        let mut folder_stmt = guard.prepare(
            "SELECT id, name, sort_order, collapsed
             FROM playlist_folders
             ORDER BY sort_order ASC, created_at ASC, id ASC",
        )?;
        let mut folders = folder_stmt
            .query_map([], |r| {
                let collapsed_int: i64 = r.get(3)?;
                Ok(PlaylistFolder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    sort_order: r.get(2)?,
                    collapsed: collapsed_int != 0,
                    playlist_ids: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut item_stmt = guard.prepare(
            "SELECT folder_id, playlist_id
             FROM playlist_folder_items
             ORDER BY sort_order ASC, playlist_id ASC",
        )?;
        let pairs = item_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (folder_id, playlist_id) in pairs {
            if let Some(folder) = folders.iter_mut().find(|f| f.id == folder_id) {
                folder.playlist_ids.push(playlist_id);
            }
        }
        Ok(folders)
    }

    pub fn create_playlist_folder(&self, name: &str) -> Result<PlaylistFolder, StoreError> {
        let trimmed = name.trim();
        let folder_name = if trimmed.is_empty() {
            "New Folder"
        } else {
            trimmed
        };
        let guard = self.conn.lock();
        let now = now_epoch_secs();
        let seq = FOLDER_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("folder_{now}_{seq}");
        let next_order: i64 = guard
            .query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM playlist_folders",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        guard.execute(
            "INSERT INTO playlist_folders (id, name, sort_order, collapsed, created_at)
             VALUES (?1, ?2, ?3, 0, ?4)",
            params![id, folder_name, next_order, now],
        )?;
        Ok(PlaylistFolder {
            id,
            name: folder_name.to_owned(),
            sort_order: next_order,
            collapsed: false,
            playlist_ids: Vec::new(),
        })
    }

    pub fn rename_playlist_folder(&self, folder_id: &str, name: &str) -> Result<bool, StoreError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let guard = self.conn.lock();
        let changed = guard.execute(
            "UPDATE playlist_folders SET name = ?1 WHERE id = ?2",
            params![trimmed, folder_id],
        )?;
        Ok(changed > 0)
    }

    pub fn set_playlist_folder_collapsed(
        &self,
        folder_id: &str,
        collapsed: bool,
    ) -> Result<bool, StoreError> {
        let guard = self.conn.lock();
        let changed = guard.execute(
            "UPDATE playlist_folders SET collapsed = ?1 WHERE id = ?2",
            params![if collapsed { 1_i64 } else { 0_i64 }, folder_id],
        )?;
        Ok(changed > 0)
    }

    pub fn delete_playlist_folder(&self, folder_id: &str) -> Result<bool, StoreError> {
        let guard = self.conn.lock();
        let removed = guard.execute(
            "DELETE FROM playlist_folders WHERE id = ?1",
            params![folder_id],
        )?;
        Ok(removed > 0)
    }

    pub fn move_playlist_to_folder(
        &self,
        playlist_id: &str,
        folder_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let pid = normalize_playlist_id(playlist_id);
        if pid.is_empty() {
            return Ok(());
        }
        let guard = self.conn.lock();
        match folder_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(fid) => {
                let next_order: i64 = guard
                    .query_row(
                        "SELECT COALESCE(MAX(sort_order) + 1, 0)
                         FROM playlist_folder_items
                         WHERE folder_id = ?1",
                        params![fid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                guard.execute(
                    "INSERT INTO playlist_folder_items (playlist_id, folder_id, sort_order)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(playlist_id) DO UPDATE SET
                       folder_id = excluded.folder_id,
                       sort_order = excluded.sort_order",
                    params![pid, fid, next_order],
                )?;
            }
            None => {
                guard.execute(
                    "DELETE FROM playlist_folder_items WHERE playlist_id = ?1",
                    params![pid],
                )?;
            }
        }
        Ok(())
    }

    pub fn export_playlist_folders_json(&self) -> Result<String, StoreError> {
        let folders = self.list_playlist_folders()?;
        Ok(serde_json::to_string_pretty(&folders)?)
    }

    /// Imports playlist folders from either spitefy's exported JSON (`Vec<PlaylistFolder>` or
    /// `{ "folders": [...] }`) or common Spotify folder JSON exports (`{ "items": [...] }`
    /// with `type: "folder"` + playlist URIs/IDs).
    pub fn import_playlist_folders_json(&self, raw: &str) -> Result<usize, StoreError> {
        let imported = parse_imported_folders(raw)?;
        if imported.is_empty() {
            return Ok(0);
        }
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let now = now_epoch_secs();
        let mut count = 0_usize;

        for spec in imported {
            let folder_name = spec.name.trim();
            if folder_name.is_empty() {
                continue;
            }
            let existing_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM playlist_folders WHERE LOWER(name) = LOWER(?1) LIMIT 1",
                    params![folder_name],
                    |r| r.get(0),
                )
                .optional()?;

            let folder_id = if let Some(id) = existing_id {
                id
            } else {
                let seq = FOLDER_SEQ.fetch_add(1, Ordering::Relaxed);
                // A folder with this ID may exist under a new name. Replacing it would cascade
                // and delete its playlists, so import under a fresh ID instead.
                let id_taken = tx
                    .query_row(
                        "SELECT 1 FROM playlist_folders WHERE id = ?1",
                        params![spec.id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                let id = if spec.id.is_empty() || id_taken {
                    format!("folder_{now}_{seq}")
                } else {
                    spec.id.clone()
                };
                let next_order: i64 = tx
                    .query_row(
                        "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM playlist_folders",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                tx.execute(
                    "INSERT INTO playlist_folders (id, name, sort_order, collapsed, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        id,
                        folder_name,
                        next_order,
                        if spec.collapsed { 1_i64 } else { 0_i64 },
                        now
                    ],
                )?;
                id
            };

            let mut item_order: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(sort_order) + 1, 0)
                     FROM playlist_folder_items
                     WHERE folder_id = ?1",
                    params![folder_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);

            for raw_pid in spec.playlist_ids {
                let pid = normalize_playlist_id(&raw_pid);
                if pid.is_empty() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO playlist_folder_items (playlist_id, folder_id, sort_order)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(playlist_id) DO UPDATE SET
                       folder_id = excluded.folder_id,
                       sort_order = excluded.sort_order",
                    params![pid, folder_id, item_order],
                )?;
                item_order += 1;
            }
            count += 1;
        }
        tx.commit()?;
        Ok(count)
    }

    // -----------------------------------------------------------------------
    // Smart playlists
    // -----------------------------------------------------------------------

    pub fn list_smart_playlists(&self) -> Result<Vec<SmartPlaylistRow>, StoreError> {
        let guard = self.reader.lock();
        let mut stmt = guard.prepare(
            "SELECT id, name, rules_json, sort_by, limit_count, updated_at
             FROM smart_playlists
             ORDER BY updated_at DESC, name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SmartPlaylistRow {
                id: r.get(0)?,
                name: r.get(1)?,
                rules_json: r.get(2)?,
                sort_by: r.get(3)?,
                limit_count: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_smart_playlist(
        &self,
        id: &str,
        name: &str,
        rules_json: &str,
        sort_by: &str,
        limit_count: Option<i64>,
    ) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        guard.execute(
            "INSERT INTO smart_playlists (id, name, rules_json, sort_by, limit_count, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 rules_json = excluded.rules_json,
                 sort_by = excluded.sort_by,
                 limit_count = excluded.limit_count,
                 updated_at = excluded.updated_at",
            params![id, name, rules_json, sort_by, limit_count, now_epoch_secs()],
        )?;
        Ok(())
    }

    pub fn delete_smart_playlist(&self, id: &str) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        guard.execute("DELETE FROM smart_playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Local tracks index
    // -----------------------------------------------------------------------

    pub fn load_local_tracks(&self) -> Result<Vec<LocalTrackRow>, StoreError> {
        let guard = self.reader.lock();
        let mut stmt = guard.prepare(
            "SELECT path, mtime_secs, size_bytes, track_json
             FROM local_tracks
             ORDER BY path ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LocalTrackRow {
                path: r.get(0)?,
                mtime_secs: r.get(1)?,
                size_bytes: r.get(2)?,
                track_json: r.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn replace_local_tracks(&self, rows: &[LocalTrackRow]) -> Result<(), StoreError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        tx.execute("DELETE FROM local_tracks", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO local_tracks (path, mtime_secs, size_bytes, track_json)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for row in rows {
                stmt.execute(params![
                    row.path,
                    row.mtime_secs,
                    row.size_bytes,
                    row.track_json
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn normalize_playlist_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("spotify:playlist:") {
        return rest.trim().to_owned();
    }
    trimmed.to_owned()
}

fn parse_imported_folders(raw: &str) -> Result<Vec<PlaylistFolder>, StoreError> {
    if let Ok(direct) = serde_json::from_str::<Vec<PlaylistFolder>>(raw) {
        return Ok(direct);
    }
    #[derive(Deserialize)]
    struct WrappedFolders {
        #[serde(default)]
        folders: Vec<PlaylistFolder>,
    }
    if let Ok(wrapped) = serde_json::from_str::<WrappedFolders>(raw)
        && !wrapped.folders.is_empty()
    {
        return Ok(wrapped.folders);
    }

    // Fallback: parse Spotify Web Player / Spicetify folder tree JSON recursively.
    let root: serde_json::Value = serde_json::from_str(raw)?;
    let mut out = Vec::new();
    collect_spotify_folder_nodes(&root, &mut out);
    Ok(out)
}

fn collect_spotify_folder_nodes(node: &serde_json::Value, out: &mut Vec<PlaylistFolder>) {
    let Some(obj) = node.as_object() else {
        if let Some(arr) = node.as_array() {
            for entry in arr {
                collect_spotify_folder_nodes(entry, out);
            }
        }
        return;
    };

    let children = obj
        .get("children")
        .or_else(|| obj.get("items"))
        .or_else(|| obj.get("contents"))
        .and_then(|v| v.as_array());

    let node_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or_default();
    let is_folder = node_type.eq_ignore_ascii_case("folder")
        || (obj.get("name").is_some() && children.is_some());

    if is_folder
        && let Some(name) = obj.get("name").and_then(|v| v.as_str())
        && let Some(child_arr) = children
    {
        let mut playlist_ids = Vec::new();
        for child in child_arr {
            if let Some(pid) = child
                .as_str()
                .map(normalize_playlist_id)
                .filter(|s| !s.is_empty())
            {
                playlist_ids.push(pid);
            } else if let Some(cobj) = child.as_object() {
                let ctype = cobj.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if !ctype.eq_ignore_ascii_case("folder")
                    && let Some(uri_or_id) = cobj
                        .get("uri")
                        .or_else(|| cobj.get("id"))
                        .and_then(|v| v.as_str())
                {
                    let pid = normalize_playlist_id(uri_or_id);
                    if !pid.is_empty() {
                        playlist_ids.push(pid);
                    }
                } else {
                    collect_spotify_folder_nodes(child, out);
                }
            }
        }
        out.push(PlaylistFolder {
            id: String::new(),
            name: name.to_owned(),
            sort_order: out.len() as i64,
            collapsed: false,
            playlist_ids,
        });
        return;
    }

    if let Some(child_arr) = children {
        for entry in child_arr {
            collect_spotify_folder_nodes(entry, out);
        }
    }
}
