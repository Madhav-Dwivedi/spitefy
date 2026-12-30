use std::sync::Arc;
use std::sync::mpsc;

use spite_core::{AppEngine, TrackRef};

use super::library::check_saved_batch;
use super::{UiRequest, UiResponse, open_browser};

pub(crate) fn is_allowed_spotify_web_url(url: &str) -> bool {
    url.starts_with("https://open.spotify.com/")
}

pub(super) async fn handle(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::RefreshHomeMix => match engine.load_home_discovery_mix(true).await {
            Ok(mix) => {
                if let Some(ref m) = mix {
                    check_saved_batch(engine, &m.tracks, tx).await;
                }
                let _ = tx.send(UiResponse::HomeMixLoaded(mix));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadMadeForYou { force_refresh } => {
            match engine.load_made_for_you_mixes(force_refresh).await {
                Ok(mixes) => {
                    let combined: Vec<TrackRef> = mixes
                        .iter()
                        .flat_map(|m| m.tracks.iter().cloned())
                        .collect();
                    check_saved_batch(engine, &combined, tx).await;
                    let _ = tx.send(UiResponse::MadeForYouLoaded(mixes));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadGenreMix {
            slug,
            force_refresh,
        } => match engine.load_genre_mix(&slug, force_refresh).await {
            Ok(mix) => {
                check_saved_batch(engine, &mix.tracks, tx).await;
                let _ = tx.send(UiResponse::GenreMixLoaded { slug, mix });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadDiscover { fresh_days } => match engine.load_discover(fresh_days).await {
            Ok(feed) => {
                let _ = tx.send(UiResponse::DiscoverLoaded(feed));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::BuildRadio {
            generation,
            seed,
            popularity,
            limit,
            flow_mode,
            target_energy,
            target_valence,
            target_bpm,
        } => match engine
            .build_radio_with_flow(
                seed,
                popularity,
                limit,
                flow_mode,
                target_energy,
                target_valence,
                target_bpm,
            )
            .await
        {
            Ok(mix) => {
                let refs: Vec<TrackRef> = mix.tracks.iter().map(TrackRef::from_api_track).collect();
                check_saved_batch(engine, &refs, tx).await;
                let _ = tx.send(UiResponse::RadioMixLoaded { generation, mix });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SaveRadioAsPlaylist {
            name,
            description,
            uris,
        } => match engine
            .save_radio_as_playlist(&name, description.as_deref(), &uris)
            .await
        {
            Ok(pl) => {
                let _ = tx.send(UiResponse::PlaylistMutated {
                    playlist_id: pl.id,
                    msg: format!("Saved radio mix as \"{}\".", pl.name),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadListenBrainzPlaylist(pl) => {
            let identifier = pl.identifier.clone();
            match engine
                .load_listenbrainz_playlist_tracks(&identifier, 20)
                .await
            {
                Ok(resolved) => {
                    let refs: Vec<TrackRef> = resolved
                        .tracks
                        .iter()
                        .map(TrackRef::from_api_track)
                        .collect();
                    check_saved_batch(engine, &refs, tx).await;
                    let _ = tx.send(UiResponse::ListenBrainzPlaylistLoaded {
                        identifier,
                        resolved,
                    });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadBlocklist => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.list_blocklist()).await;
            match res {
                Ok(Ok(entries)) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::BlockTrack { uri_or_id, name } => {
            let eng = Arc::clone(engine);
            let name_for_toast = name.clone();
            let res = tokio::task::spawn_blocking(move || {
                eng.block_track(&uri_or_id, &name)
                    .and_then(|()| eng.list_blocklist())
            })
            .await;
            match res {
                Ok(Ok(entries)) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Won't recommend \"{name_for_toast}\"."
                    )));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::BlockArtist(name) => {
            let eng = Arc::clone(engine);
            let name_for_toast = name.clone();
            let res = tokio::task::spawn_blocking(move || {
                eng.block_artist(&name).and_then(|()| eng.list_blocklist())
            })
            .await;
            match res {
                Ok(Ok(entries)) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Won't recommend {name_for_toast}."
                    )));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::UnblockEntry { kind, target_key } => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.unblock_entry(&kind, &target_key)
                    .and_then(|()| eng.list_blocklist())
            })
            .await;
            match res {
                Ok(Ok(entries)) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(entries));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::ClearBlocklist => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.clear_blocklist()).await;
            match res {
                Ok(Ok(())) => {
                    let _ = tx.send(UiResponse::BlocklistLoaded(Vec::new()));
                    let _ = tx.send(UiResponse::Toast("Cleared discovery blocklist.".to_owned()));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::OpenExternalUrl(url) => {
            let trimmed = url.trim();
            let has_bad_chars = trimmed.chars().any(|c| c.is_control() || c.is_whitespace());
            let allowed_github = !has_bad_chars
                && reqwest::Url::parse(trimmed).is_ok_and(|parsed| {
                    parsed.scheme() == "https"
                        && parsed.username().is_empty()
                        && parsed.password().is_none()
                        && parsed.host_str() == Some("github.com")
                        && parsed.path().starts_with("/Madhav-Dwivedi/spitefy/")
                        && !parsed.path().contains("..")
                });
            let allowed = !has_bad_chars
                && (is_allowed_spotify_web_url(trimmed)
                    || allowed_github
                    || trimmed == "ms-settings:apps-volume");
            if allowed {
                if let Err(err) = open_browser(trimmed) {
                    let _ = tx.send(UiResponse::Error(err));
                }
            } else {
                let _ = tx.send(UiResponse::Error(
                    "Refused to open untrusted external URL.".to_owned(),
                ));
            }
        }
        UiRequest::FetchLyrics(query) => {
            let track_key = query.track_key.clone();
            let result = engine.fetch_lyrics(&query).await;
            let _ = tx.send(UiResponse::LyricsLoaded { track_key, result });
        }
        UiRequest::SaveLyricsOffset {
            track_key,
            offset_ms,
        } => {
            engine.save_lyrics_offset(&track_key, offset_ms);
        }
        other => return Some(other),
    }
    None
}
