mod commands;

use std::sync::Arc;

use spite_core::AppEngine;
use spite_store::AppPaths;

use commands::discovery::{cmd_blocklist, cmd_discover, cmd_radio, cmd_search};
use commands::integrations::{cmd_auth, cmd_discord, cmd_scrobble, cmd_status, cmd_update};
use commands::library::{cmd_history, cmd_library, cmd_local, cmd_lyrics, cmd_playlist, cmd_stats};
use commands::playback::{cmd_devices, cmd_jam, cmd_queue, cmd_soloist};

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
        other => Err(format!(
            "unknown command '{other}'. Run 'spite-cli --help'."
        )),
    }
}

pub(crate) fn open_browser(url: &str) {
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
    println!(
        "  status                             Show paths, Web API auth, Soloist status, DB stats"
    );
    println!(
        "  auth [client_id]                   Run PKCE browser OAuth flow (reads SPOTIFY_CLIENT_ID from env/.env)"
    );
    println!("  soloist save-key <api_key>         Save Soloist API key into OS credential vault");
    println!("  soloist status                     Show Soloist status");
    println!(
        "  soloist trace                      Launch Soloist and stream WS status/events until Ctrl+C"
    );
    println!("  soloist play [uri] | pause | next | prev | activate");
    println!("  search <query>                     Search Spotify Web API");
    println!(
        "  library                            List user playlists, saved albums, followed artists"
    );
    println!("  playlist <playlist_id>             Fetch playlist metadata and tracks");
    println!("  queue                              Show Spotify Connect current track and queue");
    println!("  devices                            List Spotify Connect devices");
    println!(
        "  jam status|queue <uri>|devices     Inspect Connect Jam status, queue tracks, list device flags"
    );
    println!("  discover fresh | radar | mixes | radio <artist>");
    println!(
        "  radio <artist <name> | song <track> --artist <artist>> [--popularity mainstream|balanced|deep]"
    );
    println!(
        "  lyrics fetch <title> --artist <artist> [--album <album>] [--duration-ms <ms>] [--key <track_key>]"
    );
    println!("  lyrics offset <track_key> <offset_ms>");
    println!(
        "  blocklist [list|add-track <uri> [name]|add-artist <name>|remove <kind> <key>|clear]"
    );
    println!(
        "  local scan [dir]                   Scan configured folders or [dir] for local audio"
    );
    println!("  scrobble status                    Show ListenBrainz / Last.fm scrobbling status");
    println!("  discord status                     Show Discord Rich Presence status");
    println!(
        "  update check                       Check GitHub Releases for a newer spitefy build"
    );
    println!("  stats [7d|30d|year|all]            Show Local Wrapped listening statistics");
}

#[cfg(test)]
mod tests {
    use super::{parse_dotenv_var, resolve_client_id};
    use crate::commands::library::{parse_lyrics_fetch_args, parse_lyrics_offset_args};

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
            parse_dotenv_var(
                "export SPOTIFY_CLIENT_ID='abcdef0123456789abcdef0123456789'",
                "SPOTIFY_CLIENT_ID"
            )
            .as_deref(),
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
        assert!(
            parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "LP", "--bogus", "1"])).is_err()
        );
        assert!(
            parse_lyrics_fetch_args(&s(&["Papercut", "--artist", "LP", "--key", "  "])).is_err()
        );

        let (k, ms) =
            parse_lyrics_offset_args(&s(&["track:1", "-250"])).expect("valid negative offset");
        assert_eq!(k, "track:1");
        assert_eq!(ms, -250);
        assert!(parse_lyrics_offset_args(&s(&["only_one"])).is_err());
        assert!(parse_lyrics_offset_args(&s(&["  ", "100"])).is_err());
        assert!(parse_lyrics_offset_args(&s(&["track:1", "abc"])).is_err());
    }
}
