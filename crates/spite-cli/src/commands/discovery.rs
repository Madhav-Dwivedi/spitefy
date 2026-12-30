use spite_core::AppEngine;
use spite_discovery::{DiscoveryPopularity, FlowMode, RadioSeed};

pub async fn cmd_search(engine: &AppEngine, query: &str) -> Result<(), String> {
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

pub async fn cmd_discover(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err("usage: spite-cli discover <fresh|radar|mixes|radio <artist>>".to_owned());
    };
    match sub {
        "fresh" => {
            let feed = engine.load_discover(14).await.map_err(|e| e.to_string())?;
            println!(
                "Personalized Spotify Fresh Releases ({}):",
                feed.fresh_releases.len()
            );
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
                println!(
                    "  - {} — {} ({})",
                    t.name,
                    t.artists
                        .iter()
                        .map(|a| a.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    t.uri
                );
            }
            Ok(())
        }
        other => Err(format!("unknown discover subcommand '{other}'")),
    }
}

pub async fn cmd_radio(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let Some(kind) = args.first().map(String::as_str) else {
        return Err(
            "usage: spite-cli radio <artist <name> | song <track> --artist <artist>> [--popularity mainstream|balanced|deep]"
                .to_owned(),
        );
    };
    let mut popularity =
        DiscoveryPopularity::from_key(&engine.state().settings.discovery_popularity);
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
                return Err(
                    "usage: spite-cli radio artist <name> [--popularity mainstream|balanced|deep]"
                        .to_owned(),
                );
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

pub fn cmd_blocklist(engine: &AppEngine, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let entries = engine.list_blocklist().map_err(|e| e.to_string())?;
            if entries.is_empty() {
                println!("Discovery blocklist is empty.");
            } else {
                println!("Discovery Blocklist ({}):", entries.len());
                for e in entries {
                    println!("  - [{}] {} (key={})", e.kind, e.display_name, e.target_key);
                }
            }
            Ok(())
        }
        "add-track" => {
            let key = args
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "usage: spite-cli blocklist add-track <uri_or_id> [display_name]".to_owned()
                })?;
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
            let kind = args.get(1).map(|s| s.as_str()).ok_or_else(|| {
                "usage: spite-cli blocklist remove <track|artist> <target_key>".to_owned()
            })?;
            let key = args[2..].join(" ").trim().to_owned();
            if key.is_empty() {
                return Err(
                    "usage: spite-cli blocklist remove <track|artist> <target_key>".to_owned(),
                );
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
