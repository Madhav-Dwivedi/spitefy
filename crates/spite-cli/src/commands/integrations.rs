use std::sync::Arc;

use spite_core::AppEngine;

use crate::open_browser;

pub fn cmd_status(engine: &AppEngine) -> Result<(), String> {
    let state = engine.state();
    let paths = engine.paths();
    println!("=== spitefy v2 Status ===");
    println!("Data dir:       {}", paths.data_dir.display());
    println!("SQLite DB:      {}", paths.db_path.display());
    println!("Settings JSON:  {}", paths.settings_path.display());
    println!("Soloist root:   {}", paths.soloist_root.display());
    println!("Redirect URI:   {}", spite_api::REDIRECT_URI);
    println!();
    println!("Web API Auth:");
    println!(
        "  client_id:    {}",
        if state.auth.client_id.is_empty() {
            "<not set>"
        } else {
            state.auth.client_id.as_str()
        }
    );
    println!("  connected:    {}", state.auth.connected);
    if let Some(ref user) = state.auth.user_id {
        println!(
            "  account:      {} ({})",
            state.auth.display_name.as_deref().unwrap_or(user),
            user
        );
    }
    println!();
    println!("Spotify Soloist:");
    println!("  supported:    {}", state.soloist.supported);
    println!("  installed:    {}", state.soloist.installed);
    println!(
        "  version:      {}",
        if state.soloist.version.is_empty() {
            "<unknown>"
        } else {
            &state.soloist.version
        }
    );
    println!("  has_api_key:  {}", state.soloist.has_api_key);
    println!("  state:        {:?}", state.soloist.state);
    println!("  device_name:  {}", state.soloist.device_name);
    println!();
    println!("SQLite Store Stats:");
    println!("  api_cache:         {}", state.store_stats.api_cache_rows);
    println!(
        "  playlist_snaps:    {}",
        state.store_stats.playlist_snapshots
    );
    println!(
        "  play_history:      {}",
        state.store_stats.play_history_rows
    );
    println!(
        "  artist_releases:   {}",
        state.store_stats.artist_releases_rows
    );
    println!(
        "  discovery_map:     {}",
        state.store_stats.discovery_mappings
    );
    println!(
        "  blocklist_entries: {}",
        state.store_stats.blocklist_entries
    );
    Ok(())
}

pub async fn cmd_auth(engine: &Arc<AppEngine>, client_id: &str) -> Result<(), String> {
    engine
        .configure_client_id(client_id)
        .await
        .map_err(|e| e.to_string())?;
    let started = engine.start_auth().await.map_err(|e| e.to_string())?;
    println!("Open this URL to authorize spitefy:\n{}\n", started.url);
    open_browser(&started.url);
    println!(
        "Waiting for Spotify callback on {} (Ctrl+C to cancel)...",
        spite_api::REDIRECT_URI
    );

    let mut rx = engine.auth().subscribe_status();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!("\nCanceling authorization...");
                engine.cancel_auth().await;
                return Err("authorization cancelled".to_owned());
            }
            changed = rx.changed() => {
                if changed.is_err() {
                    return Err("auth watch channel closed".to_owned());
                }
                let st = rx.borrow().clone();
                if st.connected {
                    println!(
                        "Signed in as {} ({})",
                        st.display_name.as_deref().unwrap_or("unknown"),
                        st.user_id.as_deref().unwrap_or("")
                    );
                    return Ok(());
                }
                if !st.authorization_pending && let Some(err) = st.error {
                    return Err(err);
                }
            }
        }
    }
}

pub fn cmd_scrobble(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "status" => {
            let st = engine.state().scrobble;
            println!("=== Scrobbling Status ===");
            println!(
                "  ListenBrainz: enabled={}, configured={}",
                st.listenbrainz_enabled, st.listenbrainz_configured
            );
            println!(
                "  Last.fm:      enabled={}, connected={}, user={}",
                st.lastfm_enabled,
                st.lastfm_connected,
                st.lastfm_username.as_deref().unwrap_or("<none>")
            );
            println!("  Pending retries: {}", st.pending_retries);
            println!("  Total scrobbled: {}", st.total_scrobbled);
            if let Some(ref last) = st.last_scrobbled_track {
                println!("  Last scrobbled:  {last}");
            }
            if let Some(ref err) = st.last_error {
                println!("  Last error:      {err}");
            }
            Ok(())
        }
        other => Err(format!(
            "unknown scrobble subcommand '{other}' (expected status)"
        )),
    }
}

pub fn cmd_discord(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "status" => {
            let s = engine.state();
            println!("=== Discord Rich Presence ===");
            println!("  enabled:   {}", s.settings.discord_rpc_enabled);
            println!(
                "  client_id: {}",
                if s.settings.discord_client_id.trim().is_empty() {
                    "<not set>"
                } else {
                    s.settings.discord_client_id.as_str()
                }
            );
            println!("  status:    {:?}", s.discord);
            Ok(())
        }
        other => Err(format!(
            "unknown discord subcommand '{other}' (expected status)"
        )),
    }
}

pub async fn cmd_update(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str).unwrap_or("check") {
        "check" => {
            println!("Current version: v{}", env!("CARGO_PKG_VERSION"));
            match engine.check_for_updates(true).await {
                Ok(spite_core::UpdateState::Available(rel)) => {
                    println!("Update available: {} ({})", rel.tag, rel.html_url);
                    println!("Asset: {}", rel.zip_filename);
                    Ok(())
                }
                Ok(spite_core::UpdateState::UpToDate { .. })
                | Ok(spite_core::UpdateState::Idle) => {
                    println!("spitefy is up to date.");
                    Ok(())
                }
                Ok(other) => {
                    println!("Update status: {other:?}");
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            }
        }
        other => Err(format!(
            "unknown update subcommand '{other}'. Usage: spite-cli update check"
        )),
    }
}
