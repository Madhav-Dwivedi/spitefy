use std::sync::Arc;

use parking_lot::Mutex;
use spite_api::{SpotifyApiClient, SpotifyAuth, Track as ApiTrack};
use spite_audio::{LocalAudioState, LocalPlaybackStatus};
use spite_soloist::{
    RepeatMode, SoloistConfig, SoloistEntity, SoloistEvent, SoloistManager, SoloistSnapshot,
    SoloistState, SoloistStatus,
};
use spite_store::Store;

use super::{
    BoxFuture, LocalPlaybackBackend, PlaybackController, RouteTarget, choose_route,
};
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
    ctrl.apply_soloist_event(&SoloistEvent::QueueChanged {
        upcoming: ten_next,
    });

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

struct MockLocalBackend {
    played: Mutex<Vec<String>>,
    stopped: Mutex<usize>,
}

impl LocalPlaybackBackend for MockLocalBackend {
    fn play_local(&self, uri_or_path: &str) -> BoxFuture<'_, Result<(), String>> {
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
    fn set_volume(&self, _volume: u8) -> BoxFuture<'_, Result<(), String>> {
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
    let mock = Arc::new(MockLocalBackend {
        played: Mutex::new(Vec::new()),
        stopped: Mutex::new(0),
    });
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
