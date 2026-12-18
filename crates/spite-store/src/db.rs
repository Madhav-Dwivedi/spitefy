use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const SCHEMA_VERSION: u32 = 2;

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

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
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
        let conn = Connection::open(db_path)?;
        configure_and_migrate(&conn)?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
        }))
    }

    pub fn open_in_memory() -> Result<Arc<Self>, StoreError> {
        let conn = Connection::open_in_memory()?;
        configure_and_migrate(&conn)?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
        }))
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
               etag = COALESCE(excluded.etag, api_cache.etag),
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
        let removed = guard.execute(
            "DELETE FROM api_cache WHERE (updated_at + ttl_secs) <= ?1",
            params![now],
        )?;
        Ok(removed)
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
                "UPDATE play_history SET played_at = ?1, track_json = ?2 WHERE id = ?3",
                params![played_at, track_json, row_id],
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

    pub fn recent_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, StoreError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT id, uri, track_json, context_uri, played_at
             FROM play_history
             ORDER BY played_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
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

fn configure_and_migrate(conn: &Connection) -> Result<(), StoreError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    let current_version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current_version < 1 {
        conn.execute_batch(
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
        conn.pragma_update(None, "user_version", 1_u32)?;
    }
    if current_version < 2 {
        conn.execute_batch(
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
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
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
}
