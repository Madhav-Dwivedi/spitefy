use std::sync::Arc;
use std::time::Duration;

use spite_core::AppEngine;
use spite_discovery::{DiscoveryPopularity, FlowMode, RadioSeed};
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
        "jam" => cmd_jam(engine, &args[1..]).await,
        "discover" => cmd_discover(engine, &args[1..]).await,
        "radio" => cmd_radio(engine, &args[1..]).await,
        "lyrics" => cmd_lyrics(engine, &args[1..]).await,
        "blocklist" => cmd_blocklist(engine, &args[1..]),
        "local" => cmd_local(engine, &args[1..]).await,
        "scrobble" => cmd_scrobble(engine, &args[1..]),
        "discord" => cmd_discord(engine, &args[1..]),
        "update" => cmd_update(engine, &args[1..]).await,
        "stats" => cmd_stats(engine, &args[1..]),
        "history" => cmd_history(engine, &args[1..]),
        other => Err(format!("unknown command '{other}'. Run 'spite-cli --help'.")),
    }
}

fn cmd_status(engine: &AppEngine) -> Result<(), String> {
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
    println!("  blocklist_entries: {}", state.store_stats.blocklist_entries);
    Ok(())
}

async fn cmd_auth(engine: &Arc<AppEngine>, client_id: &str) -> Result<(), String> {
    engine
        .configure_client_id(client_id)
        .await
        .map_err(|e| e.to_string())?;
    let started = engine.start_auth().await.map_err(|e| e.to_string())?;
    println!("Open this URL to authorize spitefy:\n{}\n", started.url);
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

async fn cmd_jam(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err("usage: spite-cli jam <status|queue <uri>|devices>".to_owned());
    };
    match sub {
        "status" => {
            let _ = engine.playback().refresh_connect_state().await;
            let _ = engine.devices().await;
            let state = engine.state();
            let jam = &state.jam;
            let d = &jam.disallows;
            let mut active_disallows = Vec::new();
            if d.interrupting_playback {
                active_disallows.push("interrupting_playback");
            }
            if d.pausing {
                active_disallows.push("pausing");
            }
            if d.resuming {
                active_disallows.push("resuming");
            }
            if d.seeking {
                active_disallows.push("seeking");
            }
            if d.skipping_next {
                active_disallows.push("skipping_next");
            }
            if d.skipping_prev {
                active_disallows.push("skipping_prev");
            }
            if d.toggling_repeat_context {
                active_disallows.push("toggling_repeat_context");
            }
            if d.toggling_repeat_track {
                active_disallows.push("toggling_repeat_track");
            }
            if d.toggling_shuffle {
                active_disallows.push("toggling_shuffle");
            }
            if d.transferring_playback {
                active_disallows.push("transferring_playback");
            }
            println!("=== Spotify Connect Jam Companion ===");
            println!("  role:               {:?}", jam.role);
            println!("  companion_enabled:  {}", jam.companion_enabled);
            println!("  safe_queue_mode:    {}", jam.safe_queue_mode);
            println!(
                "  output_device:      {} ({})",
                if jam.output_device_name.is_empty() {
                    "<none>"
                } else {
                    jam.output_device_name.as_str()
                },
                if jam.output_device_kind.is_empty() {
                    "-"
                } else {
                    jam.output_device_kind.as_str()
                }
            );
            println!("  output_is_soloist:  {}", jam.output_is_soloist);
            println!("  is_private_session: {}", jam.is_private_session);
            println!("  is_restricted:      {}", jam.is_restricted_device);
            println!("  smart_shuffle:      {}", jam.smart_shuffle);
            println!(
                "  disallows:          {}",
                if active_disallows.is_empty() {
                    "<none>".to_owned()
                } else {
                    active_disallows.join(", ")
                }
            );
            println!("  connect_devices:    {}", state.devices.len());
            if let Some(ref note) = jam.status_note {
                println!("  note:               {note}");
            }
            Ok(())
        }
        "queue" => {
            let Some(uri) = args.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()) else {
                return Err("usage: spite-cli jam queue <spotify:track:...>".to_owned());
            };
            engine
                .playback()
                .add_to_queue(uri)
                .await
                .map_err(|e| e.to_string())?;
            println!("Queued {uri} on active Connect/Soloist session.");
            Ok(())
        }
        "devices" => {
            let devices = engine.devices().await.map_err(|e| e.to_string())?;
            if devices.is_empty() {
                println!("No active Spotify Connect devices found.");
            } else {
                for d in devices {
                    let vol = d
                        .volume_percent
                        .map_or_else(|| "-".to_owned(), |v| format!("{v}%"));
                    println!(
                        "- {} [{}] active={} private={} restricted={} vol={} id={}",
                        d.name,
                        d.kind,
                        d.is_active,
                        d.is_private_session,
                        d.is_restricted,
                        vol,
                        d.id.as_deref().unwrap_or("<none>")
                    );
                }
            }
            Ok(())
        }
        other => Err(format!(
            "unknown jam subcommand '{other}'. Usage: spite-cli jam <status|queue <uri>|devices>"
        )),
    }
}

async fn cmd_discover(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err("usage: spite-cli discover <fresh|radar|mixes|radio <artist>>".to_owned());
    };
    match sub {
        "fresh" => {
            let feed = engine
                .load_discover(14)
                .await
                .map_err(|e| e.to_string())?;
            println!("Personalized Spotify Fresh Releases ({}):", feed.fresh_releases.len());
            for item in feed.fresh_releases {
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
        "mixes" => {
            let mixes = engine
                .load_made_for_you_mixes(false)
                .await
                .map_err(|e| e.to_string())?;
            println!("Made For You Mixes ({}):", mixes.len());
            for m in mixes {
                println!(
                    "  - [{}] {} — {} ({} tracks)",
                    m.id,
                    m.title,
                    m.subtitle,
                    m.tracks.len()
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

async fn cmd_radio(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(kind) = args.first().map(String::as_str) else {
        return Err(
            "usage: spite-cli radio <artist <name> | song <track> --artist <artist>> [--popularity mainstream|balanced|deep]"
                .to_owned(),
        );
    };
    let mut popularity = DiscoveryPopularity::from_key(&engine.state().settings.discovery_popularity);
    let mut flow_mode = FlowMode::Default;
    let mut rest: Vec<String> = Vec::new();
    let mut artist_flag: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--popularity" | "-p" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value after --popularity".to_owned())?;
                popularity = DiscoveryPopularity::from_key(val);
                i += 2;
            }
            "--flow" | "-f" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value after --flow".to_owned())?;
                flow_mode = FlowMode::from_key(val);
                i += 2;
            }
            "--artist" | "-a" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value after --artist".to_owned())?;
                artist_flag = Some(val.clone());
                i += 2;
            }
            other => {
                rest.push(other.to_owned());
                i += 1;
            }
        }
    }

    let seed = match kind {
        "artist" => {
            let name = rest.join(" ").trim().to_owned();
            if name.is_empty() {
                return Err("usage: spite-cli radio artist <name> [--popularity mainstream|balanced|deep]".to_owned());
            }
            RadioSeed::Artist { name }
        }
        "song" => {
            let joined = rest.join(" ").trim().to_owned();
            if let Some(art) = artist_flag {
                if joined.is_empty() || art.trim().is_empty() {
                    return Err("usage: spite-cli radio song <track> --artist <artist>".to_owned());
                }
                RadioSeed::Track {
                    name: joined,
                    artist: art.trim().to_owned(),
                }
            } else if let Some((left, right)) = joined.split_once(" - ") {
                RadioSeed::Track {
                    name: right.trim().to_owned(),
                    artist: left.trim().to_owned(),
                }
            } else {
                return Err(
                    "usage: spite-cli radio song <track> --artist <artist> (or \"Artist - Track\")"
                        .to_owned(),
                );
            }
        }
        other => {
            return Err(format!(
                "unknown radio mode '{other}' (expected 'artist' or 'song')"
            ));
        }
    };

    let mix = engine
        .build_radio_with_flow(seed, popularity, 15, flow_mode, None, None, None)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "Radio Mix for \"{}\" [{} | {}]:",
        mix.seed.label(),
        mix.popularity.label(),
        mix.source.label()
    );
    if mix.quota_limited {
        println!("  (Note: Spotify quota limit hit; falling back to cached/local tracks)");
    }
    if !mix.similar_artists.is_empty() {
        println!("\nSimilar Artists:");
        for s in mix.similar_artists.iter().take(8) {
            println!("  - {} (score={})", s.name, s.total_listen_count);
        }
    }
    println!("\nTracks ({}):", mix.tracks.len());
    for (idx, t) in mix.tracks.iter().enumerate() {
        let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
        println!(
            "  {:>2}. {} — {} ({})",
            idx + 1,
            t.name,
            artists.join(", "),
            t.uri
        );
    }
    Ok(())
}

fn cmd_blocklist(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let entries = engine.list_blocklist().map_err(|e| e.to_string())?;
            if entries.is_empty() {
                println!("Discovery blocklist is empty.");
            } else {
                println!("Discovery Blocklist ({}):", entries.len());
                for e in entries {
                    println!(
                        "  - [{}] {} (key={})",
                        e.kind, e.display_name, e.target_key
                    );
                }
            }
            Ok(())
        }
        "add-track" => {
            let key = args
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "usage: spite-cli blocklist add-track <uri_or_id> [display_name]".to_owned())?;
            let display = if args.len() > 2 {
                args[2..].join(" ")
            } else {
                key.to_owned()
            };
            engine
                .block_track(key, &display)
                .map_err(|e| e.to_string())?;
            println!("Blocked track: {display} ({key})");
            Ok(())
        }
        "add-artist" => {
            let name = args[1..].join(" ").trim().to_owned();
            if name.is_empty() {
                return Err("usage: spite-cli blocklist add-artist <artist_name>".to_owned());
            }
            engine.block_artist(&name).map_err(|e| e.to_string())?;
            println!("Blocked artist: {name}");
            Ok(())
        }
        "remove" => {
            let kind = args
                .get(1)
                .map(|s| s.as_str())
                .ok_or_else(|| "usage: spite-cli blocklist remove <track|artist> <target_key>".to_owned())?;
            let key = args[2..].join(" ").trim().to_owned();
            if key.is_empty() {
                return Err("usage: spite-cli blocklist remove <track|artist> <target_key>".to_owned());
            }
            engine
                .unblock_entry(kind, &key)
                .map_err(|e| e.to_string())?;
            println!("Removed [{kind}] {key} from blocklist.");
            Ok(())
        }
        "clear" => {
            engine.clear_blocklist().map_err(|e| e.to_string())?;
            println!("Cleared discovery blocklist.");
            Ok(())
        }
        other => Err(format!(
            "unknown blocklist subcommand '{other}' (expected list|add-track|add-artist|remove|clear)"
        )),
    }
}

async fn cmd_local(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("scan");
    match sub {
        "scan" => {
            let override_dirs = if args.len() > 1 {
                Some(vec![args[1..].join(" ")])
            } else {
                None
            };
            let tracks = engine
                .scan_local_files(override_dirs)
                .await
                .map_err(|e| e.to_string())?;
            println!("Local audio tracks found ({}):", tracks.len());
            for (idx, tr) in tracks.iter().take(25).enumerate() {
                let secs = tr.duration_ms / 1000;
                println!(
                    "  {:>2}. {} — {} [{}] ({}:{:02})",
                    idx + 1,
                    tr.name,
                    tr.artist_line(),
                    tr.album_name,
                    secs / 60,
                    secs % 60
                );
            }
            if tracks.len() > 25 {
                println!("  ... and {} more", tracks.len() - 25);
            }
            Ok(())
        }
        other => Err(format!("unknown local subcommand '{other}' (expected scan [dir])")),
    }
}

fn cmd_scrobble(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
        other => Err(format!("unknown scrobble subcommand '{other}' (expected status)")),
    }
}

fn cmd_discord(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
        other => Err(format!("unknown discord subcommand '{other}' (expected status)")),
    }
}

fn parse_lyrics_fetch_args(args: &[String]) -> Result<spite_core::TrackQuery, String> {
    let mut title_parts = Vec::new();
    let mut artist: Option<String> = None;
    let mut album = String::new();
    let mut duration_ms: u32 = 0;
    let mut track_key: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--artist" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --artist".to_owned())?;
                artist = Some(val.trim().to_owned());
                i += 2;
            }
            "--album" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --album".to_owned())?;
                album = val.trim().to_owned();
                i += 2;
            }
            "--duration-ms" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --duration-ms".to_owned())?;
                duration_ms = raw
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --duration-ms value '{raw}' (expected unsigned integer)"))?;
                i += 2;
            }
            "--key" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --key".to_owned())?;
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    return Err("--key cannot be empty".to_owned());
                }
                track_key = Some(trimmed.to_owned());
                i += 2;
            }
            flag if flag.starts_with("--") => {
                return Err(format!("unknown lyrics fetch flag '{flag}'"));
            }
            part => {
                title_parts.push(part.to_owned());
                i += 1;
            }
        }
    }

    let title = title_parts.join(" ").trim().to_owned();
    if title.is_empty() {
        return Err(
            "usage: spite-cli lyrics fetch <title> --artist <artist> [--album <album>] [--duration-ms <ms>] [--key <track_key>]"
                .to_owned(),
        );
    }
    let artist = artist
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing required --artist <artist>".to_owned())?;
    let track_key = track_key
        .unwrap_or_else(|| format!("cli:{}:{}", artist.to_lowercase(), title.to_lowercase()));

    Ok(spite_core::TrackQuery {
        track_key,
        title,
        artist,
        album,
        duration_ms,
    })
}

fn parse_lyrics_offset_args(args: &[String]) -> Result<(String, i32), String> {
    if args.len() != 2 {
        return Err("usage: spite-cli lyrics offset <track_key> <offset_ms>".to_owned());
    }
    let key = args[0].trim();
    if key.is_empty() {
        return Err("track_key cannot be empty".to_owned());
    }
    let offset_ms = args[1]
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("invalid offset_ms '{}' (expected signed integer)", args[1]))?;
    Ok((key.to_owned(), offset_ms))
}

async fn cmd_lyrics(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "fetch" => {
            let query = parse_lyrics_fetch_args(&args[1..])?;
            match engine.fetch_lyrics(&query).await? {
                Some(lyrics) => {
                    println!(
                        "Provider: {} | Sync: {} | Offset: {} ms | Lines: {}",
                        lyrics.provider.label(),
                        lyrics.sync_kind.label(),
                        lyrics.offset_ms,
                        lyrics.lines.len()
                    );
                    for line in lyrics.lines.iter().take(8) {
                        println!("  [{:>6} ms] {}", line.start_ms, line.text);
                    }
                }
                None => {
                    println!("No lyrics found.");
                }
            }
            Ok(())
        }
        "offset" => {
            let (key, offset_ms) = parse_lyrics_offset_args(&args[1..])?;
            engine.save_lyrics_offset(&key, offset_ms);
            println!("Saved lyrics offset for '{key}': {offset_ms} ms");
            Ok(())
        }
        _ => Err(
            "usage: spite-cli lyrics <fetch <title> --artist <artist> [--album <album>] [--duration-ms <ms>] [--key <track_key>] | offset <track_key> <offset_ms>>"
                .to_owned(),
        ),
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
    println!("spite-cli — spitefy v2 Phase 1 backend smoke harness");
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
    println!("  jam status|queue <uri>|devices     Inspect Connect Jam status, queue tracks, list device flags");
    println!("  discover fresh | radar | mixes | radio <artist>");
    println!("  radio <artist <name> | song <track> --artist <artist>> [--popularity mainstream|balanced|deep]");
    println!("  lyrics fetch <title> --artist <artist> [--album <album>] [--duration-ms <ms>] [--key <track_key>]");
    println!("  lyrics offset <track_key> <offset_ms>");
    println!("  blocklist [list|add-track <uri> [name]|add-artist <name>|remove <kind> <key>|clear]");
    println!("  local scan [dir]                   Scan configured folders or [dir] for local audio");
    println!("  scrobble status                    Show ListenBrainz / Last.fm scrobbling status");
    println!("  discord status                     Show Discord Rich Presence status");
    println!("  update check                       Check GitHub Releases for a newer spitefy build");
    println!("  stats [7d|30d|year|all]            Show Local Wrapped listening statistics");
}

fn cmd_stats(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let range = args
        .first()
        .map(|s| spite_core::StatsRange::from_arg(s))
        .unwrap_or(spite_core::StatsRange::Days30);
    let stats = engine.listening_stats(range).map_err(|e| e.to_string())?;
    println!("=== spitefy Listening Stats ({}) ===", range.label());
    println!(
        "Total plays: {} ({} min) · Unique tracks: {} · Unique artists: {}",
        stats.total_plays,
        stats.total_ms / 60_000,
        stats.unique_tracks,
        stats.unique_artists
    );
    println!(
        "Breakdown: Spotify {} · Local {}",
        stats.spotify_plays, stats.local_plays
    );
    if !stats.top_tracks.is_empty() {
        println!("\nTop Tracks:");
        for (i, (tr, cnt)) in stats.top_tracks.iter().take(5).enumerate() {
            println!("  {}. {} — {} ({} plays)", i + 1, tr.name, tr.artist_line(), cnt);
        }
    }
    if !stats.top_artists.is_empty() {
        println!("\nTop Artists:");
        for (i, (art, cnt)) in stats.top_artists.iter().take(5).enumerate() {
            println!("  {}. {} ({} plays)", i + 1, art, cnt);
        }
    }
    Ok(())
}

async fn cmd_update(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str).unwrap_or("check") {
        "check" => {
            println!("Current version: v{}", env!("CARGO_PKG_VERSION"));
            match engine.check_for_updates(true).await {
                Ok(spite_core::UpdateState::Available(rel)) => {
                    println!("Update available: {} ({})", rel.tag, rel.html_url);
                    println!("Asset: {}", rel.zip_filename);
                    Ok(())
                }
                Ok(spite_core::UpdateState::UpToDate { .. }) | Ok(spite_core::UpdateState::Idle) => {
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
        other => Err(format!("unknown update subcommand '{other}'. Usage: spite-cli update check")),
    }
}

fn cmd_history(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "import" => {
            let raw_path = args.get(1..).map(|s| s.join(" ")).unwrap_or_default();
            let trimmed = raw_path.trim().trim_matches('"');
            if trimmed.is_empty() {
                return Err("usage: spite-cli history import <path-to-zip-or-json>".to_owned());
            }
            let summary = engine
                .import_spotify_history(std::path::Path::new(trimmed))
                .map_err(|e| e.to_string())?;
            println!("Files processed:    {}", summary.files_processed);
            println!("Imported plays:     {}", summary.imported_plays);
            println!("Duplicates skipped: {}", summary.duplicates_skipped);
            println!("Skips recorded:     {}", summary.skips_recorded);
            println!("Non-music skipped:  {}", summary.non_music_skipped);
            Ok(())
        }
        other => Err(format!(
            "unknown history subcommand '{other}'. Usage: spite-cli history import <path>"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_dotenv_var, parse_lyrics_fetch_args, parse_lyrics_offset_args, resolve_client_id,
    };

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_owned()).collect()
    }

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

    #[test]
    fn resolves_client_id_from_cli_arg_or_existing_fallback() {
        assert_eq!(
            resolve_client_id(Some("  explicit-id  "), "existing-id").as_deref(),
            Some("explicit-id")
        );
        if std::env::var("SPOTIFY_CLIENT_ID").is_err() && !std::path::Path::new(".env").exists() {
            assert_eq!(
                resolve_client_id(Some("   "), "fallback-id").as_deref(),
                Some("fallback-id")
            );
            assert!(resolve_client_id(None, "   ").is_none());
        }
    }

    #[test]
    fn parses_lyrics_fetch_args_with_defaults_and_flags() {
        let minimal = parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "Linkin Park"]))
            .expect("valid minimal fetch args");
        assert_eq!(minimal.title, "Papercut");
        assert_eq!(minimal.artist, "Linkin Park");
        assert_eq!(minimal.album, "");
        assert_eq!(minimal.duration_ms, 0);
        assert_eq!(minimal.track_key, "cli:linkin park:papercut");

        let full = parse_lyrics_fetch_args(&s(&[
            "In",
            "the",
            "End",
            "--artist",
            "Linkin Park",
            "--album",
            "Hybrid Theory",
            "--duration-ms",
            "216000",
            "--key",
            "spotify:track:60a0Rd6pjrkxjPbaKzXjfq",
        ]))
        .expect("valid full fetch args");
        assert_eq!(full.title, "In the End");
        assert_eq!(full.album, "Hybrid Theory");
        assert_eq!(full.duration_ms, 216_000);
        assert_eq!(full.track_key, "spotify:track:60a0Rd6pjrkxjPbaKzXjfq");
    }

    #[test]
    fn rejects_invalid_lyrics_fetch_and_offset_args() {
        assert!(parse_lyrics_fetch_args(&s(&[])).is_err());
        assert!(parse_lyrics_fetch_args(&s(&["--artist", "Linkin Park"])).is_err());
        assert!(parse_lyrics_fetch_args(&s(&["Papercut"])).is_err());
        assert!(
            parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "LP", "--duration-ms", "nope"]))
                .is_err()
        );
        assert!(parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "LP", "--bogus", "1"])).is_err());
        assert!(parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "LP", "--key", "  "])).is_err());

        let (k, ms) =
            parse_lyrics_offset_args(&s(&["track:1", "-250"])).expect("valid negative offset");
        assert_eq!(k, "track:1");
        assert_eq!(ms, -250);
        assert!(parse_lyrics_offset_args(&s(&["only_one"])).is_err());
        assert!(parse_lyrics_offset_args(&s(&["  ", "100"])).is_err());
        assert!(parse_lyrics_offset_args(&s(&["track:1", "abc"])).is_err());
    }
}
