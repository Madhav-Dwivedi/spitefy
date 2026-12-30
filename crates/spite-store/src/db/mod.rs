mod cache;
mod history;
mod library;
mod migrations;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use parking_lot::Mutex;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(test)]
pub(crate) use migrations::SCHEMA_VERSION;
use migrations::configure_and_migrate;

pub(super) static FOLDER_SEQ: AtomicU64 = AtomicU64::new(1);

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
    #[serde(default)]
    pub listened_ms: Option<u64>,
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
///
/// File-backed stores keep a dedicated read-only connection alongside the writer
/// connection so concurrent readers do not block behind writers under WAL mode.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    reader: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(db_path: &Path) -> Result<Arc<Self>, StoreError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(db_path)?;
        configure_and_migrate(&mut conn)?;
        let reader_conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        reader_conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA query_only = ON;",
        )?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
            reader: Arc::new(Mutex::new(reader_conn)),
        }))
    }

    pub fn open_in_memory() -> Result<Arc<Self>, StoreError> {
        let mut conn = Connection::open_in_memory()?;
        configure_and_migrate(&mut conn)?;
        let conn = Arc::new(Mutex::new(conn));
        let reader = Arc::clone(&conn);
        Ok(Arc::new(Self { conn, reader }))
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        let guard = self.reader.lock();
        let v: u32 = guard.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(v)
    }

    // -----------------------------------------------------------------------
    // Diagnostics
    // -----------------------------------------------------------------------

    pub fn stats(&self) -> Result<StoreStats, StoreError> {
        let guard = self.reader.lock();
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
