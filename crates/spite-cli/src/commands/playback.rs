use std::sync::Arc;
use std::time::Duration;

use spite_core::AppEngine;
use spite_soloist::{SoloistCommand, SoloistEvent};

pub async fn cmd_soloist(engine: &Arc<AppEngine>, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(
            "usage: spite-cli soloist <save-key|status|trace|play|pause|next|prev|activate>"
                .to_owned(),
        );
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
            println!(
                "Soloist API key saved. state={:?}, installed={}",
                st.state, st.installed
            );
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
            println!(
                "Soloist started: state={:?}, has_key={}, installed={}",
                st.state, st.has_api_key, st.installed
            );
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
            println!(
                "Waiting for Soloist WebSocket connection (state={:?})...",
                st.state
            );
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
                match ev {
                    Ok(sev)
                        if matches!(sev.event, SoloistEvent::AuthState { logged_in: true, .. } | SoloistEvent::PlaybackState(_)) =>
                    {
                        return Ok(());
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Err("Soloist event stream closed before becoming ready.".to_owned());
                    }
                    _ => {}
                }
            }
        }
    }
}

pub async fn cmd_queue(engine: &AppEngine) -> Result<(), String> {
    let queue = engine.load_queue().await.map_err(|e| e.to_string())?;
    match queue.currently_playing {
        Some(ref t) => {
            let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
            println!(
                "Now Playing: {} — {} ({})",
                t.name,
                artists.join(", "),
                t.uri
            );
        }
        None => println!("Now Playing: <nothing>"),
    }
    println!("Up Next ({}):", queue.queue.len());
    for (idx, t) in queue.queue.iter().take(15).enumerate() {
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

pub async fn cmd_devices(engine: &AppEngine) -> Result<(), String> {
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

pub async fn cmd_jam(engine: &AppEngine, args: &[String]) -> Result<(), String> {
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
