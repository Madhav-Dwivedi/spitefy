use rusqlite::{OptionalExtension, params};

use super::{AudioFeaturesRow, HistoryRecord, Store, StoreError, TrackFeedbackRow};
use crate::time::now_epoch_secs;

impl Store {
    pub fn list_history_since(
        &self,
        since_epoch: i64,
        limit: usize,
    ) -> Result<Vec<HistoryRecord>, StoreError> {
        self.history_page_before(since_epoch, (i64::MAX, i64::MAX), limit)
    }

    /// Page by (timestamp, row id) so equal timestamps and inserts at the
    /// head cannot move the next page while statistics are being computed.
    pub fn history_page_before(
        &self,
        since_epoch: i64,
        before: (i64, i64),
        limit: usize,
    ) -> Result<Vec<HistoryRecord>, StoreError> {
        let conn = self.reader.lock();
        let mut stmt = conn.prepare(
            "SELECT id, uri, track_json, context_uri, played_at, listened_ms
             FROM play_history
             WHERE played_at >= ?1 AND (played_at,id) < (?3,?4)
             ORDER BY played_at DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(
                params![since_epoch, limit as i64, before.0, before.1],
                |r| {
                    Ok(HistoryRecord {
                        id: r.get(0)?,
                        uri: r.get(1)?,
                        track_json: r.get(2)?,
                        context_uri: r.get(3)?,
                        played_at: r.get(4)?,
                        listened_ms: r.get(5)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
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

    pub fn begin_listen(
        &self,
        uri: &str,
        json: &str,
        context: Option<&str>,
    ) -> Result<i64, StoreError> {
        let db = self.conn.lock();
        db.execute("INSERT INTO play_history(uri,track_json,context_uri,played_at,listened_ms) VALUES (?1,?2,?3,?4,0)",params![uri,json,context,now_epoch_secs()])?;
        Ok(db.last_insert_rowid())
    }

    pub fn update_listened_ms(&self, id: i64, ms: u64) -> Result<(), StoreError> {
        self.conn.lock().execute(
            "UPDATE play_history SET listened_ms=?2 WHERE id=?1",
            params![id, ms],
        )?;
        Ok(())
    }

    pub fn prune_play_history(&self, keep: usize) -> Result<usize, StoreError> {
        let guard = self.conn.lock();
        if keep == 0 {
            return Ok(guard.execute("DELETE FROM play_history", [])?);
        }
        let cutoff: Option<(i64, i64)> = guard
            .query_row(
                "SELECT played_at, id FROM play_history
                 ORDER BY played_at DESC, id DESC
                 LIMIT 1 OFFSET ?1",
                params![keep.saturating_sub(1) as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((cutoff_ts, cutoff_id)) = cutoff else {
            return Ok(0);
        };
        let removed = guard.execute(
            "DELETE FROM play_history
             WHERE (played_at, id) < (?1, ?2)",
            params![cutoff_ts, cutoff_id],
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
        guard.execute("DELETE FROM playlist_tracks", [])?;
        guard.execute("DELETE FROM playlist_snapshots", [])?;
        guard.execute("DELETE FROM genre_mix_cache", [])?;
        guard.execute("DELETE FROM similar_artists_cache", [])?;
        Ok(())
    }

    /// Invalidates cached discovery mixes & similar-artist lists (e.g. after blocklist changes).
    pub fn invalidate_discovery_caches(&self) -> Result<(), StoreError> {
        let guard = self.conn.lock();
        guard.execute(
            "DELETE FROM api_cache WHERE cache_key LIKE 'spite:made_for_you:%'",
            [],
        )?;
        guard.execute("DELETE FROM genre_mix_cache", [])?;
        guard.execute("DELETE FROM similar_artists_cache", [])?;
        Ok(())
    }

    /// Latest metadata recorded in play history for one track.
    pub fn cached_track_json(&self, uri: &str) -> Result<Option<String>, StoreError> {
        let guard = self.reader.lock();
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

    /// Like `recent_history`, without local files or synthetic `spotify:imported:*` rows.
    /// Discovery and mixes need playable `spotify:track:*` URIs.
    pub fn recent_spotify_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, StoreError> {
        self.recent_history_matching("spotify:track:%", limit)
    }

    pub fn recent_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, StoreError> {
        self.recent_history_matching("%", limit)
    }

    fn recent_history_matching(
        &self,
        uri_pattern: &str,
        limit: usize,
    ) -> Result<Vec<HistoryRecord>, StoreError> {
        let guard = self.reader.lock();
        let mut stmt = guard.prepare(
            "SELECT id, uri, track_json, context_uri, played_at, listened_ms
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
                    listened_ms: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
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
        let guard = self.reader.lock();
        for chunk in track_ids.chunks(400) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT track_id, bpm, energy, danceability, valence, acousticness,
                        instrumentalness, speechiness, liveness, loudness, key_pc, mode,
                        source, fetched_at
                 FROM audio_features_cache
                 WHERE track_id IN ({placeholders})"
            );
            let mut stmt = guard.prepare(&sql)?;
            let params_vec: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(params_vec.as_slice(), |r| {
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
            })?;
            for row in rows.flatten() {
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

    pub fn record_track_completion(
        &self,
        track_uri: &str,
        played_at: i64,
    ) -> Result<(), StoreError> {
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
        let guard = self.reader.lock();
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
        let guard = self.reader.lock();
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
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let outcome = Self::insert_rows(&tx, rows)?;
        tx.commit()?;
        Ok(outcome)
    }

    pub fn import_history(
        &self,
        rows: &[(String, String, Option<String>, i64)],
        skips: &std::collections::HashMap<String, Vec<i64>>,
    ) -> Result<(usize, usize, usize), StoreError> {
        let expanded: Vec<(String, String, Option<String>, i64, Option<u64>)> = rows
            .iter()
            .map(|(u, j, c, ts)| (u.clone(), j.clone(), c.clone(), *ts, None))
            .collect();
        self.import_history_with_listened(&expanded, skips)
    }

    pub fn import_history_with_listened(
        &self,
        rows: &[(String, String, Option<String>, i64, Option<u64>)],
        skips: &std::collections::HashMap<String, Vec<i64>>,
    ) -> Result<(usize, usize, usize), StoreError> {
        let mut db = self.conn.lock();
        let tx = db.transaction()?;
        let (inserted, dupes) = Self::insert_rows_with_listened(&tx, rows)?;
        let mut count = 0;
        {
            let mut update=tx.prepare("INSERT INTO track_feedback(track_uri,completed_plays,skip_count,last_played_at,last_skipped_at)
              VALUES (?1,?2,?3,?4,?5) ON CONFLICT(track_uri) DO UPDATE SET
              completed_plays=completed_plays+excluded.completed_plays,skip_count=skip_count+excluded.skip_count,
              last_played_at=max(last_played_at,excluded.last_played_at),last_skipped_at=max(last_skipped_at,excluded.last_skipped_at)")?;
            for (uri, at) in &inserted {
                update.execute(params![uri, 1, 0, at, 0])?;
            }
            let mut skip =
                tx.prepare("INSERT OR IGNORE INTO imported_skips(uri, skipped_at) VALUES (?1,?2)")?;
            for (uri, times) in skips {
                for at in times {
                    if skip.execute(params![uri, at])? == 1 {
                        update.execute(params![uri, 0, 1, 0, at])?;
                        count += 1;
                    }
                }
            }
        }
        tx.commit()?;
        Ok((inserted.len(), dupes, count))
    }

    fn insert_rows(
        tx: &rusqlite::Transaction<'_>,
        rows: &[(String, String, Option<String>, i64)],
    ) -> Result<(Vec<(String, i64)>, usize), StoreError> {
        let expanded: Vec<(String, String, Option<String>, i64, Option<u64>)> = rows
            .iter()
            .map(|(u, j, c, ts)| (u.clone(), j.clone(), c.clone(), *ts, None))
            .collect();
        Self::insert_rows_with_listened(tx, &expanded)
    }

    fn insert_rows_with_listened(
        tx: &rusqlite::Transaction<'_>,
        rows: &[(String, String, Option<String>, i64, Option<u64>)],
    ) -> Result<(Vec<(String, i64)>, usize), StoreError> {
        if rows.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let mut min_ts = i64::MAX;
        let mut max_ts = i64::MIN;
        for (_, _, _, ts, _) in rows {
            min_ts = min_ts.min(*ts);
            max_ts = max_ts.max(*ts);
        }
        // Load existing (uri, played_at) keys in the batch time span once to avoid N+1 SELECTs
        // while keeping live `begin_listen` free to record same-second replays.
        let mut existing: std::collections::HashSet<(String, i64)> =
            std::collections::HashSet::with_capacity(rows.len());
        {
            let mut stmt = tx.prepare(
                "SELECT uri, played_at FROM play_history WHERE played_at BETWEEN ?1 AND ?2",
            )?;
            let iter = stmt.query_map(params![min_ts, max_ts], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for pair in iter {
                existing.insert(pair?);
            }
        }
        let mut newly_inserted = Vec::new();
        let mut duplicates = 0_usize;
        {
            let mut insert_stmt = tx.prepare(
                "INSERT INTO play_history (uri, track_json, context_uri, played_at, listened_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (uri, track_json, context_uri, played_at, listened_ms) in rows {
                if !existing.insert((uri.clone(), *played_at)) {
                    duplicates += 1;
                    continue;
                }
                insert_stmt.execute(params![
                    uri,
                    track_json,
                    context_uri,
                    played_at,
                    listened_ms.map(|ms| ms.min(i64::MAX as u64) as i64)
                ])?;
                newly_inserted.push((uri.clone(), *played_at));
            }
        }
        Ok((newly_inserted, duplicates))
    }
}
