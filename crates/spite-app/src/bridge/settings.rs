use std::sync::Arc;
use std::sync::mpsc;

use spite_core::{AppCommand, AppEngine};
use spite_store::AppSettings;
use tokio::sync::Mutex as TokioMutex;

use super::{UiRequest, UiResponse, open_browser};

async fn save_setting(
    engine: &AppEngine,
    mutation_lock: &TokioMutex<()>,
    tx: &mpsc::Sender<UiResponse>,
    mutate: impl FnOnce(&mut AppSettings),
) {
    let _guard = mutation_lock.lock().await;
    if let Err(err) = engine.save_settings(mutate) {
        let _ = tx.send(UiResponse::Error(err.to_string()));
    }
}

pub(super) async fn handle(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    let req = handle_auth_and_soloist(engine, mutation_lock, req, tx).await?;
    let req = handle_discovery_and_history(engine, mutation_lock, req, tx).await?;
    let req = handle_appearance_and_shell(engine, mutation_lock, req, tx).await?;
    let req = handle_integrations(engine, mutation_lock, req, tx).await?;
    let req = handle_playback_and_ui_prefs(engine, mutation_lock, req, tx).await?;
    handle_theme_storage_and_updates(engine, mutation_lock, req, tx).await
}

async fn handle_auth_and_soloist(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::ConfigureClientId(id) => {
            engine.dispatch(AppCommand::ConfigureClientId(id)).await;
        }
        UiRequest::StartAuth(client_id) => {
            match engine.start_auth_with_client_id(client_id.as_deref()).await {
                Ok(started) => {
                    if open_browser(&started.url).is_ok() {
                        let _ = tx.send(UiResponse::AuthUrlOpened);
                    } else {
                        let _ = tx.send(UiResponse::Toast(
                            "Could not open browser automatically — use Copy Sign-In Link."
                                .to_owned(),
                        ));
                    }
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::CancelAuth => {
            engine.cancel_auth().await;
        }
        UiRequest::DisconnectAuth => {
            engine.dispatch(AppCommand::DisconnectAuth).await;
        }
        UiRequest::CompleteSetup { offline } => {
            if offline && engine.auth().status().authorization_pending {
                engine.cancel_auth().await;
            }
            let _guard = mutation_lock.lock().await;
            let result = if !offline && !engine.auth().status().connected {
                Err("Sign in to Spotify again or choose offline mode.".to_owned())
            } else {
                engine
                    .save_settings(|s| s.setup_completed = true)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            };
            let _ = tx.send(UiResponse::SetupFinished { offline, result });
        }
        UiRequest::SaveSoloistKey { key, enable } => {
            match engine.save_soloist_api_key(&key).await {
                Ok(_) => {
                    if enable && !engine.settings().soloist_enabled {
                        if let Err(e) = engine.save_settings(|s| s.soloist_enabled = true) {
                            let _ = tx.send(UiResponse::Error(format!(
                                "Key saved, but Soloist could not be enabled. {e}"
                            )));
                            return None;
                        }
                        engine.soloist().set_enabled(true).await;
                    }
                    let _ = tx.send(UiResponse::Toast("Soloist API key saved.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ClearSoloistKey => {
            engine.dispatch(AppCommand::ClearSoloistKey).await;
        }
        UiRequest::SetSoloistEnabled(enabled) => {
            engine
                .dispatch(AppCommand::SetSoloistEnabled(enabled))
                .await;
        }
        UiRequest::RestartSoloist => engine.dispatch(AppCommand::RestartSoloist).await,
        UiRequest::ResetSoloistSession => match engine.reset_soloist_session().await {
            Ok(_) => {
                let _ = tx.send(UiResponse::Toast(
                    "Soloist session reset — select spitefy in Spotify Connect to re-pair."
                        .to_owned(),
                ));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ActivateSoloist => {
            if let Err(err) = engine.activate_soloist().await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::InstallOrUpdateSoloist => match engine.check_soloist_update().await {
            Ok(out) => {
                let _ = tx.send(UiResponse::Toast(out.message));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SaveCacheLimit(mb) => {
            let _guard = mutation_lock.lock().await;
            match engine.set_soloist_cache_limit_mb(mb) {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("Cache limit updated.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        other => return Some(other),
    }
    None
}

async fn handle_discovery_and_history(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::SaveListenBrainzUser(user) => {
            let _guard = mutation_lock.lock().await;
            match engine.save_settings(|s| s.listenbrainz_username = user.trim().to_owned()) {
                Ok(_) => {
                    let _ = tx.send(UiResponse::Toast("ListenBrainz username saved.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SaveLastFmApiKey(key) => {
            let cleared = key.trim().is_empty();
            match engine.save_lastfm_api_key(&key).await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast(if cleared {
                        "Last.fm API key cleared.".to_owned()
                    } else {
                        "Last.fm API key saved.".to_owned()
                    }));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetAutoplayEnabled(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_autoplay_enabled(enabled).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetAutoplaySuppressed(suppressed) => {
            engine.set_autoplay_suppressed(suppressed);
        }
        UiRequest::SetDiscoveryPopularity(popularity) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_discovery_popularity(popularity).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetDiscoveryRecencyWindow(window) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_discovery_recency_window(window).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetReccoBeatsEnabled(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_reccobeats_enabled(enabled).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::ImportSpotifyHistory(raw_path) => {
            let eng = Arc::clone(engine);
            let trimmed = raw_path.trim().trim_matches('"').to_owned();
            let res = tokio::task::spawn_blocking(move || {
                eng.import_spotify_history(std::path::Path::new(&trimmed))
            })
            .await;
            match res {
                Ok(Ok(summary)) => {
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Imported {} plays ({} duplicates skipped, {} skips tracked) from {} file(s).",
                        summary.imported_plays,
                        summary.duplicates_skipped,
                        summary.skips_recorded,
                        summary.files_processed,
                    )));
                    let _ = tx.send(UiResponse::HistoryImported);
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!(
                        "History import task failed: {err}"
                    )));
                }
            }
        }
        other => return Some(other),
    }
    None
}

async fn handle_appearance_and_shell(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::SetTheme(theme_id) => {
            save_setting(engine, mutation_lock, tx, |s| s.theme_id = theme_id).await;
        }
        UiRequest::SetFloatingPlayerBar(enabled) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.floating_player_bar = enabled
            })
            .await;
        }
        UiRequest::SetDynamicAccent(enabled) => {
            save_setting(engine, mutation_lock, tx, |s| s.dynamic_accent = enabled).await;
        }
        UiRequest::SetSidebarCollapsed(collapsed) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.sidebar_collapsed = collapsed
            })
            .await;
        }
        UiRequest::SetAppearanceMode(mode) => {
            save_setting(engine, mutation_lock, tx, |s| s.appearance_mode = mode).await;
        }
        UiRequest::SetReactToCover(enabled) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.react_to_cover = enabled;
                s.dynamic_accent = enabled;
            })
            .await;
        }
        UiRequest::SetAccentSource(src) => {
            save_setting(engine, mutation_lock, tx, |s| s.accent_source = src).await;
        }
        UiRequest::SetWindowBackdrop(backdrop) => {
            save_setting(engine, mutation_lock, tx, |s| s.window_backdrop = backdrop).await;
        }
        UiRequest::SetRenderer(renderer) => {
            save_setting(engine, mutation_lock, tx, |s| s.renderer = renderer).await;
        }
        UiRequest::SetPlayerBarMode(mode) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.player_bar_mode = mode.clone();
                s.floating_player_bar = mode == "floating";
            })
            .await;
        }
        UiRequest::SetSidebarWidth(width) => {
            save_setting(engine, mutation_lock, tx, |s| s.sidebar_width = width).await;
        }
        UiRequest::SetPinnedPlaylists(pinned) => {
            save_setting(engine, mutation_lock, tx, |s| s.pinned_playlists = pinned).await;
        }
        UiRequest::SetCenteredSearch(centered) => {
            save_setting(engine, mutation_lock, tx, |s| s.centered_search = centered).await;
        }
        UiRequest::SetClassicTitlebar(classic) => {
            save_setting(engine, mutation_lock, tx, |s| s.classic_titlebar = classic).await;
        }
        UiRequest::SetBgSpeed(speed) => {
            save_setting(engine, mutation_lock, tx, |s| s.bg_speed = speed).await;
        }
        UiRequest::SetBgBrightness(brightness) => {
            save_setting(engine, mutation_lock, tx, |s| s.bg_brightness = brightness).await;
        }
        UiRequest::SetCloseToTray(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_close_to_tray(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetSmtcEnabled(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_smtc_enabled(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        other => return Some(other),
    }
    None
}

async fn handle_integrations(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::SetDiscordRpc { enabled, client_id } => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_discord_client_id(&client_id) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return None;
            }
            if let Err(err) = engine.set_discord_rpc_enabled(enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            } else {
                let _ = tx.send(UiResponse::Toast(if enabled {
                    "Discord Rich Presence settings saved.".to_owned()
                } else {
                    "Discord Rich Presence disabled.".to_owned()
                }));
            }
        }
        UiRequest::SetListenBrainzScrobble(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_scrobble_listenbrainz(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SaveListenBrainzToken(token) => {
            let _guard = mutation_lock.lock().await;
            match engine.save_listenbrainz_token(&token).await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast(
                        "ListenBrainz user token stored in OS credential store.".to_owned(),
                    ));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::ClearListenBrainzToken => {
            let _guard = mutation_lock.lock().await;
            match engine.clear_listenbrainz_token().await {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast("ListenBrainz token cleared.".to_owned()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::SetLastFmScrobble(on) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_scrobble_lastfm(on) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SaveLastFmCredentials {
            api_key,
            api_secret,
        } => {
            let _guard = mutation_lock.lock().await;
            let trimmed_key = api_key.trim().to_owned();
            if let Err(err) = engine.save_lastfm_api_key(&trimmed_key).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return None;
            }
            if !api_secret.trim().is_empty()
                && let Err(err) = engine.save_lastfm_api_secret(&api_secret).await
            {
                let _ = tx.send(UiResponse::Error(err.to_string()));
                return None;
            }
            let _ = tx.send(UiResponse::Toast(
                "Saved Last.fm API credentials.".to_owned(),
            ));
        }
        UiRequest::StartLastFmAuth => match engine.start_lastfm_auth().await {
            Ok(url) => {
                if url.starts_with("https://www.last.fm/") {
                    let _ = tx.send(UiResponse::LastFmAuthStarted);
                    if open_browser(&url).is_ok() {
                        let _ = tx.send(UiResponse::Toast(
                            "Opened Last.fm authorization page in your browser — click Complete Authorization after approving."
                                .to_owned(),
                        ));
                    } else {
                        let _ = tx.send(UiResponse::Toast(
                            "Could not open browser automatically — use Copy Link under Last.fm."
                                .to_owned(),
                        ));
                    }
                } else {
                    let _ = tx.send(UiResponse::Error(
                        "Unexpected Last.fm authorization URL scheme.".to_owned(),
                    ));
                }
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::CancelLastFmAuth => {
            engine.cancel_lastfm_auth();
            let _ = tx.send(UiResponse::LastFmAuthCancelled);
            let _ = tx.send(UiResponse::Toast(
                "Cancelled Last.fm authorization.".to_owned(),
            ));
        }
        UiRequest::CompleteLastFmAuth => match engine.complete_lastfm_auth().await {
            Ok(user) => {
                let _ = tx.send(UiResponse::LastFmAuthCompleted);
                let _ = tx.send(UiResponse::Toast(format!(
                    "Connected Last.fm scrobbling as {user}."
                )));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::DisconnectLastFm => match engine.disconnect_lastfm().await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast(
                    "Disconnected Last.fm session.".to_owned(),
                ));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        other => return Some(other),
    }
    None
}

async fn handle_playback_and_ui_prefs(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::SetKeybindings(map) => {
            save_setting(engine, mutation_lock, tx, |s| s.keybindings = map).await;
        }
        UiRequest::SetGlobalHotkeys(map) => {
            save_setting(engine, mutation_lock, tx, |s| s.global_hotkeys = map).await;
        }
        UiRequest::SetReleaseRadarNotifications(on) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.release_radar_notifications = on
            })
            .await;
        }
        UiRequest::SetAudioOutputDevice(dev) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_audio_output_device(dev) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::LoadLocalAudioDevices => {
            let eng = Arc::clone(engine);
            let devs = tokio::task::spawn_blocking(move || eng.list_local_output_devices())
                .await
                .unwrap_or_default();
            let _ = tx.send(UiResponse::LocalAudioDevicesLoaded(devs));
        }
        UiRequest::SetGaplessPlayback(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_local_gapless(enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetCrossfadeSecs(secs) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_local_crossfade_secs(secs) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetMonoAudio(enabled) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_mono_audio(enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetNormalizationLevel(level) => {
            let _guard = mutation_lock.lock().await;
            if let Err(err) = engine.set_normalization_level(level) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetAllowExplicit(allow) => {
            save_setting(engine, mutation_lock, tx, |s| s.allow_explicit = allow).await;
        }
        UiRequest::SetShowUnavailableTracks(show) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.show_unavailable_tracks = show
            })
            .await;
        }
        UiRequest::SetCompactTrackRows(compact) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.compact_track_rows = compact
            })
            .await;
        }
        UiRequest::SetUiScale(scale) => {
            let clamped = scale.clamp(0.85, 1.25);
            save_setting(engine, mutation_lock, tx, |s| s.ui_scale = clamped).await;
        }
        UiRequest::SetTrackChangeNotifications(on) => {
            save_setting(engine, mutation_lock, tx, |s| {
                s.track_change_notifications = on
            })
            .await;
        }
        UiRequest::SetStartupMode(mode) => {
            let mode_clone = mode.clone();
            let res = tokio::task::spawn_blocking(move || {
                crate::win_startup::apply_startup_mode(&mode_clone)
            })
            .await;
            match res {
                Ok(Ok(())) => {
                    save_setting(engine, mutation_lock, tx, |s| s.startup_mode = mode).await;
                    let _ = tx.send(UiResponse::Toast(
                        "Windows startup preference updated.".to_owned(),
                    ));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::StateChanged(Box::new(engine.state())));
                    let _ = tx.send(UiResponse::Error(err));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::StateChanged(Box::new(engine.state())));
                    let _ = tx.send(UiResponse::Error(format!(
                        "Startup preference task failed: {err}"
                    )));
                }
            }
        }
        other => return Some(other),
    }
    None
}

async fn handle_theme_storage_and_updates(
    engine: &Arc<AppEngine>,
    mutation_lock: &TokioMutex<()>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::SetAutoCheckUpdates(enabled) => {
            if let Err(err) = engine.set_auto_check_updates(enabled) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SaveCustomTheme {
            dir,
            filename,
            contents,
            apply_live,
        } => {
            let res = tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&dir)?;
                let target = dir.join(&filename);
                std::fs::write(&target, contents)?;
                Ok::<_, std::io::Error>(target)
            })
            .await;
            match res {
                Ok(Ok(target)) => {
                    if apply_live {
                        save_setting(engine, mutation_lock, tx, |s| {
                            s.accent_source = "file".to_owned();
                        })
                        .await;
                        let _ = tx.send(UiResponse::Toast(
                            "Applied live palette to theme.conf.".to_owned(),
                        ));
                    } else {
                        let _ = tx.send(UiResponse::Toast(format!(
                            "Saved custom theme to {}",
                            target.display()
                        )));
                    }
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(format!(
                        "Failed to write theme file: {err}"
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Theme save task failed: {err}")));
                }
            }
        }
        UiRequest::ResetCustomTheme { dir } => {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = std::fs::remove_file(dir.join("theme.conf"));
            })
            .await;
            save_setting(engine, mutation_lock, tx, |s| {
                s.accent_source = "theme".to_owned();
            })
            .await;
            let _ = tx.send(UiResponse::Toast(
                "Cleared custom theme.conf overrides.".to_owned(),
            ));
        }
        UiRequest::SetProxyConfig { mode, url } => {
            let _guard = mutation_lock.lock().await;
            match engine.set_proxy_config(mode, url) {
                Ok(()) => {
                    let _ = tx.send(UiResponse::Toast(
                        "Proxy settings saved — restart spitefy to apply.".to_owned(),
                    ));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadStorageUsage => {
            let eng = Arc::clone(engine);
            if let Ok(usage) = tokio::task::spawn_blocking(move || eng.storage_usage()).await {
                let _ = tx.send(UiResponse::StorageUsageLoaded(usage));
            }
        }
        UiRequest::ClearCoverCache => {
            let eng = Arc::clone(engine);
            if let Ok(Ok(freed)) =
                tokio::task::spawn_blocking(move || eng.clear_cover_cache()).await
            {
                let _ = tx.send(UiResponse::CoverCacheCleared);
                let _ = tx.send(UiResponse::Toast(format!(
                    "Cleared {:.1} MB of cached cover art & lyrics.",
                    freed as f64 / (1024.0 * 1024.0)
                )));
                let eng2 = Arc::clone(engine);
                if let Ok(usage) = tokio::task::spawn_blocking(move || eng2.storage_usage()).await {
                    let _ = tx.send(UiResponse::StorageUsageLoaded(usage));
                }
            }
        }
        UiRequest::ClearSoloistCache => {
            if let Ok(freed) = engine.clear_soloist_cache().await {
                let _ = tx.send(UiResponse::Toast(format!(
                    "Cleared {:.1} MB of Soloist audio cache.",
                    freed as f64 / (1024.0 * 1024.0)
                )));
                let eng2 = Arc::clone(engine);
                if let Ok(usage) = tokio::task::spawn_blocking(move || eng2.storage_usage()).await {
                    let _ = tx.send(UiResponse::StorageUsageLoaded(usage));
                }
            }
        }
        UiRequest::DismissUpdateTag(tag) => {
            if let Err(err) = engine.dismiss_update_tag(&tag) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
            let _ = tx.send(UiResponse::UpdateStateChanged(
                spite_core::UpdateState::Idle,
            ));
        }
        UiRequest::CheckForUpdates { force } => {
            if force {
                let _ = tx.send(UiResponse::UpdateStateChanged(
                    spite_core::UpdateState::Checking,
                ));
            }
            match engine.check_for_updates(force).await {
                Ok(state) => {
                    if force && matches!(state, spite_core::UpdateState::UpToDate { .. }) {
                        let _ = tx.send(UiResponse::Toast(format!(
                            "spitefy v{} is up to date.",
                            env!("CARGO_PKG_VERSION")
                        )));
                    }
                    let _ = tx.send(UiResponse::UpdateStateChanged(state));
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = tx.send(UiResponse::UpdateStateChanged(
                        spite_core::UpdateState::Error(msg.clone()),
                    ));
                    if force {
                        let _ = tx.send(UiResponse::Error(msg));
                    }
                }
            }
        }
        UiRequest::DownloadAndApplyUpdate(release) => {
            let tx_prog = tx.clone();
            let res = engine
                .download_and_stage_update(&release, move |st| {
                    let _ = tx_prog.send(UiResponse::UpdateStateChanged(st));
                })
                .await;
            if let Err(err) = res {
                let msg = err.to_string();
                let _ = tx.send(UiResponse::UpdateStateChanged(
                    spite_core::UpdateState::Error(msg.clone()),
                ));
                let _ = tx.send(UiResponse::Error(msg));
            }
        }
        other => return Some(other),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{LibraryTab, Route, UiState};
    use spite_store::AppPaths;

    #[tokio::test]
    async fn offline_setup_persists_across_an_isolated_restart() {
        let dir = std::env::temp_dir().join(format!(
            "spite_offline_setup_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = AppPaths::in_dir(dir.clone());
        let engine = AppEngine::boot(paths.clone(), None).unwrap();
        assert_eq!(UiState::new(engine.state(), None).route, Route::Setup);
        let lock = TokioMutex::new(());
        let (tx, rx) = mpsc::channel();
        handle(
            &engine,
            &lock,
            UiRequest::CompleteSetup { offline: false },
            &tx,
        )
        .await;
        assert!(matches!(
            rx.try_recv(),
            Ok(UiResponse::SetupFinished { result: Err(_), .. })
        ));
        assert!(!engine.settings().setup_completed);
        engine.playback().restore_volume(38);
        handle(
            &engine,
            &lock,
            UiRequest::CompleteSetup { offline: true },
            &tx,
        )
        .await;
        assert!(matches!(
            rx.try_recv(),
            Ok(UiResponse::SetupFinished {
                offline: true,
                result: Ok(())
            })
        ));
        engine.shutdown().await;
        drop(engine);
        let reopened = AppEngine::boot(paths, None).unwrap();
        let state = UiState::new(reopened.state(), None);
        assert!(state.app.settings.setup_completed);
        assert_eq!(state.route, Route::Library);
        assert_eq!(state.library_tab, LibraryTab::LocalFiles);
        assert_eq!(state.app.settings.volume, 38);
        reopened.shutdown().await;
        drop(reopened);
        let _ = std::fs::remove_dir_all(dir);
    }
}
