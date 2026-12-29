use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::time::now_epoch_secs;

const SCHEMA_VERSION: u32 = 8;
static FOLDER_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedEntry {
    pub cache_key: String,
    pub etag: Option<String>,
    pub payload_json: String,
    pub updated_at: i64,
    pub ttl_secs: i64,
    pub is_fresh: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistSnapshotRow {
    pub playlist_id: String,
    pub snapshot_id: String,
    pub metadata_json: String,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub id: i64,
    pub uri: String,
    pub track_json: String,
    pub context_uri: Option<String>,
    pub played_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtistReleaseRow {
    pub artist_id: String,
    pub album_id: String,
    pub release_date: String,
    pub album_json: String,
    pub fetched_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryMapping {
    pub lookup_key: String,
    pub spotify_uri: Option<String>,
    pub payload_json: Option<String>,
    pub resolved_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlocklistEntry {
    pub kind: String,
    pub target_key: String,
    pub display_name: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistFolder {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub collapsed: bool,
    pub playlist_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrackRow {
    pub path: String,
    pub mtime_secs: i64,
    pub size_bytes: i64,
    pub track_json: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartPlaylistRow {
    pub id: String,
    pub name: String,
    pub rules_json: String,
    pub sort_by: String,
    pub limit_count: Option<i64>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioFeaturesRow {
    pub track_id: String,
    pub bpm: Option<f32>,
    pub energy: Option<f32>,
    pub danceability: Option<f32>,
    pub valence: Option<f32>,
    pub acousticness: Option<f32>,
    pub instrumentalness: Option<f32>,
    pub speechiness: Option<f32>,
    pub liveness: Option<f32>,
    pub loudness: Option<f32>,
    pub key_pc: Option<i32>,
    pub mode: Option<i32>,
    pub source: String,
    pub fetched_at: i64,
}

impl AudioFeaturesRow {
    pub fn is_not_found(&self) -> bool {
        self.source == "not_found"
    }

    pub fn has_real_features(&self) -> bool {
        !self.is_not_found()
            && (self.bpm.is_some()
                || self.energy.is_some()
                || self.valence.is_some()
                || self.danceability.is_some())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackFeedbackRow {
    pub track_uri: String,
    pub completed_plays: u32,
    pub skip_count: u32,
    pub last_played_at: i64,
    pub last_skipped_at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreStats {
    pub api_cache_rows: u64,
    pub playlist_snapshots: u64,
    pub play_history_rows: u64,
    pub artist_releases_rows: u64,
    pub discovery_mappings: u64,
    #[serde(default)]
    pub blocklist_entries: u64,
}

/// Thread-safe handle to the bundled SQLite store.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(db_path: &Path) -> Result<Arc<Self>, StoreError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(db_path)?;
        configure_and_migrate(&mut conn)?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
        }))
    }

    pub fn open_in_memory() -> Result<Arc<Self>, StoreError> {
        let mut conn = Connection::open_in_memory()?;
        configure_and_migrate(&mut conn)?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
        }))
    }

    pub fn get_similar_artists_cache(
        &self,
        artist_id: &str,
        max_age_secs: i64,
    ) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock();
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT similar_json, updated_at FROM similar_artists_cache WHERE artist_id = ?1",
                params![artist_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let now = now_epoch_secs();
        Ok(row.and_then(|(json, updated_at)| {
            (now.saturating_sub(updated_at) <= max_age_secs).then_some(json)
        }))
    }

    pub fn put_similar_artists_cache(
        &self,
        artist_id: &str,
        similar_json: &str,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO similar_artists_cache (artist_id, similar_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(artist_id) DO UPDATE SET
                 similar_json = excluded.similar_json,
                 updated_at = excluded.updated_at",
            params![artist_id, similar_json, now_epoch_secs()],
        )?;
        Ok(())
    }

    pub fn get_genre_mix_cache(
        &self,
        slug: &str,
        max_age_secs: i64,
    ) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.conn.lock();
        let row: Option<(String, String, i64)> = conn
            .query_row(
                "SELECT title, tracks_json, updated_at FROM genre_mix_cache WHERE slug = ?1",
                params![slug],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let now = now_epoch_secs();
        Ok(row.and_then(|(title, json, updated_at)| {
            (now.saturating_sub(updated_at) <= max_age_secs).then_some((title, json))
        }))
    }

    pub fn put_genre_mix_cache(
        &self,
        slug: &str,
        title: &str,
        tracks_json: &str,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO genre_mix_cache (slug, title, tracks_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(slug) DO UPDATE SET
                 title = excluded.title,
                 tracks_json = excluded.tracks_json,
                 updated_at = excluded.updated_at",
            params![slug, title, tracks_json, now_epoch_secs()],
        )?;
        Ok(())
    }

    /// Searches cached playlist tracks & play history offline by case-insensitive substring.
    pub fn search_cached_track_jsons(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let pattern = format!("%{needle}%");
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT track_json FROM (
                 SELECT track_json, 0 AS prio FROM playlist_tracks WHERE LOWER(track_json) LIKE ?1
                 UNION ALL
                 SELECT track_json, 1 AS prio FROM play_history WHERE LOWER(track_json) LIKE ?1
             ) ORDER BY prio ASC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pattern, limit as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_history_since(
        &self,
        since_epoch: i64,
        limit: usize,
    ) -> Result<Vec<HistoryRecord>, StoreError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, uri, track_json, context_uri, played_at
             FROM play_history
             WHERE played_at >= ?1
             ORDER BY played_at DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![since_epoch, limit as i64], |r| {
                Ok(HistoryRecord {
                    id: r.get(0)?,
                    uri: r.get(1)?,
                    track_json: r.get(2)?,
                    context_uri: r.get(3)?,
                    played_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        let guard = self.conn.lock();
        let v: u32 = guard.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(v)
    }

    // -----------------------------------------------------------------------
    // API Cache
    // -----------------------------------------------------------------------

    pub fn get_api_cache(&self, cache_key: &str) -> Result<Option<CachedEntry>, StoreError> {
        self.get_api_cache_at(cache_key, now_epoch_secs())
    }

    pub fn get_api_cache_at(
        &self,
        cache_key: &str,
        now_secs: i64,
    ) -> Result<Option<CachedEntry>, StoreError> {
        let guard = self.conn.lock();
        let row = guard
            .query_row(
                "SELECT etag, payload_json, updated_at, ttl_secs
                 FROM api_cache
                 WHERE cache_key = ?1",
                params![cache_key],
                |r| {
                    let etag: Option<String> = r.get(0)?;
                    let payload_json: String = r.get(1)?;
                    let updated_at: i64 = r.get(2)?;
                    let ttl_secs: i64 = r.get(3)?;
                    Ok((etag, payload_json, updated_at, ttl_secs))
                },
            )
            .optional()?;
        Ok(row.map(|(etag, payload_json, updated_at, ttl_secs)| {
            let is_fresh = ttl_secs > 0 && now_secs < updated_at.saturating_add(ttl_secs);
            CachedEntry {
                cache_key: cache_key.to_owned(),
                etag,
                payload_json,
                updated_at,
                ttl_secs,
                is_fresh,
            }
        }))
    }

    pub fn set_api_cache(
        &self,
        cache_key: &str,
        etag: Option<&str>,
        payload_json: &str,
        ttl_secs: i64,
    ) -> Result<(), StoreError> {
        self.set_api_cache_at(cache_key, etag, payload_json, now_epoch_secs(), ttl_secs)
    }

    pub fn set_api_cache_at(
        &self,
        cache_key: &str,
        etag: Option<&str>,
        payload_json: &str,
        now_secs: i64,
        ttl_secs: i64,
    ) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        guard.execute(
            "INSERT INTO api_cache (cache_key, etag, payload_json, updated_at, ttl_secs)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(cache_key) DO UPDATE SET
               etag = excluded.etag,
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at,
               ttl_secs = excluded.ttl_secs",
            params![cache_key, etag, payload_json, now_secs, ttl_secs],
        )?;
        Ok(())
    }

    pub fn purge_expired_cache(&self) -> Result<usize, StoreError> {
        let guard = self.conn.lock();
        let now = now_epoch_secs();
        let removed_api = guard.execute(
            "DELETE FROM api_cache WHERE (updated_at + ttl_secs) <= ?1",
            params![now],
        )?;
        let pos_cutoff = now.saturating_sub(30 * 86_400);
        let neg_cutoff = now.saturating_sub(7 * 86_400);
        let removed_disc = guard.execute(
            "DELETE FROM discovery_uri_map
             WHERE resolved_at <= ?1
                OR (spotify_uri IS NULL AND resolved_at <= ?2)",
            params![pos_cutoff, neg_cutoff],
        )?;
        Ok(removed_api + removed_disc)
    }

    // -----------------------------------------------------------------------
    // Playlist Snapshots & Tracks
    // -----------------------------------------------------------------------

    pub fn get_playlist_snapshot(
        &self,
        playlist_id: &str,
    ) -> Result<Option<PlaylistSnapshotRow>, StoreError> {
        let guard = self.conn.lock();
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
        let guard = self.conn.lock();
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

    // -----------------------------------------------------------------------
    // Local Play History
    // -----------------------------------------------------------------------

    pub fn record_play(
        &self,
        uri: &str,
        track_json: &str,
        context_uri: Option<&str>,
    ) -> Result<(), StoreError> {
        self.record_play_at(uri, track_json, context_uri, now_epoch_secs())
    }

    pub fn record_play_at(
        &self,
        uri: &str,
        track_json: &str,
        context_uri: Option<&str>,
        played_at: i64,
    ) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        // Avoid duplicate consecutive rows if the same track repeats within 30s.
        let recent_uri: Option<(i64, String, i64)> = guard
            .query_row(
                "SELECT id, uri, played_at FROM play_history ORDER BY played_at DESC, id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((row_id, prev_uri, prev_ts)) = recent_uri
            && prev_uri == uri
            && played_at.saturating_sub(prev_ts) < 30
        {
            guard.execute(
                "UPDATE play_history
                 SET played_at = ?1,
                     track_json = ?2,
                     context_uri = COALESCE(NULLIF(?3, ''), context_uri)
                 WHERE id = ?4",
                params![played_at, track_json, context_uri, row_id],
            )?;
            return Ok(());
        }
        guard.execute(
            "INSERT INTO play_history (uri, track_json, context_uri, played_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![uri, track_json, context_uri, played_at],
        )?;
        Ok(())
    }

    pub fn prune_play_history(&self, keep: usize) -> Result<usize, StoreError> {
        let guard = self.conn.lock();
        let removed = guard.execute(
            "DELETE FROM play_history
             WHERE id NOT IN (
                 SELECT id FROM play_history
                 ORDER BY played_at DESC, id DESC
                 LIMIT ?1
             )",
            params![keep as i64],
        )?;
        Ok(removed)
    }

    /// Removes cached data that belongs to the signed-in Spotify account.
    pub fn clear_account_cache(&self) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        guard.execute(
            "DELETE FROM api_cache
             WHERE cache_key LIKE 'spotify:%' OR cache_key LIKE 'spite:made_for_you:%'",
            [],
        )?;
        guard.execute("DELETE FROM artist_releases", [])?;
        Ok(())
    }

    /// Latest metadata recorded in play history for one track.
    pub fn cached_track_json(&self, uri: &str) -> Result<Option<String>, StoreError> {
        let guard = self.conn.lock();
        let found = guard
            .query_row(
                "SELECT track_json FROM play_history
                 WHERE uri = ?1 ORDER BY played_at DESC, id DESC LIMIT 1",
                params![uri],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found)
    }

    /// Like `recent_history`, without local files. Discovery and mixes need Spotify tracks.
    pub fn recent_spotify_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, StoreError> {
        self.recent_history_matching("spotify:%", limit)
    }

    pub fn recent_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, StoreError> {
        self.recent_history_matching("%", limit)
    }

    fn recent_history_matching(
        &self,
        uri_pattern: &str,
        limit: usize,
    ) -> Result<Vec<HistoryRecord>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT id, uri, track_json, context_uri, played_at
             FROM play_history
             WHERE uri LIKE ?1
             ORDER BY played_at DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![uri_pattern, limit as i64], |r| {
                Ok(HistoryRecord {
                    id: r.get(0)?,
                    uri: r.get(1)?,
                    track_json: r.get(2)?,
                    context_uri: r.get(3)?,
                    played_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -----------------------------------------------------------------------
    // Artist Releases (Followed-Artist Release Radar Cache)
    // -----------------------------------------------------------------------

    pub fn artist_releases_stale(&self, artist_id: &str, ttl_secs: i64) -> Result<bool, StoreError> {
        let guard = self.conn.lock();
        let last_fetched: Option<i64> = guard
            .query_row(
                "SELECT MAX(fetched_at) FROM artist_releases WHERE artist_id = ?1",
                params![artist_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(match last_fetched {
            Some(ts) => now_epoch_secs() >= ts.saturating_add(ttl_secs),
            None => true,
        })
    }

    pub fn upsert_artist_releases(
        &self,
        artist_id: &str,
        releases: &[(&str, &str, &str)], // (album_id, release_date, album_json)
    ) -> Result<(), StoreError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let now = now_epoch_secs();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO artist_releases (artist_id, album_id, release_date, album_json, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(artist_id, album_id) DO UPDATE SET
                   release_date = excluded.release_date,
                   album_json = excluded.album_json,
                   fetched_at = excluded.fetched_at",
            )?;
            for (album_id, release_date, album_json) in releases {
                stmt.execute(params![artist_id, album_id, release_date, album_json, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn latest_artist_releases(&self, limit: usize) -> Result<Vec<ArtistReleaseRow>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT artist_id, album_id, release_date, album_json, fetched_at
             FROM artist_releases
             ORDER BY release_date DESC, album_id ASC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(ArtistReleaseRow {
                    artist_id: r.get(0)?,
                    album_id: r.get(1)?,
                    release_date: r.get(2)?,
                    album_json: r.get(3)?,
                    fetched_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -----------------------------------------------------------------------
    // Discovery URI Mapping Cache (ListenBrainz / MusicBrainz -> Spotify URI)
    // -----------------------------------------------------------------------

    pub fn get_discovery_mapping(
        &self,
        lookup_key: &str,
        max_age_secs: i64,
    ) -> Result<Option<DiscoveryMapping>, StoreError> {
        let guard = self.conn.lock();
        let row = guard
            .query_row(
                "SELECT spotify_uri, payload_json, resolved_at
                 FROM discovery_uri_map
                 WHERE lookup_key = ?1",
                params![lookup_key],
                |r| {
                    Ok(DiscoveryMapping {
                        lookup_key: lookup_key.to_owned(),
                        spotify_uri: r.get(0)?,
                        payload_json: r.get(1)?,
                        resolved_at: r.get(2)?,
                    })
                },
            )
            .optional()?;
        let now = now_epoch_secs();
        Ok(row.filter(|entry| now < entry.resolved_at.saturating_add(max_age_secs)))
    }

    pub fn set_discovery_mapping(
        &self,
        lookup_key: &str,
        spotify_uri: Option<&str>,
        payload_json: Option<&str>,
    ) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        let now = now_epoch_secs();
        guard.execute(
            "INSERT INTO discovery_uri_map (lookup_key, spotify_uri, payload_json, resolved_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(lookup_key) DO UPDATE SET
               spotify_uri = excluded.spotify_uri,
               payload_json = excluded.payload_json,
               resolved_at = excluded.resolved_at",
            params![lookup_key, spotify_uri, payload_json, now],
        )?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Cached Playlist Pool & Discovery Blocklist
    // -----------------------------------------------------------------------

    pub fn cached_playlist_tracks_sample(&self, limit: usize) -> Result<Vec<String>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT DISTINCT track_json FROM playlist_tracks LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    pub fn add_blocklist_entry(
        &self,
        kind: &str,
        target_key: &str,
        display_name: &str,
    ) -> Result<(), StoreError> {
        let Some((norm_kind, norm_key)) = normalize_blocklist_key(kind, target_key) else {
            return Ok(());
        };
        let label = display_name.trim();
        let display = if label.is_empty() {
            norm_key.as_str()
        } else {
            label
        };
        let guard = self.conn.lock();
        let now = now_epoch_secs();
        guard.execute(
            "INSERT INTO discovery_blocklist (kind, target_key, display_name, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(kind, target_key) DO UPDATE SET
               display_name = excluded.display_name,
               created_at = excluded.created_at",
            params![norm_kind, norm_key, display, now],
        )?;
        Ok(())
    }

    pub fn remove_blocklist_entry(
        &self,
        kind: &str,
        target_key: &str,
    ) -> Result<bool, StoreError> {
        let Some((norm_kind, norm_key)) = normalize_blocklist_key(kind, target_key) else {
            return Ok(false);
        };
        let guard = self.conn.lock();
        let removed = guard.execute(
            "DELETE FROM discovery_blocklist WHERE kind = ?1 AND target_key = ?2",
            params![norm_kind, norm_key],
        )?;
        Ok(removed > 0)
    }

    pub fn list_blocklist(&self) -> Result<Vec<BlocklistEntry>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT kind, target_key, display_name, created_at
             FROM discovery_blocklist
             ORDER BY created_at DESC, target_key ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(BlocklistEntry {
                    kind: r.get(0)?,
                    target_key: r.get(1)?,
                    display_name: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn clear_blocklist(&self) -> Result<usize, StoreError> {
        let guard = self.conn.lock();
        let removed = guard.execute("DELETE FROM discovery_blocklist", [])?;
        Ok(removed)
    }

    // -----------------------------------------------------------------------
    // Playlist Folders (Schema v4)
    // -----------------------------------------------------------------------

    pub fn list_playlist_folders(&self) -> Result<Vec<PlaylistFolder>, StoreError> {
        let guard = self.conn.lock();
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
        let guard = self.conn.lock();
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
        let guard = self.conn.lock();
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
                stmt.execute(params![row.path, row.mtime_secs, row.size_bytes, row.track_json])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Audio features cache & track feedback (Discovery v2)
    // -----------------------------------------------------------------------

    pub fn get_audio_features_batch(
        &self,
        track_ids: &[String],
    ) -> Result<std::collections::HashMap<String, AudioFeaturesRow>, StoreError> {
        let mut out = std::collections::HashMap::new();
        if track_ids.is_empty() {
            return Ok(out);
        }
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT track_id, bpm, energy, danceability, valence, acousticness,
                    instrumentalness, speechiness, liveness, loudness, key_pc, mode,
                    source, fetched_at
             FROM audio_features_cache
             WHERE track_id = ?1",
        )?;
        for id in track_ids {
            if let Some(row) = stmt
                .query_row(params![id], |r| {
                    Ok(AudioFeaturesRow {
                        track_id: r.get(0)?,
                        bpm: r.get::<_, Option<f64>>(1)?.map(|v| v as f32),
                        energy: r.get::<_, Option<f64>>(2)?.map(|v| v as f32),
                        danceability: r.get::<_, Option<f64>>(3)?.map(|v| v as f32),
                        valence: r.get::<_, Option<f64>>(4)?.map(|v| v as f32),
                        acousticness: r.get::<_, Option<f64>>(5)?.map(|v| v as f32),
                        instrumentalness: r.get::<_, Option<f64>>(6)?.map(|v| v as f32),
                        speechiness: r.get::<_, Option<f64>>(7)?.map(|v| v as f32),
                        liveness: r.get::<_, Option<f64>>(8)?.map(|v| v as f32),
                        loudness: r.get::<_, Option<f64>>(9)?.map(|v| v as f32),
                        key_pc: r.get(10)?,
                        mode: r.get(11)?,
                        source: r.get(12)?,
                        fetched_at: r.get(13)?,
                    })
                })
                .optional()?
            {
                out.insert(row.track_id.clone(), row);
            }
        }
        Ok(out)
    }

    pub fn upsert_audio_features_batch(&self, rows: &[AudioFeaturesRow]) -> Result<(), StoreError> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO audio_features_cache (
                    track_id, bpm, energy, danceability, valence, acousticness,
                    instrumentalness, speechiness, liveness, loudness, key_pc, mode,
                    source, fetched_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(track_id) DO UPDATE SET
                    bpm = excluded.bpm,
                    energy = excluded.energy,
                    danceability = excluded.danceability,
                    valence = excluded.valence,
                    acousticness = excluded.acousticness,
                    instrumentalness = excluded.instrumentalness,
                    speechiness = excluded.speechiness,
                    liveness = excluded.liveness,
                    loudness = excluded.loudness,
                    key_pc = excluded.key_pc,
                    mode = excluded.mode,
                    source = excluded.source,
                    fetched_at = excluded.fetched_at",
            )?;
            for row in rows {
                stmt.execute(params![
                    row.track_id,
                    row.bpm.map(f64::from),
                    row.energy.map(f64::from),
                    row.danceability.map(f64::from),
                    row.valence.map(f64::from),
                    row.acousticness.map(f64::from),
                    row.instrumentalness.map(f64::from),
                    row.speechiness.map(f64::from),
                    row.liveness.map(f64::from),
                    row.loudness.map(f64::from),
                    row.key_pc,
                    row.mode,
                    row.source,
                    row.fetched_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_track_completion(&self, track_uri: &str, played_at: i64) -> Result<(), StoreError> {
        self.upsert_track_feedback_counts(track_uri, 1, 0, played_at, 0)
    }

    pub fn record_track_skip(&self, track_uri: &str, skipped_at: i64) -> Result<(), StoreError> {
        self.upsert_track_feedback_counts(track_uri, 0, 1, 0, skipped_at)
    }

    pub fn upsert_track_feedback_counts(
        &self,
        track_uri: &str,
        add_completed: u32,
        add_skips: u32,
        last_played_at: i64,
        last_skipped_at: i64,
    ) -> Result<(), StoreError> {
        let uri = track_uri.trim();
        if uri.is_empty() {
            return Ok(());
        }
        let guard = self.conn.lock();
        guard.execute(
            "INSERT INTO track_feedback (track_uri, completed_plays, skip_count, last_played_at, last_skipped_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(track_uri) DO UPDATE SET
                 completed_plays = track_feedback.completed_plays + excluded.completed_plays,
                 skip_count = track_feedback.skip_count + excluded.skip_count,
                 last_played_at = MAX(track_feedback.last_played_at, excluded.last_played_at),
                 last_skipped_at = MAX(track_feedback.last_skipped_at, excluded.last_skipped_at)",
            params![uri, i64::from(add_completed), i64::from(add_skips), last_played_at, last_skipped_at],
        )?;
        Ok(())
    }

    pub fn list_track_feedback(
        &self,
    ) -> Result<std::collections::HashMap<String, TrackFeedbackRow>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT track_uri, completed_plays, skip_count, last_played_at, last_skipped_at
             FROM track_feedback",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TrackFeedbackRow {
                    track_uri: r.get(0)?,
                    completed_plays: r.get::<_, i64>(1)?.max(0) as u32,
                    skip_count: r.get::<_, i64>(2)?.max(0) as u32,
                    last_played_at: r.get(3)?,
                    last_skipped_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|row| (row.track_uri.clone(), row))
            .collect())
    }

    pub fn recent_skipped_uris(&self, limit: usize) -> Result<Vec<String>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT track_uri
             FROM track_feedback
             WHERE skip_count > 0 AND last_skipped_at > 0
             ORDER BY last_skipped_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Bulk-inserts history rows, skipping any `(uri, played_at)` already present.
    /// Returns `(inserted_count, duplicate_count)`.
    pub fn insert_history_batch_dedup(
        &self,
        rows: &[(String, String, Option<String>, i64)],
    ) -> Result<(usize, usize), StoreError> {
        let (newly_inserted, dupes) = self.insert_history_batch_returning_new(rows)?;
        Ok((newly_inserted.len(), dupes))
    }

    /// Bulk-inserts history rows, skipping any `(uri, played_at)` already present.
    /// Returns `(newly_inserted_uri_and_ts, duplicate_count)` so callers can update
    /// derived feedback counters idempotently.
    pub fn insert_history_batch_returning_new(
        &self,
        rows: &[(String, String, Option<String>, i64)],
    ) -> Result<(Vec<(String, i64)>, usize), StoreError> {
        if rows.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let mut newly_inserted = Vec::new();
        let mut duplicates = 0_usize;
        {
            let mut exists_stmt = tx.prepare(
                "SELECT 1 FROM play_history WHERE uri = ?1 AND played_at = ?2 LIMIT 1",
            )?;
            let mut insert_stmt = tx.prepare(
                "INSERT INTO play_history (uri, track_json, context_uri, played_at)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (uri, track_json, context_uri, played_at) in rows {
                let exists = exists_stmt
                    .query_row(params![uri, played_at], |_| Ok(()))
                    .optional()?
                    .is_some();
                if exists {
                    duplicates += 1;
                } else {
                    insert_stmt.execute(params![uri, track_json, context_uri, played_at])?;
                    newly_inserted.push((uri.clone(), *played_at));
                }
            }
        }
        tx.commit()?;
        Ok((newly_inserted, duplicates))
    }

    // -----------------------------------------------------------------------
    // Diagnostics
    // -----------------------------------------------------------------------

    pub fn stats(&self) -> Result<StoreStats, StoreError> {
        let guard = self.conn.lock();
        let count = |table: &str| -> Result<u64, rusqlite::Error> {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            let n: i64 = guard.query_row(&sql, [], |r| r.get(0))?;
            Ok(n.max(0) as u64)
        };
        Ok(StoreStats {
            api_cache_rows: count("api_cache")?,
            playlist_snapshots: count("playlist_snapshots")?,
            play_history_rows: count("play_history")?,
            artist_releases_rows: count("artist_releases")?,
            discovery_mappings: count("discovery_uri_map")?,
            blocklist_entries: count("discovery_blocklist")?,
        })
    }
}

fn normalize_blocklist_key(kind: &str, target_key: &str) -> Option<(&'static str, String)> {
    let trimmed = target_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "track" => Some(("track", trimmed.to_owned())),
        "artist" => Some(("artist", trimmed.to_lowercase())),
        _ => None,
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

    let node_type = obj
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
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

fn configure_and_migrate(conn: &mut Connection) -> Result<(), StoreError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    let current_version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current_version < 1 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS api_cache (
                 cache_key TEXT PRIMARY KEY,
                 etag TEXT,
                 payload_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 ttl_secs INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS playlist_snapshots (
                 playlist_id TEXT PRIMARY KEY,
                 snapshot_id TEXT NOT NULL,
                 metadata_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS playlist_tracks (
                 playlist_id TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 track_json TEXT NOT NULL,
                 PRIMARY KEY (playlist_id, position)
             );

             CREATE TABLE IF NOT EXISTS play_history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 uri TEXT NOT NULL,
                 track_json TEXT NOT NULL,
                 context_uri TEXT,
                 played_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_play_history_played_at
                 ON play_history (played_at DESC, id DESC);

             CREATE TABLE IF NOT EXISTS artist_releases (
                 artist_id TEXT NOT NULL,
                 album_id TEXT NOT NULL,
                 release_date TEXT NOT NULL,
                 album_json TEXT NOT NULL,
                 fetched_at INTEGER NOT NULL,
                 PRIMARY KEY (artist_id, album_id)
             );
             CREATE INDEX IF NOT EXISTS idx_artist_releases_date
                 ON artist_releases (release_date DESC);

             CREATE TABLE IF NOT EXISTS discovery_uri_map (
                 lookup_key TEXT PRIMARY KEY,
                 spotify_uri TEXT,
                 payload_json TEXT,
                 resolved_at INTEGER NOT NULL
             );",
        )?;
        tx.pragma_update(None, "user_version", 1_u32)?;
        tx.commit()?;
    }
    if current_version < 2 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS discovery_blocklist (
                 kind TEXT NOT NULL CHECK (kind IN ('track', 'artist')),
                 target_key TEXT NOT NULL,
                 display_name TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY (kind, target_key)
             );
             CREATE INDEX IF NOT EXISTS idx_discovery_blocklist_created
                 ON discovery_blocklist (created_at DESC);",
        )?;
        tx.pragma_update(None, "user_version", 2_u32)?;
        tx.commit()?;
    }
    if current_version < 3 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_artist_releases_artist_fetched
                 ON artist_releases (artist_id, fetched_at);",
        )?;
        tx.pragma_update(None, "user_version", 3_u32)?;
        tx.commit()?;
    }
    if current_version < 4 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS playlist_folders (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 sort_order INTEGER NOT NULL DEFAULT 0,
                 collapsed INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playlist_folder_items (
                 playlist_id TEXT PRIMARY KEY,
                 folder_id TEXT NOT NULL REFERENCES playlist_folders(id) ON DELETE CASCADE,
                 sort_order INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_playlist_folder_items_folder
                 ON playlist_folder_items (folder_id, sort_order ASC);",
        )?;
        tx.pragma_update(None, "user_version", 4_u32)?;
        tx.commit()?;
    }
    if current_version < 5 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS similar_artists_cache (
                 artist_id TEXT PRIMARY KEY,
                 similar_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS genre_mix_cache (
                 slug TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 tracks_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        )?;
        tx.pragma_update(None, "user_version", 5_u32)?;
        tx.commit()?;
    }
    if current_version < 6 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS smart_playlists (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 rules_json TEXT NOT NULL,
                 sort_by TEXT NOT NULL,
                 limit_count INTEGER,
                 updated_at INTEGER NOT NULL
             );",
        )?;
        tx.pragma_update(None, "user_version", 6_u32)?;
        tx.commit()?;
    }
    if current_version < 7 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS local_tracks (
                 path TEXT PRIMARY KEY,
                 mtime_secs INTEGER NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 track_json TEXT NOT NULL
             );",
        )?;
        tx.pragma_update(None, "user_version", 7_u32)?;
        tx.commit()?;
    }
    if current_version < 8 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS audio_features_cache (
                 track_id TEXT PRIMARY KEY,
                 bpm REAL,
                 energy REAL,
                 danceability REAL,
                 valence REAL,
                 acousticness REAL,
                 instrumentalness REAL,
                 speechiness REAL,
                 liveness REAL,
                 loudness REAL,
                 key_pc INTEGER,
                 mode INTEGER,
                 source TEXT NOT NULL,
                 fetched_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS track_feedback (
                 track_uri TEXT PRIMARY KEY,
                 completed_plays INTEGER NOT NULL DEFAULT 0,
                 skip_count INTEGER NOT NULL DEFAULT 0,
                 last_played_at INTEGER NOT NULL DEFAULT 0,
                 last_skipped_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_track_feedback_skipped
                 ON track_feedback (last_skipped_at DESC);
             CREATE INDEX IF NOT EXISTS idx_play_history_uri_played
                 ON play_history (uri, played_at);",
        )?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent_on_reopen() {
        let dir = std::env::temp_dir().join(format!("spite_store_mig_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("test.db");

        {
            let store = Store::open(&db_path).unwrap();
            assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
            store
                .set_api_cache("k1", Some("\"e1\""), "{\"ok\":true}", 60)
                .unwrap();
        }
        {
            let reopened = Store::open(&db_path).unwrap();
            assert_eq!(reopened.schema_version().unwrap(), SCHEMA_VERSION);
            let cached = reopened.get_api_cache("k1").unwrap().unwrap();
            assert_eq!(cached.etag.as_deref(), Some("\"e1\""));
            assert!(cached.is_fresh);

            reopened
                .replace_local_tracks(&[LocalTrackRow {
                    path: "D:/Music/test.flac".into(),
                    mtime_secs: 1_700_000_000,
                    size_bytes: 12_345_678,
                    track_json: "{\"name\":\"Test\"}".into(),
                }])
                .unwrap();
            let loaded = reopened.load_local_tracks().unwrap();
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded[0].path, "D:/Music/test.flac");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn api_cache_ttl_and_playlists_and_history_work() {
        let store = Store::open_in_memory().unwrap();

        store
            .set_api_cache_at("home:top", None, "[1,2]", 1_000, 60)
            .unwrap();
        assert!(store.get_api_cache_at("home:top", 1_030).unwrap().unwrap().is_fresh);
        assert!(!store.get_api_cache_at("home:top", 1_061).unwrap().unwrap().is_fresh);

        store
            .replace_playlist_snapshot(
                "pl1",
                "snap_1",
                r#"{"name":"Mix"}"#,
                &[r#"{"uri":"spotify:track:1"}"#.into(), r#"{"uri":"spotify:track:2"}"#.into()],
            )
            .unwrap();
        assert_eq!(
            store.get_playlist_snapshot("pl1").unwrap().unwrap().snapshot_id,
            "snap_1"
        );
        assert_eq!(store.get_playlist_tracks("pl1").unwrap().len(), 2);

        store
            .record_play_at("spotify:track:a", r#"{"name":"A"}"#, None, 100)
            .unwrap();
        store
            .record_play_at("spotify:track:b", r#"{"name":"B"}"#, None, 200)
            .unwrap();
        let hist = store.recent_history(10).unwrap();
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].uri, "spotify:track:b");
        assert_eq!(hist[1].uri, "spotify:track:a");

        store
            .record_play_at("spotify:track:c", r#"{"name":"C"}"#, None, 300)
            .unwrap();
        let removed = store.prune_play_history(2).unwrap();
        assert_eq!(removed, 1);
        let pruned = store.recent_history(10).unwrap();
        assert_eq!(pruned.len(), 2);
        assert_eq!(pruned[0].uri, "spotify:track:c");
        assert_eq!(pruned[1].uri, "spotify:track:b");
    }

    #[test]
    fn discovery_positive_and_negative_mappings_and_releases_sort() {
        let store = Store::open_in_memory().unwrap();
        store
            .upsert_artist_releases(
                "art1",
                &[
                    ("alb1", "2026-01-10", r#"{"name":"Older"}"#),
                    ("alb2", "2026-11-05", r#"{"name":"Newest"}"#),
                ],
            )
            .unwrap();
        let rows = store.latest_artist_releases(10).unwrap();
        assert_eq!(rows[0].album_id, "alb2");
        assert_eq!(rows[1].album_id, "alb1");

        store
            .set_discovery_mapping("artist:unknown", None, None)
            .unwrap();
        let neg = store
            .get_discovery_mapping("artist:unknown", 3600)
            .unwrap()
            .unwrap();
        assert!(neg.spotify_uri.is_none());
    }

    #[test]
    fn blocklist_crud_and_playlist_track_sample_work() {
        let store = Store::open_in_memory().unwrap();
        store
            .add_blocklist_entry("artist", "Linkin Park", "Linkin Park")
            .unwrap();
        store
            .add_blocklist_entry("track", "spotify:track:999", "Skipped Track — Artist")
            .unwrap();

        let entries = store.list_blocklist().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(store.stats().unwrap().blocklist_entries, 2);

        // Artist keys are normalized to lowercase when removing too.
        assert!(store.remove_blocklist_entry("artist", "  LINKIN PARK  ").unwrap());
        assert_eq!(store.list_blocklist().unwrap().len(), 1);
        assert_eq!(store.clear_blocklist().unwrap(), 1);
        assert!(store.list_blocklist().unwrap().is_empty());

        store
            .replace_playlist_snapshot(
                "pl1",
                "s1",
                "{}",
                &[
                    r#"{"uri":"spotify:track:1"}"#.into(),
                    r#"{"uri":"spotify:track:1"}"#.into(),
                    r#"{"uri":"spotify:track:2"}"#.into(),
                ],
            )
            .unwrap();
        let sample = store.cached_playlist_tracks_sample(10).unwrap();
        assert_eq!(sample.len(), 2);
    }

    #[test]
    fn etag_clears_context_backfills_and_cache_purges_discovery() {
        let store = Store::open_in_memory().unwrap();
        store
            .set_api_cache_at("k", Some("\"v1\""), "{}", 1000, 60)
            .unwrap();
        store.set_api_cache_at("k", None, "{}", 1010, 60).unwrap();
        assert_eq!(store.get_api_cache("k").unwrap().unwrap().etag, None);

        store
            .record_play_at("spotify:track:x", r#"{"name":"X"}"#, None, 500)
            .unwrap();
        store
            .record_play_at(
                "spotify:track:x",
                r#"{"name":"X"}"#,
                Some("spotify:playlist:ctx1"),
                510,
            )
            .unwrap();
        let hist = store.recent_history(5).unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].context_uri.as_deref(), Some("spotify:playlist:ctx1"));

        // Backdated negative & positive mappings purge when stale.
        {
            let conn = store.conn.lock();
            conn.execute(
                "INSERT INTO discovery_uri_map (lookup_key, spotify_uri, payload_json, resolved_at)
                 VALUES ('neg_old', NULL, NULL, 100), ('pos_old', 'spotify:track:1', '{}', 100)",
                [],
            )
            .unwrap();
        }
        let purged = store.purge_expired_cache().unwrap();
        assert!(purged >= 2);
    }

    #[test]
    fn playlist_folders_crud_and_spotify_json_import_work() {
        let store = Store::open_in_memory().unwrap();
        let rock = store.create_playlist_folder("Rock").unwrap();
        assert_eq!(rock.name, "Rock");
        store.move_playlist_to_folder("pl1", Some(&rock.id)).unwrap();
        store
            .move_playlist_to_folder("spotify:playlist:pl2", Some(&rock.id))
            .unwrap();
        assert!(store.set_playlist_folder_collapsed(&rock.id, true).unwrap());
        assert!(store.rename_playlist_folder(&rock.id, "Alt Rock").unwrap());

        let folders = store.list_playlist_folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].name, "Alt Rock");
        assert!(folders[0].collapsed);
        assert_eq!(folders[0].playlist_ids, vec!["pl1", "pl2"]);

        let exported = store.export_playlist_folders_json().unwrap();
        assert!(store.delete_playlist_folder(&rock.id).unwrap());
        assert!(store.list_playlist_folders().unwrap().is_empty());

        let imported = store.import_playlist_folders_json(&exported).unwrap();
        assert_eq!(imported, 1);
        let reloaded = store.list_playlist_folders().unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].playlist_ids, vec!["pl1", "pl2"]);

        let spotify_tree = r#"{
            "type": "folder",
            "name": "Workout",
            "children": [
                { "type": "playlist", "uri": "spotify:playlist:w1" },
                { "type": "playlist", "uri": "spotify:playlist:w2" }
            ]
        }"#;
        let tree_count = store.import_playlist_folders_json(spotify_tree).unwrap();
        assert_eq!(tree_count, 1);
        let all = store.list_playlist_folders().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].name, "Workout");
        assert_eq!(all[1].playlist_ids, vec!["w1", "w2"]);

        store.move_playlist_to_folder("w1", None).unwrap();
        let after_unassign = store.list_playlist_folders().unwrap();
        assert_eq!(after_unassign[1].playlist_ids, vec!["w2"]);
    }

    #[test]
    fn importing_a_renamed_folder_keeps_the_existing_one() {
        let store = Store::open_in_memory().unwrap();
        let folder = store.create_playlist_folder("Rock").unwrap();
        store.move_playlist_to_folder("pl1", Some(&folder.id)).unwrap();
        let exported = store.export_playlist_folders_json().unwrap();
        store.rename_playlist_folder(&folder.id, "Alt Rock").unwrap();
        store.move_playlist_to_folder("pl2", Some(&folder.id)).unwrap();

        store.import_playlist_folders_json(&exported).unwrap();

        let folders = store.list_playlist_folders().unwrap();
        let find = |name: &str| folders.iter().find(|f| f.name == name).unwrap();
        assert_eq!(folders.len(), 2);
        assert!(find("Alt Rock").playlist_ids.contains(&"pl2".to_owned()));
        assert_ne!(find("Alt Rock").id, find("Rock").id);
    }

    #[test]
    fn spotify_history_skips_local_files() {
        let store = Store::open_in_memory().unwrap();
        store.record_play_at("spotify:track:a", r#"{"name":"A"}"#, None, 100).unwrap();
        store.record_play_at("local:file:C:/b.mp3", r#"{"name":"B"}"#, None, 200).unwrap();

        assert_eq!(store.recent_history(10).unwrap().len(), 2);
        let spotify = store.recent_spotify_history(1).unwrap();
        assert_eq!(spotify.len(), 1);
        assert_eq!(spotify[0].uri, "spotify:track:a");
        assert_eq!(
            store.cached_track_json("local:file:C:/b.mp3").unwrap().as_deref(),
            Some(r#"{"name":"B"}"#)
        );
        assert!(store.cached_track_json("spotify:track:z").unwrap().is_none());
    }

    #[test]
    fn signing_out_clears_only_account_data() {
        let store = Store::open_in_memory().unwrap();
        for key in [
            "spotify:top_tracks:short_term",
            "spite:made_for_you:v1:1",
            "lb:fresh_releases:7",
        ] {
            store.set_api_cache(key, None, "[]", 3600).unwrap();
        }

        store.clear_account_cache().unwrap();

        assert!(store.get_api_cache("spotify:top_tracks:short_term").unwrap().is_none());
        assert!(store.get_api_cache("spite:made_for_you:v1:1").unwrap().is_none());
        assert!(store.get_api_cache("lb:fresh_releases:7").unwrap().is_some());
    }

    #[test]
    fn audio_features_feedback_and_dedup_history_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);

        let af = AudioFeaturesRow {
            track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            bpm: Some(113.4),
            energy: Some(0.91),
            danceability: Some(0.72),
            valence: Some(0.96),
            acousticness: Some(0.02),
            instrumentalness: Some(0.0),
            speechiness: Some(0.04),
            liveness: Some(0.15),
            loudness: Some(-6.2),
            key_pc: Some(8),
            mode: Some(1),
            source: "reccobeats".to_owned(),
            fetched_at: 1_700_000_000,
        };
        store
            .upsert_audio_features_batch(std::slice::from_ref(&af))
            .unwrap();
        let fetched = store
            .get_audio_features_batch(&[af.track_id.clone(), "missing".to_owned()])
            .unwrap();
        assert_eq!(fetched.len(), 1);
        let got = &fetched[&af.track_id];
        assert!(got.has_real_features());
        assert_eq!(got.key_pc, Some(8));
        assert!((got.bpm.unwrap() - 113.4).abs() < 0.01);

        store.record_track_completion("spotify:track:a", 1000).unwrap();
        store.record_track_completion("spotify:track:a", 2000).unwrap();
        store.record_track_skip("spotify:track:a", 2500).unwrap();
        store.record_track_skip("spotify:track:b", 3000).unwrap();

        let fb = store.list_track_feedback().unwrap();
        assert_eq!(fb["spotify:track:a"].completed_plays, 2);
        assert_eq!(fb["spotify:track:a"].skip_count, 1);
        assert_eq!(fb["spotify:track:a"].last_played_at, 2000);
        assert_eq!(
            store.recent_skipped_uris(5).unwrap(),
            vec!["spotify:track:b".to_owned(), "spotify:track:a".to_owned()]
        );

        let batch = vec![
            ("spotify:track:a".to_owned(), "{}".to_owned(), None, 500),
            ("spotify:track:b".to_owned(), "{}".to_owned(), None, 600),
        ];
        assert_eq!(store.insert_history_batch_dedup(&batch).unwrap(), (2, 0));
        assert_eq!(store.insert_history_batch_dedup(&batch).unwrap(), (0, 2));
    }
}
