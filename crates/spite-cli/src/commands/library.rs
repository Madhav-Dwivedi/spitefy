use spite_core::AppEngine;

pub async fn cmd_library(engine: &AppEngine) -> Result<(), String> {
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

pub async fn cmd_playlist(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
            println!(
                "  {:>2}. {} — {} ({})",
                idx + 1,
                t.name,
                artists.join(", "),
                t.uri
            );
        } else {
            println!("  {:>2}. <unavailable or non-track item>", idx + 1);
        }
    }
    Ok(())
}

pub async fn cmd_local(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
        other => Err(format!(
            "unknown local subcommand '{other}' (expected scan [dir])"
        )),
    }
}

pub fn parse_lyrics_fetch_args(args: &[String]) -> Result<spite_core::TrackQuery, String> {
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
                duration_ms = raw.trim().parse::<u32>().map_err(|_| {
                    format!("invalid --duration-ms value '{raw}' (expected unsigned integer)")
                })?;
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

pub fn parse_lyrics_offset_args(args: &[String]) -> Result<(String, i32), String> {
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

pub async fn cmd_lyrics(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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

pub fn cmd_stats(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
            println!(
                "  {}. {} — {} ({} plays)",
                i + 1,
                tr.name,
                tr.artist_line(),
                cnt
            );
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

pub fn cmd_history(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
