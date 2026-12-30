use rusqlite::Connection;

use super::StoreError;

pub(crate) const SCHEMA_VERSION: u32 = 10;

pub(super) fn configure_and_migrate(conn: &mut Connection) -> Result<(), StoreError> {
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
        tx.pragma_update(None, "user_version", 8_u32)?;
        tx.commit()?;
    }
    if current_version < 9 {
        let tx = conn.transaction()?;
        tx.execute_batch("ALTER TABLE play_history ADD COLUMN listened_ms INTEGER;
            CREATE TABLE imported_skips(uri TEXT NOT NULL, skipped_at INTEGER NOT NULL, PRIMARY KEY(uri, skipped_at));
            INSERT OR IGNORE INTO imported_skips SELECT track_uri,last_skipped_at FROM track_feedback WHERE last_skipped_at>0;")?;
        tx.pragma_update(None, "user_version", 9_u32)?;
        tx.commit()?;
    }
    if current_version < 10 {
        let tx = conn.transaction()?;
        // Remove pre-existing exact (uri, played_at) duplicates before creating the unique index,
        // keeping the row with the largest listened_ms (or highest id).
        tx.execute_batch(
            "DELETE FROM play_history
             WHERE id NOT IN (
                 SELECT id FROM (
                     SELECT id,
                            ROW_NUMBER() OVER (
                                PARTITION BY uri, played_at
                                ORDER BY COALESCE(listened_ms, -1) DESC, id DESC
                            ) AS rn
                     FROM play_history
                 )
                 WHERE rn = 1
             );
             DROP INDEX IF EXISTS idx_play_history_uri_played;
             CREATE UNIQUE INDEX IF NOT EXISTS idx_play_history_uri_played_at
                 ON play_history (uri, played_at);
             CREATE INDEX IF NOT EXISTS idx_api_cache_expiry
                 ON api_cache (updated_at + ttl_secs);
             CREATE INDEX IF NOT EXISTS idx_discovery_uri_map_resolved
                 ON discovery_uri_map (resolved_at);
             CREATE INDEX IF NOT EXISTS idx_artist_releases_fetched
                 ON artist_releases (fetched_at);
             CREATE INDEX IF NOT EXISTS idx_similar_artists_updated
                 ON similar_artists_cache (updated_at);
             CREATE INDEX IF NOT EXISTS idx_audio_features_fetched
                 ON audio_features_cache (source, fetched_at);
             CREATE INDEX IF NOT EXISTS idx_playlist_snapshots_updated
                 ON playlist_snapshots (updated_at);",
        )?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
    }
    Ok(())
}
