use std::sync::Arc;

use parking_lot::Mutex;
use spite_api::{SpotifyApiClient, SpotifyAuth, Track as ApiTrack};
use spite_audio::{LocalAudioState, LocalPlaybackStatus};
use spite_soloist::{
    RepeatMode, SoloistConfig, SoloistEntity, SoloistEvent, SoloistManager, SoloistSnapshot,
    SoloistState, SoloistStatus,
};
use spite_store::Store;

use super::{BoxFuture, LocalPlaybackBackend, PlaybackController, RouteTarget, choose_route};
use crate::model::{PlaybackTarget, TrackRef, TrackSource};

fn soloist_status(logged_in: bool, is_active: bool, state: SoloistState) -> SoloistStatus {
    SoloistStatus {
        supported: true,
        enabled: true,
        installed: true,
        version: "1.0.0".into(),
        has_api_key: true,
        state,
        logged_in,
        is_active,
        device_name: "spitefy".into(),
        error: String::new(),
    }
}

#[test]
fn choose_route_prefers_active_soloist_and_activates_on_ready_play() {
    let active = soloist_status(true, true, SoloistState::Ready);
    assert_eq!(
        choose_route(
            &PlaybackTarget::None,
            &active,
            false,
            false,
            Some("dev1"),
            false,
            true,
        ),
        RouteTarget::Soloist {
            needs_activate: false
        }
    );

    let ready_inactive = soloist_status(true, false, SoloistState::Ready);
    assert_eq!(
        choose_route(
            &PlaybackTarget::None,
            &ready_inactive,
            true,
            false,
            None,
            false,
            true,
        ),
        RouteTarget::Soloist {
            needs_activate: true
        }
    );

    let remote_target = PlaybackTarget::RemoteConnect {
        device_id: "speaker-1".into(),
        device_name: "Kitchen".into(),
    };
    // Passive RemoteConnect (not explicitly selected) prefers ready Soloist on play.
    assert_eq!(
        choose_route(
            &remote_target,
            &ready_inactive,
            false,
            false,
            None,
            false,
            true,
        ),
        RouteTarget::Soloist {
            needs_activate: true
        }
    );
    // Passive RemoteConnect stays on speaker for pause / add_to_queue (prefer_soloist_takeover = false).
    assert_eq!(
        choose_route(
            &remote_target,
            &ready_inactive,
            true,
            false,
            None,
            false,
            false,
        ),
        RouteTarget::RemoteConnect {
            device_id: Some("speaker-1".into())
        }
    );
    // Explicitly selected RemoteConnect stays on the remote speaker even on explicit URI clicks.
    assert_eq!(
        choose_route(
            &remote_target,
            &ready_inactive,
            true,
            false,
            None,
            true,
            true,
        ),
        RouteTarget::RemoteConnect {
            device_id: Some("speaker-1".into())
        }
    );
    // Clicking an explicit Spotify URI escapes Local target cleanly.
    assert_eq!(
        choose_route(
            &PlaybackTarget::Local,
            &ready_inactive,
            true,
            false,
            None,
            false,
            true,
        ),
        RouteTarget::Soloist {
            needs_activate: true
        }
    );

    let unpaired = soloist_status(false, false, SoloistState::NeedsPairing);
    assert!(matches!(
        choose_route(
            &PlaybackTarget::None,
            &unpaired,
            true,
            false,
            None,
            false,
            true
        ),
        RouteTarget::Unavailable(_)
    ));

    // After Soloist deactivates (target == None, preferred remote device known),
    // non-takeover commands (like background queue/autoplay) must NOT reclaim Soloist.
    assert_eq!(
        choose_route(
            &PlaybackTarget::None,
            &ready_inactive,
            true,
            false,
            Some("phone-1"),
            false,
            false,
        ),
        RouteTarget::RemoteConnect {
            device_id: Some("phone-1".into())
        }
    );
}

#[test]
fn soloist_undecorated_updates_preserve_hydrated_metadata_and_autoplay_uris() {
    let dir = std::env::temp_dir().join(format!("spite_pb_hydrate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = spite_store::AppPaths::in_dir(dir.clone());
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path).unwrap();
    let auth = SpotifyAuth::new(String::new());
    let api = SpotifyApiClient::new(auth);
    let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
    let ctrl = PlaybackController::new(soloist, api, Arc::clone(&store), None);

    let cur_uri = "spotify:track:cur123";
    let q1_uri = "spotify:track:q1";
    let q2_uri = "spotify:track:auto2";

    ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
        status: "playing".into(),
        item: SoloistEntity {
            uri: cur_uri.into(),
            name: String::new(),
            duration_ms: 202_000,
            ..Default::default()
        },
        is_active: true,
        ..Default::default()
    })));
    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
        upcoming: vec![
            SoloistEntity {
                uri: q1_uri.into(),
                name: String::new(),
                ..Default::default()
            },
            SoloistEntity {
                uri: q2_uri.into(),
                name: String::new(),
                ..Default::default()
            },
        ],
    });
    ctrl.set_autoplay_uris(vec![q2_uri.into()]);

    // Undecorated track should not be recorded into play history yet.
    assert!(store.recent_history(5).unwrap().is_empty());

    let api_track = |id: &str, name: &str, artist: &str| ApiTrack {
        id: id.into(),
        uri: format!("spotify:track:{id}"),
        name: name.into(),
        duration_ms: 202_000,
        artists: vec![spite_api::SimpleArtist {
            id: format!("art-{id}"),
            uri: format!("spotify:artist:art-{id}"),
            name: artist.into(),
        }],
        album: spite_api::SimpleAlbum {
            id: format!("alb-{id}"),
            uri: format!("spotify:album:alb-{id}"),
            name: "Test Album".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    let hydrated_cur = api_track("cur123", "Current Song", "Artist A");
    let hydrated_q = vec![
        api_track("q1", "First Queued", "Artist B"),
        api_track("auto2", "Autoplay Pick", "Artist C"),
    ];
    ctrl.hydrate_from_connect_queue(Some(&hydrated_cur), &hydrated_q);

    assert_eq!(
        ctrl.snapshot()
            .current_track
            .as_ref()
            .map(|t| t.name.as_str()),
        Some("Current Song")
    );
    let q_snap = ctrl.queue();
    assert_eq!(q_snap.upcoming[0].name, "First Queued");
    assert_eq!(q_snap.upcoming[1].name, "Autoplay Pick");
    assert_eq!(q_snap.autoplay_uris, vec![q2_uri.to_owned()]);

    // Subsequent undecorated Soloist updates for same URIs preserve hydrated names.
    ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
        status: "playing".into(),
        item: SoloistEntity {
            uri: cur_uri.into(),
            name: String::new(),
            duration_ms: 202_000,
            ..Default::default()
        },
        is_active: true,
        ..Default::default()
    })));
    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
        upcoming: vec![
            SoloistEntity {
                uri: q1_uri.into(),
                name: String::new(),
                ..Default::default()
            },
            SoloistEntity {
                uri: q2_uri.into(),
                name: String::new(),
                ..Default::default()
            },
        ],
    });

    assert_eq!(
        ctrl.snapshot()
            .current_track
            .as_ref()
            .map(|t| t.name.as_str()),
        Some("Current Song")
    );
    let q_snap_after = ctrl.queue();
    assert_eq!(q_snap_after.upcoming[0].name, "First Queued");
    assert_eq!(q_snap_after.upcoming[1].name, "Autoplay Pick");
    assert_eq!(q_snap_after.autoplay_uris, vec![q2_uri.to_owned()]);

    // Deep queue merge: 10 Soloist items + 20 Connect queue items preserves all 20
    // even after a subsequent 10-track QueueChanged event.
    let ten_soloist: Vec<SoloistEntity> = (1..=10)
        .map(|i| SoloistEntity {
            uri: format!("spotify:track:t{i}"),
            name: format!("Track {i}"),
            ..Default::default()
        })
        .collect();
    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
        upcoming: ten_soloist.clone(),
    });
    let twenty_api: Vec<ApiTrack> = (1..=20)
        .map(|i| api_track(&format!("t{i}"), &format!("Track {i}"), "Artist X"))
        .collect();
    ctrl.hydrate_from_connect_queue(Some(&hydrated_cur), &twenty_api);
    assert_eq!(ctrl.queue().upcoming.len(), 20);
    assert_eq!(ctrl.queue().upcoming[19].uri, "spotify:track:t20");

    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
        upcoming: ten_soloist,
    });
    assert_eq!(ctrl.queue().upcoming.len(), 20);
    assert_eq!(ctrl.queue().upcoming[10].uri, "spotify:track:t11");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn context_lookahead_extends_unshuffled_playlist_queue_past_20_and_clears_on_shuffle() {
    let dir = std::env::temp_dir().join(format!("spite_pb_lookahead_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = spite_store::AppPaths::in_dir(dir.clone());
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path).unwrap();
    let auth = SpotifyAuth::new(String::new());
    let api = SpotifyApiClient::new(auth);
    let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
    let ctrl = PlaybackController::new(soloist, api, Arc::clone(&store), None);

    let playlist_tracks: Vec<String> = (1..=50)
        .map(|i| {
            serde_json::to_string(&TrackRef {
                id: format!("p{i}"),
                uri: format!("spotify:track:p{i}"),
                name: format!("Track {i}"),
                artists: vec!["Artist".into()],
                ..TrackRef::default()
            })
            .unwrap()
        })
        .collect();
    store
        .replace_playlist_snapshot("pl_deep", "snap1", "\"Deep\"", &playlist_tracks)
        .unwrap();

    ctrl.apply_soloist_event(&SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
        status: "playing".into(),
        item: SoloistEntity {
            uri: "spotify:track:p1".into(),
            name: "Track 1".into(),
            duration_ms: 180_000,
            ..Default::default()
        },
        context: SoloistEntity {
            uri: "spotify:playlist:pl_deep".into(),
            name: "Deep".into(),
            ..Default::default()
        },
        shuffle: false,
        is_active: true,
        ..Default::default()
    })));
    let ten_next: Vec<SoloistEntity> = (2..=11)
        .map(|i| SoloistEntity {
            uri: format!("spotify:track:p{i}"),
            name: format!("Track {i}"),
            ..Default::default()
        })
        .collect();
    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged { upcoming: ten_next });

    let q = ctrl.queue();
    assert_eq!(q.upcoming.len(), 49);
    assert_eq!(q.context_lookahead_count, 39);
    assert_eq!(q.upcoming.last().unwrap().uri, "spotify:track:p50");

    ctrl.apply_soloist_event(&SoloistEvent::OptionsChanged {
        shuffle: true,
        repeat: RepeatMode::Off,
    });
    let q_shuf = ctrl.queue();
    assert_eq!(q_shuf.upcoming.len(), 10);
    assert_eq!(q_shuf.context_lookahead_count, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Default)]
struct MockLocalBackend {
    played: Mutex<Vec<String>>,
    stopped: Mutex<usize>,
    volume: Mutex<Option<u8>>,
}

impl LocalPlaybackBackend for MockLocalBackend {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
        if uri_or_path.contains("missing") {
            return Box::pin(async { Err("local file not found".to_owned()) });
        }
        self.played.lock().push(uri_or_path.to_owned());
        Box::pin(async { Ok(()) })
    }
    fn pause(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    fn resume(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    fn seek(&self, _position_ms: u32) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    fn set_volume(&self, volume: u8) -> BoxFuture<'_, Result<(), String>> {
        *self.volume.lock() = Some(volume);
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, Result<(), String>> {
        *self.stopped.lock() += 1;
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn local_queue_playback_next_prev_repeat_and_auto_advance_work() {
    let dir = std::env::temp_dir().join(format!("spite_pb_local_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = spite_store::AppPaths::in_dir(dir.clone());
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path).unwrap();
    let auth = SpotifyAuth::new(String::new());
    let api = SpotifyApiClient::new(auth);
    let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
    let mock = Arc::new(MockLocalBackend::default());
    let ctrl = PlaybackController::new(soloist, api, Arc::clone(&store), Some(mock.clone()));

    let local_tracks: Vec<TrackRef> = (1..=3)
        .map(|i| TrackRef {
            id: format!("local:file:C:\\Music\\t{i}.flac"),
            uri: format!("local:file:C:\\Music\\t{i}.flac"),
            name: format!("Local {i}"),
            artists: vec!["Local Artist".into()],
            duration_ms: 180_000,
            source: TrackSource::Local(std::path::PathBuf::from(format!("C:\\Music\\t{i}.flac"))),
            ..TrackRef::default()
        })
        .collect();

    ctrl.play_local_track_list(local_tracks.clone(), 0)
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().target, PlaybackTarget::Local);
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 1");
    assert_eq!(ctrl.queue().upcoming.len(), 2);

    // User queue track jumps ahead of album/folder track 2.
    ctrl.add_to_queue("local:file:C:\\Music\\bonus.flac")
        .await
        .unwrap();
    assert_eq!(ctrl.queue().upcoming.len(), 3);
    assert_eq!(
        ctrl.queue().upcoming[0].uri,
        "local:file:C:\\Music\\bonus.flac"
    );

    // Auto-finish plays bonus track, and only once per generation.
    let finish_gen1 = LocalAudioState {
        status: LocalPlaybackStatus::Idle,
        path: None,
        position_ms: 180_000,
        generation: 1,
        finished_generation: 1,
    };
    ctrl.handle_local_audio_state(&finish_gen1).await;
    ctrl.handle_local_audio_state(&finish_gen1).await;
    assert_eq!(
        ctrl.snapshot().current_track.unwrap().uri,
        "local:file:C:\\Music\\bonus.flac"
    );

    // Next resumes folder list at Local 2, then next goes to Local 3.
    ctrl.next().await.unwrap();
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 2");
    ctrl.next().await.unwrap();
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 3");

    // Enable context repeat -> wraps back to Local 1.
    ctrl.set_repeat(RepeatMode::Context).await.unwrap();
    ctrl.next().await.unwrap();
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 1");

    // Prev at start with context repeat wraps back to Local 3.
    ctrl.prev().await.unwrap();
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "Local 3");

    let _ = std::fs::remove_dir_all(&dir);
}

fn local_controller(
    name: &str,
) -> (
    Arc<PlaybackController>,
    Arc<MockLocalBackend>,
    std::path::PathBuf,
) {
    let dir = std::env::temp_dir().join(format!("spite_pb_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = spite_store::AppPaths::in_dir(dir.clone());
    paths.ensure_dirs().unwrap();
    let store = Store::open(&paths.db_path).unwrap();
    let api = SpotifyApiClient::new(SpotifyAuth::new(String::new()));
    let soloist = SoloistManager::new(SoloistConfig::new(paths.soloist_root.clone()));
    let mock = Arc::new(MockLocalBackend::default());
    let ctrl = PlaybackController::new(soloist, api, store, Some(mock.clone()));
    (ctrl, mock, dir)
}

fn local_file(name: &str) -> TrackRef {
    let uri = format!("local:file:C:/Music/{name}.flac");
    TrackRef {
        id: uri.clone(),
        uri,
        name: name.to_owned(),
        artists: vec!["Local Artist".into()],
        duration_ms: 180_000,
        source: TrackSource::Local(format!("C:/Music/{name}.flac").into()),
        ..TrackRef::default()
    }
}

fn finished(generation: u64) -> LocalAudioState {
    LocalAudioState {
        status: LocalPlaybackStatus::Idle,
        path: None,
        position_ms: 180_000,
        generation,
        finished_generation: generation,
    }
}

fn soloist_playing(uri: &str) -> SoloistEvent {
    SoloistEvent::PlaybackState(Box::new(SoloistSnapshot {
        status: "playing".into(),
        item: SoloistEntity {
            uri: uri.into(),
            name: "Spotify Song".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
        is_active: true,
        volume: 40,
        ..Default::default()
    }))
}

#[tokio::test]
async fn spotify_state_does_not_replace_a_local_session() {
    let (ctrl, _mock, dir) = local_controller("guard");
    ctrl.play_local_track_list(vec![local_file("one"), local_file("two")], 0)
        .await
        .unwrap();

    // Soloist reports its paused or stale track while the local file plays.
    let event = soloist_playing("spotify:track:other");
    assert!(ctrl.apply_soloist_event(&event).is_none());
    // Right after the start this is an echo, not somebody taking over.
    assert!(!ctrl.is_soloist_takeover(&event));
    // Not signed in, so this would fail if it still asked Spotify for the player state.
    ctrl.refresh_connect_state().await.unwrap();
    assert_eq!(ctrl.snapshot().target, PlaybackTarget::Local);
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "one");

    // Once local playback is stopped, Spotify updates count again.
    ctrl.stop_local_playback().await;
    ctrl.apply_soloist_event(&event);
    assert_eq!(ctrl.snapshot().target, PlaybackTarget::Soloist);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn local_files_in_up_next_play_locally_and_unplayable_ones_are_skipped() {
    let (ctrl, mock, dir) = local_controller("upnext");
    ctrl.play_local_track_list(vec![local_file("one"), local_file("two")], 0)
        .await
        .unwrap();
    ctrl.queue_virtual_append(local_file("missing"));
    ctrl.queue_virtual_append(local_file("queued"));

    ctrl.handle_local_audio_state(&finished(1)).await;
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "queued");
    ctrl.handle_local_audio_state(&finished(2)).await;
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "two");
    assert_eq!(mock.played.lock().len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn repeat_one_repeats_the_track_that_came_from_up_next() {
    let (ctrl, _mock, dir) = local_controller("repeat");
    ctrl.play_local_track_list(vec![local_file("one")], 0)
        .await
        .unwrap();
    ctrl.play_next(local_file("queued"));
    ctrl.next().await.unwrap();
    ctrl.set_repeat(RepeatMode::Track).await.unwrap();
    ctrl.handle_local_audio_state(&finished(1)).await;
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "queued");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn local_playback_keeps_the_volume_and_enters_play_history() {
    let (ctrl, mock, dir) = local_controller("volume");
    ctrl.restore_volume(30);
    ctrl.play_local_track_list(vec![local_file("one")], 0)
        .await
        .unwrap();
    assert_eq!(*mock.volume.lock(), Some(30));
    assert_eq!(ctrl.snapshot().volume, 30);

    ctrl.set_volume(55).await.unwrap();
    assert_eq!(ctrl.own_volume(), 55);
    assert_eq!(ctrl.store.recent_history(5).unwrap().len(), 1);
    assert!(ctrl.store.recent_spotify_history(5).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn up_next_is_watched_while_soloist_plays_and_returns_after_a_remote_device() {
    let (ctrl, _mock, dir) = local_controller("watch");
    ctrl.apply_soloist_event(&soloist_playing("spotify:track:now"));
    assert!(!ctrl.has_pending_handoff());
    ctrl.play_next(local_file("queued"));
    assert!(ctrl.has_pending_handoff());

    // A phone takes over, then playback comes back to this computer.
    ctrl.set_remote_upcoming(Vec::new(), Vec::new());
    assert_eq!(ctrl.queue().virtual_up_next_count, 0);
    ctrl.apply_soloist_event(&soloist_playing("spotify:track:now"));
    assert!(ctrl.has_pending_handoff());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lists_over_fifty_keep_the_full_suffix() {
    let tracks: Vec<_> = (0..60).map(|i| format!("spotify:track:{i}")).collect();
    for start in [0, 7, 59] {
        let suffix = super::commands::playback_suffix(&tracks, start);
        assert_eq!(suffix, tracks[start..]);
    }
}

#[test]
fn conflicting_device_names_never_override_known_id() {
    let device = |id: &str| spite_api::ConnectDevice {
        id: Some(id.into()),
        name: "player".into(),
        ..Default::default()
    };
    for list in [[device("a"), device("b")], [device("b"), device("a")]] {
        assert_eq!(super::soloist_id(&list, Some("b"), "player"), Some("b"));
        assert_eq!(super::soloist_id(&list, None, "player"), None);
        assert_eq!(super::soloist_id(&list, Some("c"), "player"), None);
    }
    assert_eq!(super::soloist_id(&[device("a")], None, "PLAYER"), Some("a"));
}

#[tokio::test]
async fn catalog_refresh_preserves_local_queue_and_repeat_boundaries() {
    let (ctrl, _, dir) = local_controller("catalog");
    ctrl.play_local_track_list(
        vec![local_file("one"), local_file("one"), local_file("two")],
        0,
    )
    .await
    .unwrap();
    let before = ctrl.snapshot().generation;
    ctrl.refresh_context_lookahead_from_store();
    assert_eq!(ctrl.queue().upcoming.len(), 2);
    ctrl.next().await.unwrap();
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "one");
    let second = ctrl.snapshot().generation;
    assert!(second > before);
    ctrl.set_repeat(RepeatMode::Track).await.unwrap();
    ctrl.handle_local_audio_state(&finished(1)).await;
    assert!(ctrl.snapshot().generation > second);
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "one");
    ctrl.checkpoint_listen(true);
    let rows = ctrl.store.recent_history(5).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.listened_ms.unwrap() < 10000));
    drop(ctrl);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn connect_idle_and_delayed_queue_responses_respect_new_session() {
    use crate::PlaybackStatus;
    let (ctrl, _, dir) = local_controller("late_queue");
    ctrl.set_optimistic_remote_target("a", "player");
    ctrl.snapshot_tx.send_modify(|s| {
        s.status = PlaybackStatus::Playing;
        s.current_track = Some(TrackRef {
            uri: "spotify:track:first".into(),
            ..Default::default()
        });
        s.context_uri = Some("spotify:album:album".into());
    });
    let request = ctrl.snapshot();
    assert!(ctrl.guard_queue_response(&request).await.is_some());
    ctrl.clear_idle_connect();
    assert_eq!(ctrl.snapshot().status, PlaybackStatus::Idle);
    assert!(ctrl.snapshot().current_track.is_none());
    assert!(ctrl.snapshot().context_uri.is_none());
    assert!(ctrl.guard_queue_response(&request).await.is_none());
    ctrl.snapshot_tx.send_replace(request.clone());
    ctrl.set_optimistic_remote_target("b", "player");
    assert!(ctrl.guard_queue_response(&request).await.is_none());
    ctrl.play_local_track_list(vec![local_file("one"), local_file("two")], 0)
        .await
        .unwrap();
    ctrl.clear_idle_connect();
    assert!(ctrl.guard_queue_response(&request).await.is_none());
    assert_eq!(ctrl.snapshot().target, PlaybackTarget::Local);
    assert_eq!(ctrl.queue().upcoming[0].name, "two");
    drop(ctrl);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn consecutive_spotify_entries_keep_soloist_until_local_resumes() {
    let (ctrl, _, dir) = local_controller("bridge");
    let spotify = |uri: &str| TrackRef {
        uri: uri.to_owned(),
        ..Default::default()
    };
    let a = spotify("spotify:track:a");
    let b = spotify("spotify:track:b");
    *ctrl.local_queue.lock() = (
        vec![
            local_file("first"),
            a.clone(),
            b.clone(),
            local_file("last"),
        ],
        1,
    );
    ctrl.apply_soloist_event(&soloist_playing(&a.uri));
    *ctrl.local_list_bridge.lock() = Some(a.uri);
    ctrl.extend_local_list_bridge(&b.uri);
    ctrl.apply_soloist_event(&soloist_playing(&b.uri));
    assert!(ctrl.is_inside_local_list());
    assert!(!ctrl.left_soloist_after_step());
    ctrl.local_queue.lock().1 = 2;
    ctrl.continue_local_list().await.unwrap();
    assert!(ctrl.left_soloist_after_step());
    assert_eq!(ctrl.snapshot().current_track.unwrap().name, "last");
    drop(ctrl);
    let _ = std::fs::remove_dir_all(dir);
}
