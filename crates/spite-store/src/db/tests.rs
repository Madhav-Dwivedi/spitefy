use super::*;

#[test]
fn migrations_are_idempotent_on_reopen() {
    let dir = std::env::temp_dir().join(format!("spite_store_mig_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let db_path = dir.join("test.db");

    {
        let store = Store::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        store
            .set_api_cache("k1", Some("\"e1\""), "{\"ok\":true}", 60)
            .unwrap();
    }
    {
        let reopened = Store::open(&db_path).unwrap();
        assert_eq!(reopened.schema_version().unwrap(), SCHEMA_VERSION);
        let cached = reopened.get_api_cache("k1").unwrap().unwrap();
        assert_eq!(cached.etag.as_deref(), Some("\"e1\""));
        assert!(cached.is_fresh);

        reopened
            .replace_local_tracks(&[LocalTrackRow {
                path: "D:/Music/test.flac".into(),
                mtime_secs: 1_700_000_000,
                size_bytes: 12_345_678,
                track_json: "{\"name\":\"Test\"}".into(),
            }])
            .unwrap();
        let loaded = reopened.load_local_tracks().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].path, "D:/Music/test.flac");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn api_cache_ttl_and_playlists_and_history_work() {
    let store = Store::open_in_memory().unwrap();

    store
        .set_api_cache_at("home:top", None, "[1,2]", 1_000, 60)
        .unwrap();
    assert!(
        store
            .get_api_cache_at("home:top", 1_030)
            .unwrap()
            .unwrap()
            .is_fresh
    );
    assert!(
        !store
            .get_api_cache_at("home:top", 1_061)
            .unwrap()
            .unwrap()
            .is_fresh
    );

    store
        .replace_playlist_snapshot(
            "pl1",
            "snap_1",
            r#"{"name":"Mix"}"#,
            &[
                r#"{"uri":"spotify:track:1"}"#.into(),
                r#"{"uri":"spotify:track:2"}"#.into(),
            ],
        )
        .unwrap();
    assert_eq!(
        store
            .get_playlist_snapshot("pl1")
            .unwrap()
            .unwrap()
            .snapshot_id,
        "snap_1"
    );
    assert_eq!(store.get_playlist_tracks("pl1").unwrap().len(), 2);

    store
        .record_play_at("spotify:track:a", r#"{"name":"A"}"#, None, 100)
        .unwrap();
    store
        .record_play_at("spotify:track:b", r#"{"name":"B"}"#, None, 200)
        .unwrap();
    let hist = store.recent_history(10).unwrap();
    assert_eq!(hist.len(), 2);
    assert_eq!(hist[0].uri, "spotify:track:b");
    assert_eq!(hist[1].uri, "spotify:track:a");

    store
        .record_play_at("spotify:track:c", r#"{"name":"C"}"#, None, 300)
        .unwrap();
    let removed = store.prune_play_history(2).unwrap();
    assert_eq!(removed, 1);
    let pruned = store.recent_history(10).unwrap();
    assert_eq!(pruned.len(), 2);
    assert_eq!(pruned[0].uri, "spotify:track:c");
    assert_eq!(pruned[1].uri, "spotify:track:b");
}

#[test]
fn discovery_positive_and_negative_mappings_and_releases_sort() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_artist_releases(
            "art1",
            &[
                ("alb1", "2026-01-10", r#"{"name":"Older"}"#),
                ("alb2", "2026-11-05", r#"{"name":"Newest"}"#),
            ],
        )
        .unwrap();
    let rows = store.latest_artist_releases(10).unwrap();
    assert_eq!(rows[0].album_id, "alb2");
    assert_eq!(rows[1].album_id, "alb1");

    store
        .set_discovery_mapping("artist:unknown", None, None)
        .unwrap();
    let neg = store
        .get_discovery_mapping("artist:unknown", 3600)
        .unwrap()
        .unwrap();
    assert!(neg.spotify_uri.is_none());
}

#[test]
fn blocklist_crud_and_playlist_track_sample_work() {
    let store = Store::open_in_memory().unwrap();
    store
        .add_blocklist_entry("artist", "Linkin Park", "Linkin Park")
        .unwrap();
    store
        .add_blocklist_entry("track", "spotify:track:999", "Skipped Track â€” Artist")
        .unwrap();

    let entries = store.list_blocklist().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(store.stats().unwrap().blocklist_entries, 2);

    // Artist keys are normalized to lowercase when removing too.
    assert!(
        store
            .remove_blocklist_entry("artist", "  LINKIN PARK  ")
            .unwrap()
    );
    assert_eq!(store.list_blocklist().unwrap().len(), 1);
    assert_eq!(store.clear_blocklist().unwrap(), 1);
    assert!(store.list_blocklist().unwrap().is_empty());

    store
        .replace_playlist_snapshot(
            "pl1",
            "s1",
            "{}",
            &[
                r#"{"uri":"spotify:track:1"}"#.into(),
                r#"{"uri":"spotify:track:1"}"#.into(),
                r#"{"uri":"spotify:track:2"}"#.into(),
            ],
        )
        .unwrap();
    let sample = store.cached_playlist_tracks_sample(10).unwrap();
    assert_eq!(sample.len(), 2);
}

#[test]
fn etag_clears_context_backfills_and_cache_purges_discovery() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_api_cache_at("k", Some("\"v1\""), "{}", 1000, 60)
        .unwrap();
    store.set_api_cache_at("k", None, "{}", 1010, 60).unwrap();
    assert_eq!(store.get_api_cache("k").unwrap().unwrap().etag, None);

    store
        .record_play_at("spotify:track:x", r#"{"name":"X"}"#, None, 500)
        .unwrap();
    store
        .record_play_at(
            "spotify:track:x",
            r#"{"name":"X"}"#,
            Some("spotify:playlist:ctx1"),
            510,
        )
        .unwrap();
    let hist = store.recent_history(5).unwrap();
    assert_eq!(hist.len(), 1);
    assert_eq!(
        hist[0].context_uri.as_deref(),
        Some("spotify:playlist:ctx1")
    );

    // Backdated negative & positive mappings purge when stale.
    {
        let conn = store.conn.lock();
        conn.execute(
            "INSERT INTO discovery_uri_map (lookup_key, spotify_uri, payload_json, resolved_at)
                 VALUES ('neg_old', NULL, NULL, 100), ('pos_old', 'spotify:track:1', '{}', 100)",
            [],
        )
        .unwrap();
    }
    let purged = store.purge_expired_cache().unwrap();
    assert!(purged >= 2);
}

#[test]
fn playlist_folders_crud_and_spotify_json_import_work() {
    let store = Store::open_in_memory().unwrap();
    let rock = store.create_playlist_folder("Rock").unwrap();
    assert_eq!(rock.name, "Rock");
    store
        .move_playlist_to_folder("pl1", Some(&rock.id))
        .unwrap();
    store
        .move_playlist_to_folder("spotify:playlist:pl2", Some(&rock.id))
        .unwrap();
    assert!(store.set_playlist_folder_collapsed(&rock.id, true).unwrap());
    assert!(store.rename_playlist_folder(&rock.id, "Alt Rock").unwrap());

    let folders = store.list_playlist_folders().unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name, "Alt Rock");
    assert!(folders[0].collapsed);
    assert_eq!(folders[0].playlist_ids, vec!["pl1", "pl2"]);

    let exported = store.export_playlist_folders_json().unwrap();
    assert!(store.delete_playlist_folder(&rock.id).unwrap());
    assert!(store.list_playlist_folders().unwrap().is_empty());

    let imported = store.import_playlist_folders_json(&exported).unwrap();
    assert_eq!(imported, 1);
    let reloaded = store.list_playlist_folders().unwrap();
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded[0].playlist_ids, vec!["pl1", "pl2"]);

    let spotify_tree = r#"{
            "type": "folder",
            "name": "Workout",
            "children": [
                { "type": "playlist", "uri": "spotify:playlist:w1" },
                { "type": "playlist", "uri": "spotify:playlist:w2" }
            ]
        }"#;
    let tree_count = store.import_playlist_folders_json(spotify_tree).unwrap();
    assert_eq!(tree_count, 1);
    let all = store.list_playlist_folders().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].name, "Workout");
    assert_eq!(all[1].playlist_ids, vec!["w1", "w2"]);

    store.move_playlist_to_folder("w1", None).unwrap();
    let after_unassign = store.list_playlist_folders().unwrap();
    assert_eq!(after_unassign[1].playlist_ids, vec!["w2"]);
}

#[test]
fn importing_a_renamed_folder_keeps_the_existing_one() {
    let store = Store::open_in_memory().unwrap();
    let folder = store.create_playlist_folder("Rock").unwrap();
    store
        .move_playlist_to_folder("pl1", Some(&folder.id))
        .unwrap();
    let exported = store.export_playlist_folders_json().unwrap();
    store
        .rename_playlist_folder(&folder.id, "Alt Rock")
        .unwrap();
    store
        .move_playlist_to_folder("pl2", Some(&folder.id))
        .unwrap();

    store.import_playlist_folders_json(&exported).unwrap();

    let folders = store.list_playlist_folders().unwrap();
    let find = |name: &str| folders.iter().find(|f| f.name == name).unwrap();
    assert_eq!(folders.len(), 2);
    assert!(find("Alt Rock").playlist_ids.contains(&"pl2".to_owned()));
    assert_ne!(find("Alt Rock").id, find("Rock").id);
}

#[test]
fn spotify_history_skips_local_files() {
    let store = Store::open_in_memory().unwrap();
    store
        .record_play_at("spotify:track:a", r#"{"name":"A"}"#, None, 100)
        .unwrap();
    store
        .record_play_at("local:file:C:/b.mp3", r#"{"name":"B"}"#, None, 200)
        .unwrap();

    assert_eq!(store.recent_history(10).unwrap().len(), 2);
    let spotify = store.recent_spotify_history(1).unwrap();
    assert_eq!(spotify.len(), 1);
    assert_eq!(spotify[0].uri, "spotify:track:a");
    assert_eq!(
        store
            .cached_track_json("local:file:C:/b.mp3")
            .unwrap()
            .as_deref(),
        Some(r#"{"name":"B"}"#)
    );
    assert!(
        store
            .cached_track_json("spotify:track:z")
            .unwrap()
            .is_none()
    );
}

#[test]
fn signing_out_clears_only_account_data() {
    let store = Store::open_in_memory().unwrap();
    for key in [
        "spotify:top_tracks:short_term",
        "spite:made_for_you:v1:1",
        "lb:fresh_releases:7",
    ] {
        store.set_api_cache(key, None, "[]", 3600).unwrap();
    }

    store.clear_account_cache().unwrap();

    assert!(
        store
            .get_api_cache("spotify:top_tracks:short_term")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_api_cache("spite:made_for_you:v1:1")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_api_cache("lb:fresh_releases:7")
            .unwrap()
            .is_some()
    );
}

#[test]
fn audio_features_feedback_and_dedup_history_roundtrip() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);

    let af = AudioFeaturesRow {
        track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        bpm: Some(113.4),
        energy: Some(0.91),
        danceability: Some(0.72),
        valence: Some(0.96),
        acousticness: Some(0.02),
        instrumentalness: Some(0.0),
        speechiness: Some(0.04),
        liveness: Some(0.15),
        loudness: Some(-6.2),
        key_pc: Some(8),
        mode: Some(1),
        source: "reccobeats".to_owned(),
        fetched_at: 1_700_000_000,
    };
    store
        .upsert_audio_features_batch(std::slice::from_ref(&af))
        .unwrap();
    let fetched = store
        .get_audio_features_batch(&[af.track_id.clone(), "missing".to_owned()])
        .unwrap();
    assert_eq!(fetched.len(), 1);
    let got = &fetched[&af.track_id];
    assert!(got.has_real_features());
    assert_eq!(got.key_pc, Some(8));
    assert!((got.bpm.unwrap() - 113.4).abs() < 0.01);

    store
        .record_track_completion("spotify:track:a", 1000)
        .unwrap();
    store
        .record_track_completion("spotify:track:a", 2000)
        .unwrap();
    store.record_track_skip("spotify:track:a", 2500).unwrap();
    store.record_track_skip("spotify:track:b", 3000).unwrap();

    let fb = store.list_track_feedback().unwrap();
    assert_eq!(fb["spotify:track:a"].completed_plays, 2);
    assert_eq!(fb["spotify:track:a"].skip_count, 1);
    assert_eq!(fb["spotify:track:a"].last_played_at, 2000);
    assert_eq!(
        store.recent_skipped_uris(5).unwrap(),
        vec!["spotify:track:b".to_owned(), "spotify:track:a".to_owned()]
    );

    let batch = vec![
        ("spotify:track:a".to_owned(), "{}".to_owned(), None, 500),
        ("spotify:track:b".to_owned(), "{}".to_owned(), None, 600),
    ];
    assert_eq!(store.insert_history_batch_dedup(&batch).unwrap(), (2, 0));
    assert_eq!(store.insert_history_batch_dedup(&batch).unwrap(), (0, 2));
}
#[test]
fn imported_skips_are_unique_in_any_order_and_feedback_is_atomic() {
    let store = Store::open_in_memory().unwrap();
    for (times, expected) in [(vec![200], 1), (vec![100, 100], 1), (vec![100, 200], 0)] {
        let skips = std::collections::HashMap::from([("test".to_owned(), times)]);
        assert_eq!(store.import_history(&[], &skips).unwrap().2, expected);
    }
    assert_eq!(store.list_track_feedback().unwrap()["test"].skip_count, 2);
    store.conn.lock().execute_batch("CREATE TRIGGER fail_feedback BEFORE INSERT ON track_feedback BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
    assert!(
        store
            .import_history(
                &[("new".into(), "{}".into(), None, 300)],
                &Default::default()
            )
            .is_err()
    );
    assert_eq!(store.stats().unwrap().play_history_rows, 0);
}

#[test]
fn upgrade_from_v8_retains_playlist_membership_history_and_skip_counts() {
    let dir = std::env::temp_dir().join(format!(
        "spite_upgrade_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let db = dir.join("spite_v2.db");
    let uri = "spotify:track:one";
    {
        let store = Store::open(&db).unwrap();
        let folder = store.create_playlist_folder("Road trip").unwrap();
        store
            .move_playlist_to_folder("pl1", Some(&folder.id))
            .unwrap();
        store
            .record_play_at(uri, "{}", Some("spotify:playlist:pl1"), 123)
            .unwrap();
        store.record_track_skip(uri, 456).unwrap();
        // Recreate the v8 on-disk layout in this disposable fixture.
        store
            .conn
            .lock()
            .execute_batch(
                "DROP TABLE imported_skips;
             ALTER TABLE play_history DROP COLUMN listened_ms;
             PRAGMA user_version=8;",
            )
            .unwrap();
    }
    for _ in 0..2 {
        let upgraded = Store::open(&db).unwrap();
        assert_eq!(upgraded.schema_version().unwrap(), SCHEMA_VERSION);
        let folders = upgraded.list_playlist_folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].name, "Road trip");
        assert_eq!(folders[0].playlist_ids, ["pl1"]);
        let history = upgraded.recent_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].context_uri.as_deref(),
            Some("spotify:playlist:pl1")
        );
        assert_eq!(history[0].listened_ms, None);
        let skips = std::collections::HashMap::from([(uri.to_owned(), vec![456])]);
        assert_eq!(upgraded.import_history(&[], &skips).unwrap().2, 0);
        assert_eq!(upgraded.list_track_feedback().unwrap()[uri].skip_count, 1);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn v10_schema_dedups_recent_spotify_and_upserts_playlist_pages() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);

    store
        .record_play_at("spotify:track:real", "{}", None, 100)
        .unwrap();
    store
        .record_play_at("spotify:imported:artist:title", "{}", None, 200)
        .unwrap();
    let sp = store.recent_spotify_history(10).unwrap();
    assert_eq!(sp.len(), 1);
    assert_eq!(sp[0].uri, "spotify:track:real");

    store
        .replace_playlist_snapshot("pl_paged", "s1", "{}", &["t0".into(), "t1".into()])
        .unwrap();
    store
        .upsert_playlist_tracks_page("pl_paged", 2, &["t2".into(), "t3".into()])
        .unwrap();
    assert_eq!(
        store.get_playlist_tracks("pl_paged").unwrap(),
        vec!["t0", "t1", "t2", "t3"]
    );

    let (ins, dup, _) = store
        .import_history_with_listened(
            &[
                (
                    "spotify:track:x".into(),
                    "{}".into(),
                    None,
                    500,
                    Some(42_000),
                ),
                (
                    "spotify:track:x".into(),
                    "{}".into(),
                    None,
                    500,
                    Some(99_000),
                ),
            ],
            &Default::default(),
        )
        .unwrap();
    assert_eq!((ins, dup), (1, 1));
    let row = store
        .recent_history(10)
        .unwrap()
        .into_iter()
        .find(|r| r.uri == "spotify:track:x")
        .unwrap();
    assert_eq!(row.listened_ms, Some(42_000));
}
