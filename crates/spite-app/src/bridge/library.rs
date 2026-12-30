use std::sync::Arc;
use std::sync::mpsc;

use spite_core::{AppEngine, TrackRef, is_local_uri};

use super::{UiRequest, UiResponse};

pub(super) async fn handle(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    detail_gen: u64,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    let req = handle_catalog(engine, req, detail_gen, tx).await?;
    let req = handle_folders_and_playlists(engine, req, tx).await?;
    handle_saved_stats_and_smart(engine, req, tx).await
}

async fn handle_catalog(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    detail_gen: u64,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::LoadHome(top_range) => match engine.load_home(top_range).await {
            Ok(dash) => {
                let combined: Vec<TrackRef> = dash
                    .recently_played
                    .iter()
                    .chain(dash.top_tracks.iter())
                    .chain(dash.home_mix.iter().flat_map(|m| m.tracks.iter()))
                    .cloned()
                    .collect();
                check_saved_batch(engine, &combined, tx).await;
                let _ = tx.send(UiResponse::HomeLoaded { top_range, dash });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadTopTracks(range) => match engine.load_top_tracks(range, 24).await {
            Ok(tracks) => {
                check_saved_batch(engine, &tracks, tx).await;
                let _ = tx.send(UiResponse::TopTracksLoaded { range, tracks });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::Search(query) => match engine.search(&query, 10).await {
            Ok(bundle) => {
                check_saved_batch(engine, &bundle.tracks, tx).await;
                let _ = tx.send(UiResponse::SearchLoaded { query, bundle });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::SearchMore {
            query,
            kind,
            offset,
        } => match engine.search_page(&query, kind, 10, offset).await {
            Ok(bundle) => {
                if !bundle.tracks.is_empty() {
                    check_saved_batch(engine, &bundle.tracks, tx).await;
                }
                let _ = tx.send(UiResponse::SearchMoreLoaded {
                    query,
                    kind,
                    bundle,
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadLibrary => match engine.load_library().await {
            Ok(lib) => {
                let _ = tx.send(UiResponse::LibraryLoaded(lib));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::RefreshPlaylists => match engine.load_my_playlists().await {
            Ok(playlists) => {
                let _ = tx.send(UiResponse::PlaylistsRefreshed(playlists));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadPlaylist(id) => match engine.load_playlist(&id).await {
            Ok(pl) => {
                let refs: Vec<TrackRef> = pl
                    .item_list()
                    .iter()
                    .filter_map(|i| i.track())
                    .map(TrackRef::from_api_track)
                    .collect();
                check_saved_batch(engine, &refs, tx).await;
                let following = engine.check_following_playlist(&id).await.unwrap_or(false);
                let _ = tx.send(UiResponse::PlaylistLoaded {
                    detail_gen,
                    playlist: Box::new(pl),
                    following,
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadPlaylistMore { id, offset } => {
            match engine.load_playlist_page(&id, 50, offset).await {
                Ok(page) => {
                    let refs: Vec<TrackRef> = page
                        .items
                        .iter()
                        .filter_map(|i| i.track())
                        .map(TrackRef::from_api_track)
                        .collect();
                    check_saved_batch(engine, &refs, tx).await;
                    let _ = tx.send(UiResponse::PlaylistMoreLoaded { id, page });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadSavedTracksMore { offset } => {
            match engine.load_saved_tracks_page(30, offset).await {
                Ok(page) => {
                    check_saved_batch(engine, &page.items, tx).await;
                    let _ = tx.send(UiResponse::SavedTracksMoreLoaded { offset, page });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadSavedAlbumsMore { offset } => {
            match engine.load_saved_albums_page(30, offset).await {
                Ok(page) => {
                    let _ = tx.send(UiResponse::SavedAlbumsMoreLoaded(page));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadPlaylistsMore { offset } => {
            match engine.load_playlists_page(30, offset).await {
                Ok(page) => {
                    let _ = tx.send(UiResponse::PlaylistsMoreLoaded(page));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadFollowedArtistsMore { after } => {
            match engine.load_followed_artists_page(Some(&after), 30).await {
                Ok((items, next_after)) => {
                    let _ = tx.send(UiResponse::FollowedArtistsMoreLoaded { items, next_after });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::LoadAlbum(id) => match engine.load_album(&id).await {
            Ok(album) => {
                let saved = engine.check_saved_album(&id).await.unwrap_or(false);
                let _ = tx.send(UiResponse::AlbumLoaded {
                    detail_gen,
                    album: Box::new(album),
                    saved,
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadArtist(id) => match engine.load_artist_detail(&id).await {
            Ok(detail) => {
                check_saved_batch(engine, &detail.top_tracks, tx).await;
                let _ = tx.send(UiResponse::ArtistLoaded {
                    detail_gen,
                    detail: Box::new(detail),
                });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadQueue => match engine.load_queue().await {
            Ok(q) => {
                let _ = tx.send(UiResponse::QueueLoaded(Box::new(q)));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadHistory => match engine.load_listening_history(50).await {
            Ok(entries) => {
                let refs: Vec<TrackRef> = entries.iter().map(|e| e.track.clone()).collect();
                check_saved_batch(engine, &refs, tx).await;
                let _ = tx.send(UiResponse::HistoryLoaded(entries));
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        other => return Some(other),
    }
    None
}

async fn handle_folders_and_playlists(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::LoadPlaylistFolders => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.list_playlist_folders()).await;
            match res {
                Ok(Ok(folders)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(folders));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::CreatePlaylistFolder(name) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.create_playlist_folder(&name)
                    .and_then(|created| eng.list_playlist_folders().map(|all| (created, all)))
            })
            .await;
            match res {
                Ok(Ok((created, all))) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Created folder \"{}\".",
                        created.name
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
        UiRequest::RenamePlaylistFolder { id, name } => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.rename_playlist_folder(&id, &name)
                    .and_then(|_| eng.list_playlist_folders())
            })
            .await;
            match res {
                Ok(Ok(all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast("Renamed playlist folder.".to_owned()));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::SetPlaylistFolderCollapsed { id, collapsed } => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.set_playlist_folder_collapsed(&id, collapsed)
                    .and_then(|_| eng.list_playlist_folders())
            })
            .await;
            match res {
                Ok(Ok(all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::DeletePlaylistFolder(id) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.delete_playlist_folder(&id)
                    .and_then(|_| eng.list_playlist_folders())
            })
            .await;
            match res {
                Ok(Ok(all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast("Deleted playlist folder.".to_owned()));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::MovePlaylistToFolder {
            playlist_id,
            folder_id,
        } => {
            let unassign = folder_id.is_none();
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.move_playlist_to_folder(&playlist_id, folder_id.as_deref())
                    .and_then(|()| eng.list_playlist_folders())
            })
            .await;
            match res {
                Ok(Ok(all)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(if unassign {
                        "Removed playlist from folder.".to_owned()
                    } else {
                        "Moved playlist into folder.".to_owned()
                    }));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::ExportPlaylistFolders => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.export_playlist_folders_json()).await;
            match res {
                Ok(Ok(json)) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersExported(json));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::ImportPlaylistFolders(json) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.import_playlist_folders_json(&json)
                    .and_then(|count| eng.list_playlist_folders().map(|all| (count, all)))
            })
            .await;
            match res {
                Ok(Ok((count, all))) => {
                    let _ = tx.send(UiResponse::PlaylistFoldersLoaded(all));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Imported {count} playlist folder(s)."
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
        UiRequest::CreatePlaylist {
            name,
            description,
            public,
        } => {
            match engine
                .create_playlist(&name, description.as_deref(), public)
                .await
            {
                Ok(created) => {
                    let _ = tx.send(UiResponse::PlaylistMutated {
                        playlist_id: created.id,
                        msg: format!("Created playlist \"{}\".", created.name),
                    });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::UpdatePlaylistDetails {
            id,
            name,
            description,
            public,
        } => {
            match engine
                .update_playlist_details(&id, name.as_deref(), description.as_deref(), public)
                .await
            {
                Ok(()) => {
                    let _ = tx.send(UiResponse::PlaylistMutated {
                        playlist_id: id,
                        msg: "Updated playlist details.".to_owned(),
                    });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::AddToPlaylist {
            playlist_id,
            track_uris,
        } => {
            let refs: Vec<&str> = track_uris.iter().map(String::as_str).collect();
            match engine.add_to_playlist(&playlist_id, &refs).await {
                Ok(_) => {
                    let _ = tx.send(UiResponse::PlaylistMutated {
                        playlist_id,
                        msg: match refs.len() {
                            1 => "Added track to playlist.".to_owned(),
                            n => format!("Added {n} tracks to playlist."),
                        },
                    });
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
            }
        }
        UiRequest::RemoveFromPlaylist {
            playlist_id,
            entries,
            keep_other_copies,
            snapshot_id,
        } => {
            let result = engine
                .remove_playlist_entries(
                    &playlist_id,
                    &entries,
                    keep_other_copies,
                    snapshot_id.as_deref(),
                )
                .await
                .map(|_| format!("Removed {} track(s) from playlist.", entries.len()))
                .map_err(|err| err.to_string());
            let _ = tx.send(UiResponse::PlaylistEditFinished {
                playlist_id,
                result,
            });
        }
        UiRequest::ReorderPlaylistItems {
            playlist_id,
            range_start,
            insert_before,
            range_length,
            snapshot_id,
        } => {
            let result = engine
                .reorder_playlist_items(
                    &playlist_id,
                    range_start,
                    insert_before,
                    range_length,
                    snapshot_id.as_deref(),
                )
                .await
                .map(|_| "Reordered playlist tracks.".to_owned())
                .map_err(|err| err.to_string());
            let _ = tx.send(UiResponse::PlaylistEditFinished {
                playlist_id,
                result,
            });
        }
        other => return Some(other),
    }
    None
}

async fn handle_saved_stats_and_smart(
    engine: &Arc<AppEngine>,
    req: UiRequest,
    tx: &mpsc::Sender<UiResponse>,
) -> Option<UiRequest> {
    match req {
        UiRequest::ToggleSaveTrack(id) => match engine.toggle_save_track(&id).await {
            Ok(saved) => {
                let _ = tx.send(UiResponse::TrackSaveToggled { id, saved });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ToggleSaveAlbum(id) => match engine.toggle_save_album(&id).await {
            Ok(saved) => {
                let _ = tx.send(UiResponse::AlbumSaveToggled { id, saved });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ToggleFollowArtist(id) => match engine.toggle_follow_artist(&id).await {
            Ok(following) => {
                let _ = tx.send(UiResponse::ArtistFollowToggled { id, following });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::ToggleFollowPlaylist(id) => match engine.toggle_follow_playlist(&id).await {
            Ok(following) => {
                let _ = tx.send(UiResponse::PlaylistFollowToggled { id, following });
            }
            Err(err) => {
                let _ = tx.send(UiResponse::Error(err.to_string()));
            }
        },
        UiRequest::LoadListeningStats(range) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.listening_stats(range)).await;
            match res {
                Ok(Ok(stats)) => {
                    let _ = tx.send(UiResponse::ListeningStatsLoaded {
                        range,
                        stats: Box::new(stats),
                    });
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::LoadSmartPlaylists => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || eng.list_smart_playlists()).await;
            match res {
                Ok(Ok(list)) => {
                    let _ = tx.send(UiResponse::SmartPlaylistsLoaded(list));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::SaveSmartPlaylist(spec) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                let saved = eng.save_smart_playlist(spec)?;
                let all = eng.list_smart_playlists().unwrap_or_default();
                Ok::<_, spite_core::AppError>((saved, all))
            })
            .await;
            match res {
                Ok(Ok((saved, all))) => {
                    let _ = tx.send(UiResponse::SmartPlaylistsLoaded(all));
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Saved smart playlist \"{}\".",
                        saved.name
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
        UiRequest::DeleteSmartPlaylist(id) => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                eng.delete_smart_playlist(&id)?;
                Ok::<_, spite_core::AppError>(eng.list_smart_playlists().unwrap_or_default())
            })
            .await;
            match res {
                Ok(Ok(all)) => {
                    let _ = tx.send(UiResponse::SmartPlaylistsLoaded(all));
                    let _ = tx.send(UiResponse::Toast("Deleted smart playlist.".to_owned()));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::EvaluateSmartPlaylist {
            spec,
            saved_tracks,
            local_tracks,
        } => {
            let eng = Arc::clone(engine);
            let res = tokio::task::spawn_blocking(move || {
                let mut extra = Vec::with_capacity(saved_tracks.len() + local_tracks.len());
                extra.extend(saved_tracks.iter().cloned());
                extra.extend(local_tracks.iter().cloned());
                let tracks = eng.evaluate_smart_playlist_with_candidates(&spec, &extra)?;
                Ok::<_, spite_core::AppError>((spec.id, tracks))
            })
            .await;
            match res {
                Ok(Ok((id, tracks))) => {
                    let _ = tx.send(UiResponse::SmartPlaylistEvaluated { id, tracks });
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(err.to_string()));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Task failed: {err}")));
                }
            }
        }
        UiRequest::ExportStatsPng {
            stats,
            range,
            accent,
        } => {
            let res = tokio::task::spawn_blocking(move || {
                crate::views::stats::export_stats_png_card(&stats, range, accent)
            })
            .await;
            match res {
                Ok(Ok(path)) => {
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Saved stats card to {}",
                        path.display()
                    )));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(format!("PNG export failed: {err}")));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("PNG export task failed: {err}")));
                }
            }
        }
        UiRequest::ExportPlaylistFile {
            load_from,
            name,
            format,
            mut tracks,
        } => {
            if let Some(id) = load_from {
                match engine.load_all_playlist_tracks(&id).await {
                    Ok(all) => tracks = all,
                    Err(err) => {
                        let _ = tx.send(UiResponse::Error(format!("Export failed: {err}")));
                        return None;
                    }
                }
            }
            let write_res = tokio::task::spawn_blocking(move || {
                let (ext, content) = match format.to_ascii_lowercase().as_str() {
                    "m3u8" | "m3u" => ("m3u8", spite_core::export_playlist_m3u8(&name, &tracks)),
                    "xspf" => ("xspf", spite_core::export_playlist_xspf(&name, &tracks)),
                    _ => ("csv", spite_core::export_playlist_csv(&tracks)),
                };
                let slug: String = name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_lowercase()
                        } else {
                            '-'
                        }
                    })
                    .collect::<String>()
                    .trim_matches('-')
                    .to_owned();
                let slug = if slug.is_empty() {
                    "playlist".to_owned()
                } else {
                    slug
                };
                let dir = std::env::var_os("USERPROFILE")
                    .map(|p| std::path::PathBuf::from(p).join("Downloads"))
                    .unwrap_or_else(std::env::temp_dir);
                let _ = std::fs::create_dir_all(&dir);
                let out_path = dir.join(format!("spitefy-{slug}.{ext}"));
                std::fs::write(&out_path, content).map(|()| (tracks.len(), out_path))
            })
            .await;
            match write_res {
                Ok(Ok((count, out_path))) => {
                    let _ = tx.send(UiResponse::Toast(format!(
                        "Exported {count} tracks to {}",
                        out_path.display()
                    )));
                }
                Ok(Err(err)) => {
                    let _ = tx.send(UiResponse::Error(format!("Export failed: {err}")));
                }
                Err(err) => {
                    let _ = tx.send(UiResponse::Error(format!("Export task failed: {err}")));
                }
            }
        }
        other => return Some(other),
    }
    None
}

/// Shows what Spotify has after a change that was already on screen failed.
pub(super) async fn check_saved_batch(
    engine: &AppEngine,
    tracks: &[TrackRef],
    tx: &mpsc::Sender<UiResponse>,
) {
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<String> = tracks
        .iter()
        .map(|t| t.id.trim().to_owned())
        .filter(|id| !id.is_empty() && !is_local_uri(id) && seen.insert(id.clone()))
        .collect();
    if ids.is_empty() {
        return;
    }
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    if let Ok(saved) = engine.check_saved_tracks(&refs).await {
        let _ = tx.send(UiResponse::SavedTrackIdsChecked { ids, saved });
    }
}
