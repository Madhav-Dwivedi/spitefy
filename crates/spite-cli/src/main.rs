use std::sync::Arc;
use std::time::Duration;

use spite_core::AppEngine;
use spite_soloist::{SoloistCommand, SoloistEvent};
use spite_store::AppPaths;

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return;
    }

    let paths = match AppPaths::discover() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("failed to resolve app paths: {err}");
            std::process::exit(1);
        }
    };
    let engine = match AppEngine::boot(paths, None) {
        Ok(e) => e,
        Err(err) => {
            eprintln!("failed to boot spite-core engine: {err}");
            std::process::exit(1);
        }
    };
    engine.restore().await;

    let exit_code = match run_command(&engine, &args).await {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("error: {err}");
            1
        }
    };

    engine.shutdown().await;
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}

async fn run_command(engine: &Arc<AppEngine>, args: &[String]) -> Result<(), String> {
    match args[0].as_str() {
        "status" => cmd_status(engine),
        "auth" => {
            let state_id = engine.state().auth.client_id;
            let client_id = resolve_client_id(args.get(1).map(String::as_str), &state_id)
                .ok_or_else(|| {
                    "usage: spite-cli auth [client_id] (or set SPOTIFY_CLIENT_ID in env or .env)"
                        .to_owned()
                })?;
            cmd_auth(engine, &client_id).await
        }
        "soloist" => cmd_soloist(engine, &args[1..]).await,
        "search" => {
            let query = args[1..].join(" ");
            if query.trim().is_empty() {
                return Err("usage: spite-cli search <query>".to_owned());
            }
            cmd_search(engine, &query).await
        }
        "library" => cmd_library(engine).await,
        "playlist" => cmd_playlist(engine, &args[1..]).await,
        "queue" => cmd_queue(engine).await,
        "devices" => cmd_devices(engine).await,
        "discover" => cmd_discover(engine, &args[1..]).await,
        other => Err(format!("unknown command '{other}'. Run 'spite-cli --help'.")),
    }
}

fn cmd_status(engine: &AppEngine) -> Result<(), String> {
    let state = engine.state();
    let paths = engine.paths();
    println!("=== spite-fy v2 Status ===");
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
    println!("  version:      {}", if state.soloist.version.is_empty() { "<unknown>" } else { &state.soloist.version });
    println!("  has_api_key:  {}", state.soloist.has_api_key);
    println!("  state:        {:?}", state.soloist.state);
    println!("  device_name:  {}", state.soloist.device_name);
    println!();
    println!("SQLite Store Stats:");
    println!("  api_cache:         {}", state.store_stats.api_cache_rows);
    println!("  playlist_snaps:    {}", state.store_stats.playlist_snapshots);
    println!("  play_history:      {}", state.store_stats.play_history_rows);
    println!("  artist_releases:   {}", state.store_stats.artist_releases_rows);
    println!("  discovery_map:     {}", state.store_stats.discovery_mappings);
    Ok(())
}

async fn cmd_auth(engine: &Arc<AppEngine>, client_id: &str) -> Result<(), String> {
    engine
        .configure_client_id(client_id)
        .await
        .map_err(|e| e.to_string())?;
    let started = engine.start_auth().await.map_err(|e| e.to_string())?;
    println!("Open this URL to authorize spite-fy:\n{}\n", started.url);
    open_browser(&started.url);
    println!("Waiting for Spotify callback on {} (Ctrl+C to cancel)...", spite_api::REDIRECT_URI);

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

async fn cmd_soloist(engine: &Arc<AppEngine>, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err("usage: spite-cli soloist <save-key|status|trace|play|pause|next|prev|activate>".to_owned());
    };
    match sub {
        "save-key" => {
            let key = args
                .get(1)
                .ok_or_else(|| "usage: spite-cli soloist save-key <api_key>".to_owned())?;
            let st = engine
                .soloist()
                .save_api_key(key)
                .await
                .map_err(|e| e.to_string())?;
            println!("Soloist API key saved. state={:?}, installed={}", st.state, st.installed);
            Ok(())
        }
        "status" => {
            let st = engine.soloist().status();
            println!("{st:#?}");
            Ok(())
        }
        "trace" => {
            let mut status_rx = engine.soloist().subscribe_status();
            let mut ev_rx = engine.soloist().subscribe_events();
            let st = engine.soloist().start().await;
            println!("Soloist started: state={:?}, has_key={}, installed={}", st.state, st.has_api_key, st.installed);
            println!("Streaming Soloist events (Ctrl+C to stop)...");
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        println!("\nStopping Soloist...");
                        break;
                    }
                    changed = status_rx.changed() => {
                        if changed.is_err() { break; }
                        let s = status_rx.borrow().clone();
                        println!("[status] state={:?} logged_in={} active={} err={:?}", s.state, s.logged_in, s.is_active, s.error);
                    }
                    ev = ev_rx.recv() => {
                        if let Ok(sev) = ev {
                            println!("[event #{}] {:?}", sev.session_id, sev.event);
                        }
                    }
                }
            }
            Ok(())
        }
        "play" | "pause" | "next" | "prev" | "activate" => {
            let st = engine.soloist().start().await;
            println!("Waiting for Soloist WebSocket connection (state={:?})...", st.state);
            wait_for_soloist_ready(engine).await?;
            let cmd = match sub {
                "play" => match args.get(1) {
                    Some(uri) => SoloistCommand::PlayUri(uri.clone()),
                    None => SoloistCommand::Play,
                },
                "pause" => SoloistCommand::Pause,
                "next" => SoloistCommand::Next,
                "prev" => SoloistCommand::Prev,
                "activate" => SoloistCommand::Activate,
                _ => unreachable!(),
            };
            engine
                .soloist()
                .send_command(cmd)
                .await
                .map_err(|e| e.to_string())?;
            tokio::time::sleep(Duration::from_millis(500)).await;
            println!("Command sent.");
            Ok(())
        }
        other => Err(format!("unknown soloist subcommand '{other}'")),
    }
}

async fn wait_for_soloist_ready(engine: &AppEngine) -> Result<(), String> {
    let mut rx = engine.soloist().subscribe_events();
    let deadline = tokio::time::sleep(Duration::from_secs(20));
    tokio::pin!(deadline);
    loop {
        if engine.soloist().is_connected() && engine.soloist().status().logged_in {
            return Ok(());
        }
        tokio::select! {
            _ = &mut deadline => {
                let s = engine.soloist().status();
                return Err(format!("timed out waiting for Soloist ready (state={:?}, err={})", s.state, s.error));
            }
            ev = rx.recv() => {
                if let Ok(sev) = ev
                    && matches!(sev.event, SoloistEvent::AuthState { logged_in: true, .. } | SoloistEvent::PlaybackState(_))
                {
                    return Ok(());
                }
            }
        }
    }
}

async fn cmd_search(engine: &AppEngine, query: &str) -> Result<(), String> {
    let res = engine.search(query, 8).await.map_err(|e| e.to_string())?;
    println!("Search results for \"{}\":", res.query);
    println!("\nTracks:");
    for t in &res.tracks {
        println!("  - {} — {} ({})", t.name, t.artist_line(), t.uri);
    }
    println!("\nAlbums:");
    for a in &res.albums {
        println!("  - {} — {} ({})", a.name, a.artists.join(", "), a.uri);
    }
    println!("\nArtists:");
    for a in &res.artists {
        println!("  - {} ({})", a.name, a.uri);
    }
    Ok(())
}

async fn cmd_library(engine: &AppEngine) -> Result<(), String> {
    let lib = engine.load_library().await.map_err(|e| e.to_string())?;
    println!("Playlists ({}):", lib.playlists.len());
    for p in lib.playlists.iter().take(15) {
        println!("  - {} ({} tracks) [{}]", p.name, p.track_count, p.id);
    }
    println!("\nSaved Albums ({}):", lib.saved_albums.len());
    for a in lib.saved_albums.iter().take(10) {
        println!("  - {} — {}", a.name, a.artists.join(", "));
    }
    println!("\nFollowed Artists ({}):", lib.followed_artists.len());
    for a in lib.followed_artists.iter().take(10) {
        println!("  - {}", a.name);
    }
    Ok(())
}

async fn cmd_playlist(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(id) = args.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Err("usage: spite-cli playlist <playlist_id>".to_owned());
    };
    let playlist = engine.load_playlist(id).await.map_err(|e| e.to_string())?;
    let items = playlist.item_list();
    println!(
        "Playlist: {} [{}] (snapshot={}, total={})",
        playlist.name,
        playlist.id,
        playlist.snapshot_id,
        playlist.total_items()
    );
    for (idx, item) in items.iter().take(15).enumerate() {
        if let Some(t) = item.track() {
            let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
            println!("  {:>2}. {} — {} ({})", idx + 1, t.name, artists.join(", "), t.uri);
        } else {
            println!("  {:>2}. <unavailable or non-track item>", idx + 1);
        }
    }
    Ok(())
}

async fn cmd_queue(engine: &AppEngine) -> Result<(), String> {
    let queue = engine.load_queue().await.map_err(|e| e.to_string())?;
    match queue.currently_playing {
        Some(ref t) => {
            let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
            println!("Now Playing: {} — {} ({})", t.name, artists.join(", "), t.uri);
        }
        None => println!("Now Playing: <nothing>"),
    }
    println!("Up Next ({}):", queue.queue.len());
    for (idx, t) in queue.queue.iter().take(15).enumerate() {
        let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
        println!("  {:>2}. {} — {} ({})", idx + 1, t.name, artists.join(", "), t.uri);
    }
    Ok(())
}

async fn cmd_devices(engine: &AppEngine) -> Result<(), String> {
    let devices = engine.devices().await.map_err(|e| e.to_string())?;
    if devices.is_empty() {
        println!("No active Spotify Connect devices found.");
    } else {
        for d in devices {
            println!(
                "- {} [{}] active={} vol={:?} id={:?}",
                d.name, d.kind, d.is_active, d.volume_percent, d.id
            );
        }
    }
    Ok(())
}

async fn cmd_discover(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err("usage: spite-cli discover <fresh|radar|radio <artist>>".to_owned());
    };
    match sub {
        "fresh" => {
            let list = engine
                .discovery()
                .fresh_releases(14, 10)
                .await
                .map_err(|e| e.to_string())?;
            println!("ListenBrainz Fresh Releases (top {}):", list.len());
            for item in list {
                let spotify = item
                    .spotify_album
                    .as_ref()
                    .map(|a| a.uri.as_str())
                    .unwrap_or("unresolved");
                println!(
                    "  - [{}] {} — {} -> {}",
                    item.release.release_date,
                    item.release.artist_credit_name,
                    item.release.release_name,
                    spotify
                );
            }
            Ok(())
        }
        "radar" => {
            let releases = engine
                .discovery()
                .release_radar(20, 8)
                .await
                .map_err(|e| e.to_string())?;
            println!("Followed-Artist Release Radar ({}):", releases.len());
            for a in releases {
                let artists: Vec<&str> = a.artists.iter().map(|ar| ar.name.as_str()).collect();
                println!(
                    "  - [{}] {} — {} ({})",
                    a.release_date,
                    artists.join(", "),
                    a.name,
                    a.uri
                );
            }
            Ok(())
        }
        "radio" => {
            let artist = args[1..].join(" ");
            if artist.trim().is_empty() {
                return Err("usage: spite-cli discover radio <artist>".to_owned());
            }
            let radio = engine
                .discovery()
                .artist_radio(&artist, 12)
                .await
                .map_err(|e| e.to_string())?;
            println!("Artist Radio for \"{}\":", radio.seed_artist);
            println!("Similar Artists:");
            for s in radio.similar_artists.iter().take(8) {
                println!("  - {} (listens={})", s.name, s.total_listen_count);
            }
            println!("\nResolved Tracks:");
            for t in &radio.tracks {
                println!("  - {} — {} ({})", t.name, t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "), t.uri);
            }
            Ok(())
        }
        other => Err(format!("unknown discover subcommand '{other}'")),
    }
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn parse_dotenv_var(contents: &str, key: &str) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() != key {
            continue;
        }
        let val = rhs.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        let trimmed = unquoted.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

fn resolve_client_id(cli_arg: Option<&str>, existing: &str) -> Option<String> {
    if let Some(arg) = cli_arg.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(arg.to_owned());
    }
    if let Ok(env_val) = std::env::var("SPOTIFY_CLIENT_ID")
        && !env_val.trim().is_empty()
    {
        return Some(env_val.trim().to_owned());
    }
    if let Ok(dotenv) = std::fs::read_to_string(".env")
        && let Some(val) = parse_dotenv_var(&dotenv, "SPOTIFY_CLIENT_ID")
    {
        return Some(val);
    }
    let existing = existing.trim();
    (!existing.is_empty()).then(|| existing.to_owned())
}

fn print_usage() {
    println!("spite-cli — spite-fy v2 Phase 1 backend smoke harness");
    println!();
    println!("Commands:");
    println!("  status                             Show paths, Web API auth, Soloist status, DB stats");
    println!("  auth [client_id]                   Run PKCE browser OAuth flow (reads SPOTIFY_CLIENT_ID from env/.env)");
    println!("  soloist save-key <api_key>         Save Soloist API key into OS credential vault");
    println!("  soloist status                     Show Soloist status");
    println!("  soloist trace                      Launch Soloist and stream WS status/events until Ctrl+C");
    println!("  soloist play [uri] | pause | next | prev | activate");
    println!("  search <query>                     Search Spotify Web API");
    println!("  library                            List user playlists, saved albums, followed artists");
    println!("  playlist <playlist_id>             Fetch playlist metadata and tracks");
    println!("  queue                              Show Spotify Connect current track and queue");
    println!("  devices                            List Spotify Connect devices");
    println!("  discover fresh | radar | radio <artist>");
}

#[cfg(test)]
mod tests {
    use super::parse_dotenv_var;

    #[test]
    fn parses_dotenv_with_spaces_quotes_and_comments() {
        let sample = r#"
# comment line
OTHER = 123
SPOTIFY_CLIENT_ID = "0123456789abcdef0123456789abcdef"
"#;
        assert_eq!(
            parse_dotenv_var(sample, "SPOTIFY_CLIENT_ID").as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_dotenv_var("export SPOTIFY_CLIENT_ID='abcdef0123456789abcdef0123456789'", "SPOTIFY_CLIENT_ID").as_deref(),
            Some("abcdef0123456789abcdef0123456789")
        );
        assert!(parse_dotenv_var("OTHER=1", "SPOTIFY_CLIENT_ID").is_none());
    }
}
