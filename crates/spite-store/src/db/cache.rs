use rusqlite::{OptionalExtension, params};

use super::{ArtistReleaseRow, BlocklistEntry, CachedEntry, DiscoveryMapping, Store, StoreError};
use crate::time::now_epoch_secs;

impl Store {
    pub fn get_similar_artists_cache(
        &self,
        artist_id: &str,
        max_age_secs: i64,
    ) -> Result<Option<String>, StoreError> {
        let conn = self.reader.lock();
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
        let conn = self.reader.lock();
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
        let conn = self.reader.lock();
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
        let guard = self.reader.lock();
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
        let removed_rel = guard.execute(
            "DELETE FROM artist_releases WHERE fetched_at <= ?1",
            params![pos_cutoff],
        )?;
        let removed_sim = guard.execute(
            "DELETE FROM similar_artists_cache WHERE updated_at <= ?1",
            params![neg_cutoff],
        )?;
        let nf_cutoff = now.saturating_sub(14 * 86_400);
        let removed_feat = guard.execute(
            "DELETE FROM audio_features_cache WHERE source = 'not_found' AND fetched_at <= ?1",
            params![nf_cutoff],
        )?;
        let removed_pl = guard.execute(
            "DELETE FROM playlist_snapshots WHERE updated_at <= ?1",
            params![pos_cutoff],
        )?;
        let _ = guard.execute(
            "DELETE FROM playlist_tracks
             WHERE playlist_id NOT IN (SELECT playlist_id FROM playlist_snapshots)",
            [],
        );
        let _ = guard.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        Ok(removed_api + removed_disc + removed_rel + removed_sim + removed_feat + removed_pl)
    }

    // -----------------------------------------------------------------------
    // Artist Releases (Followed-Artist Release Radar Cache)
    // -----------------------------------------------------------------------

    pub fn artist_releases_stale(
        &self,
        artist_id: &str,
        ttl_secs: i64,
    ) -> Result<bool, StoreError> {
        let guard = self.reader.lock();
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

    pub fn latest_artist_releases(
        &self,
        limit: usize,
    ) -> Result<Vec<ArtistReleaseRow>, StoreError> {
        let guard = self.reader.lock();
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
        let guard = self.reader.lock();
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
        let guard = self.reader.lock();
        let mut stmt = guard.prepare("SELECT DISTINCT track_json FROM playlist_tracks LIMIT ?1")?;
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

    pub fn remove_blocklist_entry(&self, kind: &str, target_key: &str) -> Result<bool, StoreError> {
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
        let guard = self.reader.lock();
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
