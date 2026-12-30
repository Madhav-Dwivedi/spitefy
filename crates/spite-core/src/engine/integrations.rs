use std::sync::Arc;
use std::time::Duration;

use spite_api::{ConnectDevice, PlayOffset};
use spite_lyrics::Lyrics;
use spite_lyrics::providers::TrackQuery;
use spite_soloist::{SoloistCommand, SoloistStatus, SoloistUpdateOutcome};
use spite_store::AppSettings;

use super::{AppEngine, AppError};
use crate::model::{JamSessionState, PlaybackTarget, TrackRef};

impl AppEngine {
    pub async fn play_context(
        self: &Arc<Self>,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<&str>,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_context(context_uri, offset, fallback_track_uri)
            .await
            .map_err(AppError::from)
    }

    pub async fn play_context_with_fallback_uris(
        self: &Arc<Self>,
        context_uri: &str,
        offset: Option<PlayOffset>,
        fallback_uris: &[String],
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_context_with_fallback_uris(context_uri, offset, fallback_uris, start_index)
            .await
            .map_err(AppError::from)
    }

    pub async fn play_track_list(
        self: &Arc<Self>,
        uris: &[String],
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_track_list(uris, start_index)
            .await
            .map_err(AppError::from)
    }

    pub async fn fetch_lyrics(&self, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
        let mut res =
            spite_lyrics::providers::fetch_lyrics(&self.lyrics_http, &self.paths.cache_dir, query)
                .await;
        if let Ok(Some(ref mut lyr)) = res
            && let Some(override_ms) =
                spite_lyrics::cache::load_offset_override(&self.paths.data_dir, &query.track_key)
        {
            lyr.offset_ms = override_ms;
        }
        res
    }

    pub fn save_lyrics_offset(&self, track_key: &str, offset_ms: i32) {
        spite_lyrics::cache::save_offset(&self.paths.data_dir, track_key, offset_ms);
    }

    pub async fn start_soloist(&self) -> SoloistStatus {
        self.soloist.start().await
    }

    pub async fn save_soloist_api_key(&self, key: &str) -> Result<SoloistStatus, AppError> {
        let status = self.soloist.save_api_key(key).await?;
        // The first key is saved while Soloist has never been started, so start it now.
        if !status.enabled && self.settings.lock().soloist_enabled {
            return Ok(self.soloist.start().await);
        }
        Ok(status)
    }

    pub async fn check_soloist_update(&self) -> Result<SoloistUpdateOutcome, AppError> {
        Ok(self.soloist.check_for_update().await?)
    }

    pub async fn reset_soloist_session(&self) -> Result<SoloistStatus, AppError> {
        let status = self.soloist.reset_session().await?;
        self.sync_state();
        Ok(status)
    }

    pub fn set_soloist_cache_limit_mb(&self, mb: u64) -> Result<AppSettings, AppError> {
        self.soloist.set_cache_limit_mb(mb);
        self.save_settings(|s| s.soloist_cache_limit_mb = mb)
    }

    pub async fn save_lastfm_api_key(&self, key: &str) -> Result<(), AppError> {
        let trimmed = key.trim().to_owned();
        let updated = self.save_settings(|s| s.lastfm_api_key = trimmed)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Phase 6: Local Files, Scrobbling, Discord RPC, Tray & SMTC
    // -----------------------------------------------------------------------

    pub fn local_music_dirs(&self) -> Vec<String> {
        self.settings.lock().local_music_dirs.clone()
    }

    pub fn add_local_music_dir(&self, dir: &str) -> Result<Vec<String>, AppError> {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            return Err(AppError::Message("Folder path cannot be empty.".to_owned()));
        }
        let path = std::path::PathBuf::from(trimmed);
        if !path.is_dir() {
            return Err(AppError::Message(format!(
                "Directory does not exist: {}",
                path.display()
            )));
        }
        let canonical = path.to_string_lossy().to_string();
        let updated = self.save_settings(|s| {
            let exists = s
                .local_music_dirs
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&canonical));
            if !exists {
                s.local_music_dirs.push(canonical.clone());
            }
        })?;
        self.restart_local_watcher(&updated.local_music_dirs);
        Ok(updated.local_music_dirs)
    }

    pub fn remove_local_music_dir(&self, dir: &str) -> Result<Vec<String>, AppError> {
        let target = dir.trim().to_owned();
        let updated = self.save_settings(|s| {
            s.local_music_dirs
                .retain(|d| !d.eq_ignore_ascii_case(&target));
        })?;
        self.restart_local_watcher(&updated.local_music_dirs);
        Ok(updated.local_music_dirs)
    }

    fn restart_local_watcher(&self, dirs: &[String]) {
        let paths: Vec<std::path::PathBuf> = dirs
            .iter()
            .filter(|d| !d.trim().is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        *self.local_watcher.lock() = if paths.is_empty() {
            None
        } else {
            Some(spite_audio::LocalFolderWatcher::start(&paths))
        };
    }

    pub fn take_local_folders_dirty(&self) -> bool {
        self.local_watcher
            .lock()
            .as_ref()
            .is_some_and(|w| w.take_dirty())
    }

    pub fn set_local_eq(&self, cfg: spite_store::LocalEqSettings) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.local_eq = cfg)?;
        self.apply_local_dsp_settings(&updated);
        Ok(())
    }

    pub fn set_local_gapless(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.gapless_playback = enabled)?;
        self.playback.set_local_gapless(enabled);
        Ok(())
    }

    pub fn set_local_crossfade_secs(&self, secs: u8) -> Result<(), AppError> {
        let clamped = secs.min(12);
        self.save_settings(|s| s.crossfade_secs = clamped)?;
        self.playback.set_local_crossfade_secs(clamped);
        Ok(())
    }

    pub fn set_mono_audio(&self, enabled: bool) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.mono_audio = enabled)?;
        self.apply_local_dsp_settings(&updated);
        Ok(())
    }

    pub fn set_normalization_level(&self, level: String) -> Result<(), AppError> {
        let norm = spite_audio::NormalizationLevel::from_key(&level);
        let updated = self.save_settings(|s| s.normalization_level = norm.key().to_owned())?;
        self.apply_local_dsp_settings(&updated);
        Ok(())
    }

    pub fn set_proxy_config(&self, mode: String, url: String) -> Result<(), AppError> {
        spite_store::validate_proxy_config(&mode, &url).map_err(AppError::Message)?;
        let clean_mode = mode.trim().to_ascii_lowercase();
        let clean_url = url.trim().to_owned();
        self.save_settings(|s| {
            s.proxy_mode = clean_mode;
            s.proxy_url = clean_url;
        })?;
        Ok(())
    }

    fn apply_local_dsp_settings(&self, s: &spite_store::AppSettings) {
        self.playback.set_local_eq(spite_audio::EqConfig {
            enabled: s.local_eq.enabled,
            bands_db: s.local_eq.bands_db,
            preamp_db: s.local_eq.preamp_db,
            replaygain_enabled: s.local_eq.replaygain_enabled,
            normalization_level: spite_audio::NormalizationLevel::from_key(&s.normalization_level),
            mono_downmix: s.mono_audio,
        });
    }

    pub fn storage_usage(&self) -> StorageUsageSummary {
        let db_file = |suffix: &str| {
            let mut os = self.paths.db_path.as_os_str().to_os_string();
            os.push(suffix);
            std::fs::metadata(std::path::PathBuf::from(os))
                .map(|m| m.len())
                .unwrap_or(0)
        };
        let db_bytes = db_file("")
            .saturating_add(db_file("-wal"))
            .saturating_add(db_file("-shm"));
        let cover_cache_bytes = dir_size_bytes(&self.paths.cache_dir.join("local_covers"))
            .saturating_add(dir_size_bytes(&self.paths.cache_dir.join("covers")))
            .saturating_add(dir_size_bytes(&self.paths.cache_dir.join("lyrics")));
        let soloist_cache_bytes = dir_size_bytes(&self.paths.soloist_root.join("cache"));
        let logs_bytes = dir_size_bytes(&self.paths.logs_dir);
        StorageUsageSummary {
            db_bytes,
            cover_cache_bytes,
            soloist_cache_bytes,
            logs_bytes,
        }
    }

    pub fn clear_cover_cache(&self) -> Result<u64, AppError> {
        let mut freed = 0_u64;
        // Preserve `local_covers` so cached `local_tracks` rows keep valid artwork paths
        // until the next local scan, and preserve any legacy `offsets.json` in `lyrics/`.
        for dir in [self.paths.cache_dir.join("covers")] {
            freed = freed.saturating_add(clear_dir_contents(&dir));
        }
        let lyrics_dir = self.paths.cache_dir.join("lyrics");
        let before = dir_size_bytes(&lyrics_dir);
        spite_lyrics::cache::clear_cached_lyrics(&self.paths.cache_dir);
        let after = dir_size_bytes(&lyrics_dir);
        freed = freed.saturating_add(before.saturating_sub(after));
        Ok(freed)
    }

    pub async fn clear_soloist_cache(&self) -> Result<u64, AppError> {
        let was_enabled = self.settings().soloist_enabled;
        if was_enabled {
            let _ = self.soloist.set_enabled(false).await;
        }
        let dir = self.paths.soloist_root.join("cache");
        let freed = tokio::task::spawn_blocking(move || clear_dir_contents(&dir))
            .await
            .unwrap_or(0);
        if was_enabled {
            let _ = self.soloist.set_enabled(true).await;
        }
        Ok(freed)
    }

    pub fn list_local_output_devices(&self) -> Vec<String> {
        spite_audio::list_output_devices()
    }

    pub fn set_audio_output_device(&self, device_id: Option<String>) -> Result<(), AppError> {
        let cleaned = device_id.and_then(|s| {
            let t = s.trim().to_owned();
            (!t.is_empty()).then_some(t)
        });
        self.playback.set_local_output_device(cleaned.clone());
        self.save_settings(|s| s.audio_output_device_id = cleaned)?;
        Ok(())
    }

    pub fn load_cached_local_files(&self) -> Vec<TrackRef> {
        self.store
            .load_local_tracks()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| serde_json::from_str::<TrackRef>(&row.track_json).ok())
            .collect()
    }

    pub async fn scan_local_files(
        &self,
        override_dirs: Option<Vec<String>>,
    ) -> Result<Vec<TrackRef>, AppError> {
        let dirs: Vec<std::path::PathBuf> = override_dirs
            .unwrap_or_else(|| self.settings.lock().local_music_dirs.clone())
            .into_iter()
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        if dirs.is_empty() {
            let _ = self.store.replace_local_tracks(&[]);
            return Ok(Vec::new());
        }
        let cover_dir = self.paths.cache_dir.join("local_covers");
        let store = Arc::clone(&self.store);
        let tracks = tokio::task::spawn_blocking(move || -> Vec<TrackRef> {
            let existing: std::collections::HashMap<String, spite_store::LocalTrackRow> = store
                .load_local_tracks()
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.path.clone(), r))
                .collect();

            // Enumerate candidate audio files first so unchanged files skip lofty probing
            // and SHA-256 cover hashing completely.
            let mut found_paths: Vec<(std::path::PathBuf, i64, i64)> = Vec::new();
            let mut seen_lower = std::collections::HashSet::new();
            for dir in &dirs {
                if !dir.is_dir() {
                    continue;
                }
                let mut stack = vec![dir.clone()];
                while let Some(cur) = stack.pop() {
                    let Ok(entries) = std::fs::read_dir(&cur) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let Ok(ft) = entry.file_type() else {
                            continue;
                        };
                        if ft.is_symlink() {
                            continue;
                        }
                        let path = entry.path();
                        if ft.is_dir() {
                            stack.push(path);
                        } else if ft.is_file()
                            && path
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| {
                                    spite_audio::SUPPORTED_EXTENSIONS
                                        .iter()
                                        .any(|ext| e.eq_ignore_ascii_case(ext))
                                })
                        {
                            let key = path.to_string_lossy().to_lowercase();
                            if !seen_lower.insert(key) {
                                continue;
                            }
                            let md = entry.metadata().ok();
                            let mtime_secs = md
                                .as_ref()
                                .and_then(|x| x.modified().ok())
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_secs() as i64)
                                .unwrap_or(0);
                            let size_bytes = md.as_ref().map(|x| x.len() as i64).unwrap_or(0);
                            found_paths.push((path, mtime_secs, size_bytes));
                        }
                    }
                }
            }
            found_paths.sort_by(|a, b| a.0.cmp(&b.0));

            let mut out_tracks = Vec::with_capacity(found_paths.len());
            let mut rows = Vec::with_capacity(found_paths.len());
            let mut dirty = existing.len() != found_paths.len();

            for (path, mtime_secs, size_bytes) in found_paths {
                let path_str = path.to_string_lossy().to_string();
                if let Some(cached) = existing.get(&path_str)
                    && cached.mtime_secs == mtime_secs
                    && cached.size_bytes == size_bytes
                    && let Ok(tr) = serde_json::from_str::<TrackRef>(&cached.track_json)
                {
                    let cover_ok = tr.cover_url.is_empty()
                        || !tr.cover_url.starts_with("local_art:")
                        || std::path::Path::new(
                            tr.cover_url.trim_start_matches("local_art:"),
                        )
                        .is_file();
                    if cover_ok {
                        out_tracks.push(tr);
                        rows.push(cached.clone());
                        continue;
                    }
                }
                dirty = true;
                if let Some(meta) = spite_audio::read_metadata(&path, Some(&cover_dir)) {
                    let tr = TrackRef::from_local_meta(&meta);
                    if let Ok(track_json) = serde_json::to_string(&tr) {
                        rows.push(spite_store::LocalTrackRow {
                            path: path_str,
                            mtime_secs,
                            size_bytes,
                            track_json,
                        });
                    }
                    out_tracks.push(tr);
                }
            }
            if dirty {
                let _ = store.replace_local_tracks(&rows);
            }
            out_tracks
        })
        .await
        .map_err(|e| AppError::Message(format!("local scan task failed: {e}")))?;

        Ok(tracks)
    }

    pub async fn play_local_tracks(
        self: &Arc<Self>,
        tracks: Vec<TrackRef>,
        start_index: usize,
    ) -> Result<(), AppError> {
        self.on_manual_play_reset();
        self.playback
            .play_local_track_list(tracks, start_index)
            .await
            .map_err(AppError::from)
    }

    pub async fn save_listenbrainz_token(&self, token: &str) -> Result<(), AppError> {
        self.scrobble
            .save_listenbrainz_token(token)
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn clear_listenbrainz_token(&self) -> Result<(), AppError> {
        self.scrobble
            .clear_listenbrainz_token()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub fn set_scrobble_listenbrainz(&self, enabled: bool) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.scrobble_listenbrainz = enabled)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    pub async fn save_lastfm_api_secret(&self, secret: &str) -> Result<(), AppError> {
        self.scrobble
            .save_lastfm_api_secret(secret)
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn clear_lastfm_api_secret(&self) -> Result<(), AppError> {
        self.scrobble
            .clear_lastfm_api_secret()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub async fn start_lastfm_auth(&self) -> Result<String, AppError> {
        let url = self
            .scrobble
            .start_lastfm_auth()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(url)
    }

    pub fn cancel_lastfm_auth(&self) {
        self.scrobble.cancel_lastfm_auth();
        self.sync_state();
    }

    pub async fn complete_lastfm_auth(&self) -> Result<String, AppError> {
        let username = self
            .scrobble
            .complete_lastfm_auth()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(username)
    }

    pub async fn disconnect_lastfm(&self) -> Result<(), AppError> {
        self.scrobble
            .disconnect_lastfm()
            .await
            .map_err(AppError::Message)?;
        self.sync_state();
        Ok(())
    }

    pub fn set_scrobble_lastfm(&self, enabled: bool) -> Result<(), AppError> {
        let updated = self.save_settings(|s| s.scrobble_lastfm = enabled)?;
        self.scrobble.update_config(
            updated.scrobble_listenbrainz,
            updated.scrobble_lastfm,
            updated.lastfm_api_key,
        );
        self.sync_state();
        Ok(())
    }

    pub fn set_discord_rpc_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.discord_rpc_enabled = enabled)?;
        self.discord.set_enabled(enabled);
        self.sync_state();
        Ok(())
    }

    pub fn set_discord_client_id(&self, client_id: &str) -> Result<(), AppError> {
        let trimmed = client_id.trim().to_owned();
        if !trimmed.is_empty() && !crate::discord::is_valid_discord_client_id(&trimmed) {
            return Err(AppError::Message(
                "Discord Application ID must be a 17–22 digit numeric snowflake.".to_owned(),
            ));
        }
        self.save_settings(|s| s.discord_client_id = trimmed.clone())?;
        self.discord.set_client_id(&trimmed);
        self.sync_state();
        Ok(())
    }

    pub fn set_close_to_tray(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.close_to_tray = enabled)?;
        Ok(())
    }

    pub fn set_smtc_enabled(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.smtc_enabled = enabled)?;
        Ok(())
    }

    pub fn listening_stats(
        &self,
        range: crate::stats::StatsRange,
    ) -> Result<crate::stats::ListeningStats, AppError> {
        self.playback.checkpoint_listen(true);
        const PAGE: usize = 2048;
        let since = range.since_epoch();
        let (_, utc_offset_secs) = super::discovery::local_hour_and_utc_offset();
        let mut before = (i64::MAX, i64::MAX);
        let mut totals = crate::stats::StatsAccumulator::with_utc_offset(utc_offset_secs);
        loop {
            let rows = self.store.history_page_before(since, before, PAGE)?;
            totals.add(&rows);
            if rows.len() < PAGE {
                break;
            }
            let last = &rows[PAGE - 1];
            before = (last.played_at, last.id);
        }
        Ok(totals.finish(15))
    }

    pub fn list_smart_playlists(
        &self,
    ) -> Result<Vec<crate::smart_playlist::SmartPlaylistSpec>, AppError> {
        let rows = self.store.list_smart_playlists()?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            if let Ok(mut spec) =
                serde_json::from_str::<crate::smart_playlist::SmartPlaylistSpec>(&row.rules_json)
            {
                spec.id = row.id;
                spec.name = row.name;
                spec.limit = row.limit_count.map(|v| v.max(0) as usize);
                out.push(spec);
            }
        }
        Ok(out)
    }

    pub fn save_smart_playlist(
        &self,
        mut spec: crate::smart_playlist::SmartPlaylistSpec,
    ) -> Result<crate::smart_playlist::SmartPlaylistSpec, AppError> {
        let name = spec.name.trim().to_owned();
        if name.is_empty() {
            return Err(AppError::Message(
                "Smart playlist name cannot be empty.".to_owned(),
            ));
        }
        spec.name = name;
        if spec.id.trim().is_empty() {
            spec.id = format!("sp_{}", crate::updater::now_epoch_secs());
        }
        let json = serde_json::to_string(&spec)
            .map_err(|e| AppError::Message(format!("failed to serialize smart playlist: {e}")))?;
        self.store.upsert_smart_playlist(
            &spec.id,
            &spec.name,
            &json,
            "default",
            spec.limit.map(|v| v as i64),
        )?;
        Ok(spec)
    }

    pub fn delete_smart_playlist(&self, id: &str) -> Result<(), AppError> {
        self.store.delete_smart_playlist(id)?;
        Ok(())
    }

    pub fn evaluate_smart_playlist_with_candidates(
        &self,
        spec: &crate::smart_playlist::SmartPlaylistSpec,
        extra_candidates: &[TrackRef],
    ) -> Result<Vec<TrackRef>, AppError> {
        let history = self.store.list_history_since(0, 50_000)?;
        let mut play_counts: std::collections::HashMap<String, u64> =
            std::collections::HashMap::new();
        let mut candidates: Vec<TrackRef> = extra_candidates.to_vec();
        for rec in &history {
            if let Ok(tr) = serde_json::from_str::<TrackRef>(&rec.track_json) {
                if !tr.uri.is_empty() {
                    *play_counts.entry(tr.uri.clone()).or_insert(0) += 1;
                }
                candidates.push(tr);
            }
        }
        Ok(crate::smart_playlist::evaluate_smart_playlist(
            spec,
            &candidates,
            &play_counts,
        ))
    }

    pub fn set_auto_check_updates(&self, enabled: bool) -> Result<(), AppError> {
        self.save_settings(|s| s.auto_check_updates = enabled)?;
        Ok(())
    }

    pub fn dismiss_update_tag(&self, tag: &str) -> Result<(), AppError> {
        let trimmed = tag.trim().to_owned();
        self.save_settings(|s| s.dismissed_update_tag = trimmed)?;
        Ok(())
    }

    pub async fn check_for_updates(
        &self,
        force: bool,
    ) -> Result<crate::updater::UpdateState, AppError> {
        let settings = self.settings.lock().clone();
        let now = crate::updater::now_epoch_secs();
        if !force
            && (!settings.auto_check_updates
                || now.saturating_sub(settings.last_update_check_epoch)
                    < crate::updater::UPDATE_CHECK_INTERVAL_SECS)
        {
            return Ok(crate::updater::UpdateState::Idle);
        }

        let current_version = env!("CARGO_PKG_VERSION");
        match crate::updater::check_latest_release(&self.lyrics_http, current_version, None).await {
            // The check time is not saved here: the banner has to return on the next launch.
            Ok(crate::updater::UpdateCheckOutcome::Available { release, .. }) => {
                if !force && release.tag == settings.dismissed_update_tag {
                    return Ok(crate::updater::UpdateState::UpToDate { checked_at: now });
                }
                Ok(crate::updater::UpdateState::Available(*release))
            }
            Ok(crate::updater::UpdateCheckOutcome::UpToDate)
            | Ok(crate::updater::UpdateCheckOutcome::NotModified) => {
                let _ = self.save_settings(|s| s.last_update_check_epoch = now);
                Ok(crate::updater::UpdateState::UpToDate { checked_at: now })
            }
            Err(err) => Err(AppError::Message(err)),
        }
    }

    pub async fn download_and_stage_update(
        &self,
        release: &crate::updater::ReleaseInfo,
        on_state: impl FnMut(crate::updater::UpdateState),
    ) -> Result<std::path::PathBuf, AppError> {
        let _guard = self.update_lock.lock().await;
        let current_exe = std::env::current_exe()
            .map_err(|e| AppError::Message(format!("cannot locate current executable: {e}")))?;
        let updates_dir = self.paths.data_dir.join("updates");
        crate::updater::download_and_stage_windows(
            &self.lyrics_http,
            release,
            &updates_dir,
            &current_exe,
            on_state,
        )
        .await
        .map_err(AppError::Message)
    }

    pub fn set_jam_companion(&self, enabled: bool) -> JamSessionState {
        let upcoming = self.playback.queue().upcoming;
        self.jam.set_companion_enabled(enabled, &upcoming);
        let snap = self.jam.snapshot(
            &self.playback.snapshot(),
            &self.soloist.status(),
            &self.playback.connect_meta(),
        );
        self.autoplay.set_jam_suppressed(snap.is_active());
        self.sync_state();
        self.state().jam
    }

    pub fn set_jam_safe_queue(&self, enabled: bool) -> JamSessionState {
        self.jam.set_safe_queue_mode(enabled);
        self.sync_state();
        self.state().jam
    }

    pub async fn deactivate_soloist(&self) -> Result<(), AppError> {
        self.playback.deactivate_soloist().await?;
        self.sync_state();
        Ok(())
    }

    /// Queues a track right after the current one and returns the message to show.
    pub async fn play_next(&self, track: TrackRef) -> Result<String, AppError> {
        let title = track.name.clone();
        if let PlaybackTarget::RemoteConnect { device_name, .. } = self.playback.snapshot().target {
            // Up Next only drives this computer; other devices have their own queue.
            self.add_to_queue(&track.uri).await?;
            return Ok(format!("Added to the queue on {device_name}: {title}"));
        }
        self.playback.play_next(track);
        self.sync_state();
        Ok(format!("Playing next: {title}"))
    }

    /// Jumps to a track in the shown queue without throwing away what follows it.
    ///
    /// `uris` are the clicked entry and everything after it, `index` is its position.
    pub async fn play_queue_item(
        self: &Arc<Self>,
        index: usize,
        uris: &[String],
    ) -> Result<(), AppError> {
        let Some(uri) = uris.first() else {
            return Ok(());
        };
        if self.playback.queue_skip_to(index, uri) {
            self.playback.next().await?;
            self.sync_state();
            return Ok(());
        }
        let queue = self.playback.queue();
        let context_start = queue
            .upcoming
            .len()
            .saturating_sub(queue.context_lookahead_count);
        let context = self.playback.snapshot().context_uri.unwrap_or_default();
        if !context.is_empty() && index >= context_start && index < queue.upcoming.len() {
            return self
                .play_context_with_fallback_uris(
                    &context,
                    Some(PlayOffset::Uri(uri.clone())),
                    uris,
                    0,
                )
                .await;
        }
        self.play_track_list(uris, 0).await
    }

    pub fn queue_reorder(&self, from: usize, to: usize) -> bool {
        let changed = self.playback.queue_reorder(from, to);
        if changed {
            self.sync_state();
        }
        changed
    }

    pub fn queue_remove(&self, index: usize) -> bool {
        let removed = self.playback.queue_remove(index);
        if removed {
            self.sync_state();
        }
        removed
    }

    pub fn queue_clear_up_next(&self) {
        self.playback.queue_clear_up_next();
        self.sync_state();
    }

    pub async fn save_queue_as_playlist(&self, name: &str) -> Result<String, AppError> {
        let trimmed = name.trim();
        let final_name = if trimmed.is_empty() {
            "Saved Queue"
        } else {
            trimmed
        };
        let mut uris: Vec<String> = Vec::new();
        if let Some(cur) = self.playback.snapshot().current_track
            && cur.uri.starts_with("spotify:track:")
        {
            uris.push(cur.uri);
        }
        for tr in self.playback.queue().upcoming {
            if tr.uri.starts_with("spotify:track:") && !uris.contains(&tr.uri) {
                uris.push(tr.uri);
            }
        }
        if uris.is_empty() {
            return Err(AppError::Message(
                "No Spotify tracks in the current queue to save.".to_owned(),
            ));
        }
        let created = self
            .api
            .create_playlist(final_name, Some("Saved from spitefy queue"), false)
            .await?;
        for chunk in uris.chunks(100) {
            let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
            self.api
                .add_playlist_items(&created.id, &refs, None)
                .await?;
        }
        Ok(created.name)
    }

    pub async fn activate_soloist(&self) -> Result<(), AppError> {
        if !self.soloist.status().logged_in {
            return Err(AppError::Message(self.soloist.not_ready_message()));
        }
        self.playback.stop_local_playback().await;
        self.playback.set_explicit_remote_device(false);
        self.playback.set_preferred_remote_device(None);
        self.playback.clear_connect_meta();
        let activated = self
            .soloist
            .activate_and_wait(Duration::from_secs(4))
            .await?;
        if !activated {
            let soloist_name = self.soloist.status().device_name;
            let mut dev_id = self.soloist.device_id();
            if dev_id.is_none()
                && let Ok(devices) = self.api.devices().await
            {
                dev_id =
                    crate::playback::soloist_id(&devices, None, &soloist_name).map(str::to_owned);
            }
            let id = dev_id.ok_or_else(|| {
                AppError::Message("Could not identify a unique Soloist device.".into())
            })?;
            self.api.transfer_playback(&id, false).await?;
        }
        self.playback.set_optimistic_soloist_target();
        self.sync_state();
        Ok(())
    }

    pub async fn add_to_queue(&self, uri: &str) -> Result<(), AppError> {
        if self.playback.is_local_session() && !crate::playback::is_local_uri(uri) {
            // Soloist is paused behind the local file, so its own queue would not be reached.
            let mut track = self.playback.known_track(uri);
            if track.name.is_empty() && !track.id.is_empty() {
                track = TrackRef::from_api_track(&self.api.track(&track.id).await?);
            }
            self.playback.queue_virtual_append(track);
        } else {
            self.playback.add_to_queue(uri).await?;
        }
        self.jam.record_local_queue();
        self.sync_state();
        Ok(())
    }

    pub async fn devices(&self) -> Result<Vec<ConnectDevice>, AppError> {
        let list = self.api.devices().await?;
        self.state_tx.send_modify(|s| {
            s.devices = list.clone();
        });
        Ok(list)
    }

    pub async fn transfer_device(&self, device_id: &str, play: bool) -> Result<(), AppError> {
        let soloist_name = self.soloist.status().device_name;
        let matching_dev = self
            .state_tx
            .borrow()
            .devices
            .iter()
            .find(|d| d.id.as_deref() == Some(device_id))
            .cloned();
        let is_soloist = match self.soloist.device_id() {
            Some(id) => id == device_id,
            None => {
                crate::playback::soloist_id(&self.state_tx.borrow().devices, None, &soloist_name)
                    == Some(device_id)
            }
        };

        self.playback.stop_local_playback().await;
        if !is_soloist {
            // Stop & yield local Soloist BEFORE transferring so both devices never play at once.
            let _ = self.playback.deactivate_soloist().await;
        }

        self.api.transfer_playback(device_id, play).await?;
        self.playback.set_explicit_remote_device(!is_soloist);
        self.playback
            .set_preferred_remote_device((!is_soloist).then(|| device_id.to_owned()));

        if is_soloist {
            self.playback.clear_connect_meta();
            self.playback.set_optimistic_soloist_target();
            if !self.soloist.status().is_active && self.soloist.status().logged_in {
                let _ = self.soloist.send_command(SoloistCommand::Activate).await;
            }
        } else {
            let dev_name = matching_dev
                .as_ref()
                .map(|d| d.name.as_str())
                .unwrap_or("Connect Device");
            self.playback
                .set_optimistic_remote_target(device_id, dev_name);
        }

        self.state_tx.send_modify(|s| {
            for dev in &mut s.devices {
                dev.is_active = dev.id.as_deref() == Some(device_id);
            }
        });
        let _ = self.playback.refresh_connect_state().await;
        self.sync_state();
        Ok(())
    }

    pub fn import_spotify_history(
        &self,
        path: &std::path::Path,
    ) -> Result<crate::history_import::HistoryImportSummary, AppError> {
        let summary = crate::history_import::import_spotify_history(&self.store, path)
            .map_err(AppError::Message)?;
        self.refresh_stats_now();
        self.sync_state();
        Ok(summary)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StorageUsageSummary {
    pub db_bytes: u64,
    pub cover_cache_bytes: u64,
    pub soloist_cache_bytes: u64,
    pub logs_bytes: u64,
}

impl StorageUsageSummary {
    pub fn total_bytes(self) -> u64 {
        self.db_bytes
            .saturating_add(self.cover_cache_bytes)
            .saturating_add(self.soloist_cache_bytes)
            .saturating_add(self.logs_bytes)
    }
}

fn dir_size_bytes(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            total = total.saturating_add(dir_size_bytes(&p));
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn clear_dir_contents(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut freed = 0_u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            let sz = dir_size_bytes(&p);
            if std::fs::remove_dir_all(&p).is_ok() {
                freed = freed.saturating_add(sz);
            }
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            let sz = meta.len();
            if std::fs::remove_file(&p).is_ok() {
                freed = freed.saturating_add(sz);
            }
        }
    }
    freed
}
