use std::sync::Arc;
use std::sync::mpsc;

use spite_core::{AppCommand, AppEngine};

use super::{UiRequest, UiResponse, open_browser};

pub(super) async fn handle(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::Play => engine.dispatch(AppCommand::Play).await,
        UiRequest::PlayUri(uri) => engine.dispatch(AppCommand::PlayUri(uri)).await,
        UiRequest::PlayUriForce(uri) => engine.dispatch(AppCommand::PlayUri(uri)).await,
        UiRequest::PlayContext {
            context_uri,
            offset,
            fallback_track_uri,
        } => {
            engine
                .dispatch(AppCommand::PlayContext {
                    context_uri,
                    offset,
                    fallback_track_uri,
                })
                .await;
        }
        UiRequest::PlayContextWithFallback {
            context_uri,
            offset,
            fallback_uris,
            start_index,
        } => {
            if let Err(err) = engine
                .play_context_with_fallback_uris(&context_uri, offset, &fallback_uris, start_index)
                .await
            {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::PlayTrackList { uris, start_index } => {
            engine
                .dispatch(AppCommand::PlayTrackList { uris, start_index })
                .await;
        }
        UiRequest::Pause => engine.dispatch(AppCommand::Pause).await,
        UiRequest::Next => engine.dispatch(AppCommand::Next).await,
        UiRequest::Prev => engine.dispatch(AppCommand::Prev).await,
        UiRequest::Seek(ms) => engine.dispatch(AppCommand::Seek(ms)).await,
        UiRequest::SetVolume(vol) => engine.dispatch(AppCommand::SetVolume(vol)).await,
        UiRequest::SetShuffle(s) => engine.dispatch(AppCommand::SetShuffle(s)).await,
        UiRequest::SetRepeat(r) => engine.dispatch(AppCommand::SetRepeat(r)).await,
        UiRequest::AddToQueue(uri) => match engine.add_to_queue(&uri).await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast("Added to queue.".to_owned()));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::PlayNext(track) => {
            let _ = tx.send(match engine.play_next(track).await {
                Ok(msg) => UiResponse::Toast(msg),
                Err(err) => UiResponse::Error(err.to_string()),
            });
        }
        UiRequest::PlayQueueItem { index, uris } => {
            if let Err(err) = engine.play_queue_item(index, &uris).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::PlaySearchTrack(track) => {
            if let Err(err) = engine.play_search_track(track).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::QueueReorder { from, to } => {
            engine.queue_reorder(from, to);
        }
        UiRequest::QueueRemove(idx) => {
            engine.queue_remove(idx);
        }
        UiRequest::QueueClearUpNext => {
            engine.queue_clear_up_next();
            let _ = tx.send(UiResponse::Toast("Cleared Up Next queue.".to_owned()));
        }
        UiRequest::SaveQueueAsPlaylist(name) => match engine.save_queue_as_playlist(&name).await {
            Ok(saved_name) => {
                let _ = tx.send(UiResponse::Toast(format!(
                    "Saved queue as playlist \"{saved_name}\"."
                )));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SetJamCompanion(on) => {
            engine.set_jam_companion(on);
            let _ = tx.send(UiResponse::Toast(if on {
                "Jam Companion enabled — Autoplay paused.".to_owned()
            } else {
                "Jam Companion ended.".to_owned()
            }));
            if on && engine.auth().status().connected {
                let _ = engine.playback().refresh_connect_state().await;
                let _ = engine.devices().await;
            }
        }
        UiRequest::SetJamSafeQueue(on) => {
            engine.set_jam_safe_queue(on);
        }
        UiRequest::DeactivateSoloist => match engine.deactivate_soloist().await {
            Ok(()) => {
                let _ = tx.send(UiResponse::Toast(
                    "Released local spitefy speaker.".to_owned(),
                ));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::OpenJamInviteUrl(raw) => match spite_core::validate_jam_invite_url(&raw) {
            Ok(url) => {
                if let Err(err) = open_browser(&url) {
                    let _ = tx.send(UiResponse::Error(err));
                    return None;
                }
                if !engine.state().jam.companion_enabled {
                    engine.set_jam_companion(true);
                }
                let _ = tx.send(UiResponse::Toast(
                    "Opened Spotify Jam link — pick 'spitefy' in Spotify Connect to play audio here."
                        .to_owned(),
                ));
            }
            Err(msg) => {
                let _ = tx.send(UiResponse::Error(msg));
            }
        },
        UiRequest::TransferDevice { device_id, play } => {
            engine
                .dispatch(AppCommand::TransferDevice { device_id, play })
                .await;
        }
        UiRequest::RefreshDevices => match engine.devices().await {
            Ok(list) => {
                let _ = tx.send(UiResponse::DevicesLoaded(list));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RefreshConnectState => {
            if let Err(err) = engine.playback().refresh_connect_state().await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::ScanLocalFiles => match engine.scan_local_files(None).await {
            Ok(tracks) => {
                let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::AddLocalMusicDir(dir) => match engine.add_local_music_dir(&dir) {
            Ok(_) => match engine.scan_local_files(None).await {
                Ok(tracks) => {
                    let count = tracks.len();
                    let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Added folder and scanned {count} local track(s)."
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            },
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RemoveLocalMusicDir(dir) => match engine.remove_local_music_dir(&dir) {
            Ok(_) => match engine.scan_local_files(None).await {
                Ok(tracks) => {
                    let _ = tx.send(UiResponse::LocalFilesLoaded(tracks));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            },
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::PlayLocalTracks {
            tracks,
            start_index,
        } => {
            if let Err(err) = engine.play_local_tracks(tracks, start_index).await {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        UiRequest::SetLocalEq(cfg) => {
            if let Err(err) = engine.set_local_eq(cfg) {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        }
        other => return Some(other),
    }
    None
}
