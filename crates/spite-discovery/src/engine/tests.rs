use std::collections::BTreeMap;

use spite_api::{Artist, Image, SimpleAlbum, SimpleArtist, SpotifyApiClient, SpotifyAuth, Track};
use spite_store::Store;

use super::mixes::{
    cluster_top_artists, daylist_flavor, finalize_mix_tracks, time_bucket_for_hour,
    title_case_phrase,
};
use super::radio::{interleave_candidates, upsert_similar_artist};
use super::releases::merge_and_sort_releases;
use super::resolver::{
    album_matches_query, now_epoch_secs, sanitize_search_term, track_matches_query,
};
use super::{
    BlocklistFilter, DiscoveryEngine, DiscoveryPopularity, EMPTY_ARTIST_RELEASE_SENTINEL_ID,
    MadeForYouKind, RadioOptions, RadioSeed, RadioSource, TasteProfile,
};
use crate::listenbrainz::{FreshRelease, LbRadioTrack, SimilarArtist};

#[test]
fn merges_deduplicates_and_sorts_releases_newest_first() {
    let albums = vec![
        SimpleAlbum {
            id: "a1".into(),
            name: "Old".into(),
            release_date: "2024-05-01".into(),
            ..SimpleAlbum::default()
        },
        SimpleAlbum {
            id: "a2".into(),
            name: "New".into(),
            release_date: "2026-12-01".into(),
            ..SimpleAlbum::default()
        },
        SimpleAlbum {
            id: "a2".into(),
            name: "New Duplicate".into(),
            release_date: "2026-12-01".into(),
            ..SimpleAlbum::default()
        },
    ];
    let out = merge_and_sort_releases(albums, 10);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].id, "a2");
    assert_eq!(out[1].id, "a1");
}

#[tokio::test]
async fn resolve_track_uses_sqlite_cache_before_network() {
    let store = Store::open_in_memory().unwrap();
    let cached_track = Track {
        id: "t1".into(),
        uri: "spotify:track:t1".into(),
        name: "Teardrop".into(),
        duration_ms: 330_000,
        ..Track::default()
    };
    store
        .set_discovery_mapping(
            "track:massive attack::teardrop",
            Some("spotify:track:t1"),
            Some(&serde_json::to_string(&cached_track).unwrap()),
        )
        .unwrap();

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    let resolved = engine
        .resolve_track("Massive Attack", "Teardrop", false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resolved.uri, "spotify:track:t1");
    assert_eq!(resolved.name, "Teardrop");
}

#[tokio::test]
async fn cached_home_mix_works_offline_and_filters_blocklist() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_api_cache(
            "lb:mbid:massive attack",
            None,
            &serde_json::to_string(&Some("mbid-ma".to_owned())).unwrap(),
            3600,
        )
        .unwrap();
    let sim = vec![
        SimilarArtist {
            mbid: "mbid-p".into(),
            name: "Portishead".into(),
            total_listen_count: 90_000,
        },
        SimilarArtist {
            mbid: "mbid-b".into(),
            name: "Blocked Artist".into(),
            total_listen_count: 80_000,
        },
    ];
    let radio = vec![
        LbRadioTrack {
            recording_mbid: "r1".into(),
            recording_name: "Glory Box".into(),
            similar_artist_mbid: "mbid-p".into(),
            similar_artist_name: "Portishead".into(),
            total_listen_count: 90_000,
        },
        LbRadioTrack {
            recording_mbid: "r2".into(),
            recording_name: "Skipped Song".into(),
            similar_artist_mbid: "mbid-b".into(),
            similar_artist_name: "Blocked Artist".into(),
            total_listen_count: 80_000,
        },
    ];
    store
        .set_api_cache(
            "lb:radio:mbid-ma:medium:0:100",
            None,
            &serde_json::to_string(&(sim, radio)).unwrap(),
            3600,
        )
        .unwrap();

    let glory = Track {
        id: "gb1".into(),
        uri: "spotify:track:gb1".into(),
        name: "Glory Box".into(),
        artists: vec![SimpleArtist {
            id: "artp".into(),
            uri: "spotify:artist:artp".into(),
            name: "Portishead".into(),
        }],
        ..Track::default()
    };
    let blocked = Track {
        id: "bl1".into(),
        uri: "spotify:track:bl1".into(),
        name: "Skipped Song".into(),
        artists: vec![SimpleArtist {
            id: "artb".into(),
            uri: "spotify:artist:artb".into(),
            name: "Blocked Artist".into(),
        }],
        ..Track::default()
    };
    store
        .set_discovery_mapping(
            "track:portishead::glory box",
            Some("spotify:track:gb1"),
            Some(&serde_json::to_string(&glory).unwrap()),
        )
        .unwrap();
    store
        .set_discovery_mapping(
            "track:blocked artist::skipped song",
            Some("spotify:track:bl1"),
            Some(&serde_json::to_string(&blocked).unwrap()),
        )
        .unwrap();
    store
        .add_blocklist_entry("artist", "Blocked Artist", "Blocked Artist")
        .unwrap();

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    let mix = engine
        .cached_home_mix("Massive Attack", DiscoveryPopularity::Balanced, 10, None)
        .await
        .unwrap();
    assert_eq!(mix.source, RadioSource::Cached);
    assert_eq!(mix.tracks.len(), 1);
    assert_eq!(mix.tracks[0].uri, "spotify:track:gb1");
    assert_eq!(mix.similar_artists.len(), 1);
}

#[tokio::test]
async fn local_fallback_hydrates_trackref_and_filters_blocklist() {
    let store = Store::open_in_memory().unwrap();
    let tr1 = r#"{"id":"h1","uri":"spotify:track:h1","name":"Keep Track","artists":["Artist One"],"artist_ids":["a1"],"album_id":"al1","album_name":"Alb","cover_url":"","duration_ms":180000,"explicit":false,"source":"Spotify"}"#;
    let tr2 = r#"{"id":"h2","uri":"spotify:track:h2","name":"Blocked Track","artists":["Artist Two"],"artist_ids":["a2"],"album_id":"al2","album_name":"Alb2","cover_url":"","duration_ms":190000,"explicit":false,"source":"Spotify"}"#;
    store
        .record_play_at("spotify:track:h1", tr1, None, 100)
        .unwrap();
    store
        .record_play_at("spotify:track:h2", tr2, None, 200)
        .unwrap();
    store
        .add_blocklist_entry("track", "spotify:track:h2", "Blocked Track")
        .unwrap();

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    let mix = engine
        .build_radio(RadioOptions {
            seed: RadioSeed::Artist {
                name: "Unrelated Offline Artist".into(),
            },
            popularity: DiscoveryPopularity::Balanced,
            limit: 5,
            exclude_uris: Vec::new(),
            lastfm_api_key: None,
            max_spotify_searches: 0,
            allow_network_resolve: false,
            include_seed_track: false,
        })
        .await
        .unwrap();
    assert_eq!(mix.source, RadioSource::LocalFallback);
    assert_eq!(mix.tracks.len(), 1);
    assert_eq!(mix.tracks[0].uri, "spotify:track:h1");
    assert_eq!(mix.tracks[0].artists[0].name, "Artist One");
}

#[tokio::test]
async fn song_radio_includes_seed_track_first_when_enabled_and_excludes_for_autoplay() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_api_cache(
            "lb:mbid:twenty one pilots",
            None,
            &serde_json::to_string(&Some("mbid-top".to_owned())).unwrap(),
            3600,
        )
        .unwrap();

    let sim = vec![SimilarArtist {
        mbid: "mbid-gd".into(),
        name: "Green Day".into(),
        total_listen_count: 90_000,
    }];
    let radio = vec![LbRadioTrack {
        recording_mbid: "r1".into(),
        recording_name: "Boulevard of Broken Dreams".into(),
        similar_artist_mbid: "mbid-gd".into(),
        similar_artist_name: "Green Day".into(),
        total_listen_count: 85_000,
    }];
    store
        .set_api_cache(
            "lb:radio:mbid-top:medium:0:100",
            None,
            &serde_json::to_string(&(sim, radio)).unwrap(),
            3600,
        )
        .unwrap();

    let seed_track = Track {
        id: "seed1".into(),
        uri: "spotify:track:seed1".into(),
        name: "Redecorate".into(),
        artists: vec![SimpleArtist {
            id: "top".into(),
            uri: "spotify:artist:top".into(),
            name: "Twenty One Pilots".into(),
        }],
        ..Track::default()
    };
    let extra_seed_artist = Track {
        id: "top2".into(),
        uri: "spotify:track:top2".into(),
        name: "Car Radio".into(),
        artists: vec![SimpleArtist {
            id: "top".into(),
            uri: "spotify:artist:top".into(),
            name: "Twenty One Pilots".into(),
        }],
        ..Track::default()
    };
    let sim_track = Track {
        id: "gd1".into(),
        uri: "spotify:track:gd1".into(),
        name: "Boulevard of Broken Dreams".into(),
        artists: vec![SimpleArtist {
            id: "gd".into(),
            uri: "spotify:artist:gd".into(),
            name: "Green Day".into(),
        }],
        ..Track::default()
    };
    store
        .set_discovery_mapping(
            "track:twenty one pilots::redecorate",
            Some("spotify:track:seed1"),
            Some(&serde_json::to_string(&seed_track).unwrap()),
        )
        .unwrap();
    store
        .set_discovery_mapping(
            "track:green day::boulevard of broken dreams",
            Some("spotify:track:gd1"),
            Some(&serde_json::to_string(&sim_track).unwrap()),
        )
        .unwrap();
    store
        .record_play_at(
            "spotify:track:top2",
            &serde_json::to_string(&extra_seed_artist).unwrap(),
            None,
            1_700_000_000,
        )
        .unwrap();

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    // Interactive Song Radio: seed song at #1 + similar track + seed-artist cut woven in.
    let interactive = engine
        .build_radio(RadioOptions {
            seed: RadioSeed::Track {
                name: "Redecorate".into(),
                artist: "Twenty One Pilots".into(),
            },
            popularity: DiscoveryPopularity::Balanced,
            limit: 10,
            exclude_uris: Vec::new(),
            lastfm_api_key: None,
            max_spotify_searches: 0,
            allow_network_resolve: true,
            include_seed_track: true,
        })
        .await
        .unwrap();
    assert_eq!(interactive.tracks[0].uri, "spotify:track:seed1");
    assert!(
        interactive
            .tracks
            .iter()
            .any(|t| t.uri == "spotify:track:gd1")
    );
    assert!(
        interactive
            .tracks
            .iter()
            .any(|t| t.uri == "spotify:track:top2")
    );

    // Autoplay mode: seed song excluded when include_seed_track = false & in exclude_uris.
    let autoplay = engine
        .build_radio(RadioOptions {
            seed: RadioSeed::Track {
                name: "Redecorate".into(),
                artist: "Twenty One Pilots".into(),
            },
            popularity: DiscoveryPopularity::Balanced,
            limit: 10,
            exclude_uris: vec!["spotify:track:seed1".into()],
            lastfm_api_key: None,
            max_spotify_searches: 0,
            allow_network_resolve: true,
            include_seed_track: false,
        })
        .await
        .unwrap();
    assert!(
        !autoplay
            .tracks
            .iter()
            .any(|t| t.uri == "spotify:track:seed1")
    );
    assert!(autoplay.tracks.iter().any(|t| t.uri == "spotify:track:gd1"));
}

#[test]
fn resolver_sanitizes_quotes_and_rejects_unrelated_search_hits() {
    assert_eq!(
        sanitize_search_term(r#"  "Burden"   of Being  "#),
        "Burden of Being"
    );

    let right_track = Track {
        id: "1".into(),
        uri: "spotify:track:1".into(),
        name: "Let It Happen (Soulwax Remix)".into(),
        artists: vec![SimpleArtist {
            id: "a1".into(),
            uri: "spotify:artist:a1".into(),
            name: "Tame Impala".into(),
        }],
        ..Track::default()
    };
    let wrong_track = Track {
        id: "2".into(),
        uri: "spotify:track:2".into(),
        name: "Totally Different".into(),
        artists: vec![SimpleArtist {
            id: "a2".into(),
            uri: "spotify:artist:a2".into(),
            name: "Random Band".into(),
        }],
        ..Track::default()
    };
    assert!(track_matches_query(
        "Tame Impala",
        "Let It Happen",
        &right_track
    ));
    assert!(!track_matches_query(
        "Tame Impala",
        "Let It Happen",
        &wrong_track
    ));

    let right_album = SimpleAlbum {
        id: "al1".into(),
        uri: "spotify:album:al1".into(),
        name: "Currents (Collector's Edition)".into(),
        artists: vec![SimpleArtist {
            id: "a1".into(),
            uri: "spotify:artist:a1".into(),
            name: "Tame Impala".into(),
        }],
        ..SimpleAlbum::default()
    };
    assert!(album_matches_query("Tame Impala", "Currents", &right_album));
    assert!(!album_matches_query(
        "Linkin Park",
        "Currents",
        &right_album
    ));
}

#[test]
fn empty_sentinel_rows_do_not_break_release_filtering() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_artist_releases("art_empty", &[(EMPTY_ARTIST_RELEASE_SENTINEL_ID, "", "{}")])
        .unwrap();
    assert!(!store.artist_releases_stale("art_empty", 3600).unwrap());
    let rows = store.latest_artist_releases(10).unwrap();
    let albums: Vec<SimpleAlbum> = rows
        .into_iter()
        .filter(|r| r.album_id != EMPTY_ARTIST_RELEASE_SENTINEL_ID)
        .filter_map(|r| serde_json::from_str::<SimpleAlbum>(&r.album_json).ok())
        .collect();
    assert!(albums.is_empty());
}

#[tokio::test]
async fn personalized_fresh_releases_filters_to_spotify_playable_taste_matches() {
    let store = Store::open_in_memory().unwrap();
    let lb_global = vec![
        FreshRelease {
            release_name: "Unrelated K-Pop Single".into(),
            artist_credit_name: "Random Unknown Artist".into(),
            release_date: "2026-12-16".into(),
            release_mbid: "rel-unrelated".into(),
            ..FreshRelease::default()
        },
        FreshRelease {
            release_name: "From Zero (Deluxe)".into(),
            artist_credit_name: "Linkin Park".into(),
            release_date: "2026-12-15".into(),
            release_mbid: "rel-lp".into(),
            ..FreshRelease::default()
        },
    ];
    store
        .set_api_cache(
            "lb:fresh_releases:14",
            None,
            &serde_json::to_string(&lb_global).unwrap(),
            3600,
        )
        .unwrap();
    let lp_album = SimpleAlbum {
        id: "lp1".into(),
        uri: "spotify:album:lp1".into(),
        name: "From Zero (Deluxe)".into(),
        release_date: "2026-12-15".into(),
        artists: vec![SimpleArtist {
            id: "lp".into(),
            uri: "spotify:artist:lp".into(),
            name: "Linkin Park".into(),
        }],
        ..SimpleAlbum::default()
    };
    store
        .set_discovery_mapping(
            "album:linkin park::from zero (deluxe)",
            Some("spotify:album:lp1"),
            Some(&serde_json::to_string(&lp_album).unwrap()),
        )
        .unwrap();

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    let res = engine
        .personalized_fresh_releases(14, 10, None, &["Linkin Park".to_owned()])
        .await
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].release.artist_credit_name, "Linkin Park");
    assert_eq!(
        res[0].spotify_album.as_ref().map(|a| a.uri.as_str()),
        Some("spotify:album:lp1")
    );
}

#[tokio::test]
async fn made_for_you_generates_daylist_daily_mixes_on_repeat_and_repeat_rewind_offline() {
    let store = Store::open_in_memory().unwrap();
    let mk_track = |id: &str, name: &str, artist: &str| Track {
        id: id.into(),
        uri: format!("spotify:track:{id}"),
        name: name.into(),
        artists: vec![SimpleArtist {
            id: artist.to_lowercase(),
            uri: format!("spotify:artist:{}", artist.to_lowercase()),
            name: artist.into(),
        }],
        album: SimpleAlbum {
            id: format!("alb_{id}"),
            uri: format!("spotify:album:alb_{id}"),
            name: format!("Album {id}"),
            images: vec![Image {
                url: format!("https://example.com/{id}.jpg"),
                width: None,
                height: None,
            }],
            ..SimpleAlbum::default()
        },
        ..Track::default()
    };

    let t1 = mk_track("t1", "Bandito", "Twenty One Pilots");
    let t2 = mk_track("t2", "Faint", "Linkin Park");
    let t3 = mk_track("t3", "Let It Happen", "Tame Impala");
    let t4 = mk_track("t4", "In The End", "Linkin Park");

    let now = now_epoch_secs();
    // Record plays in the evening window (19:00 UTC when offset=0)
    let evening_ts = (now / 86_400) * 86_400 + 19 * 3600;
    store
        .record_play_at(
            &t1.uri,
            &serde_json::to_string(&t1).unwrap(),
            None,
            evening_ts,
        )
        .unwrap();
    store
        .record_play_at(
            &t1.uri,
            &serde_json::to_string(&t1).unwrap(),
            None,
            evening_ts + 120,
        )
        .unwrap();

    let profile = TasteProfile {
        short_term_tracks: vec![t1.clone(), t2.clone()],
        long_term_tracks: vec![t4.clone(), t3.clone()],
        top_artists: vec![
            Artist {
                id: "a1".into(),
                uri: "spotify:artist:a1".into(),
                name: "Twenty One Pilots".into(),
                genres: vec!["alternative rock".into()],
                ..Artist::default()
            },
            Artist {
                id: "a2".into(),
                uri: "spotify:artist:a2".into(),
                name: "Tame Impala".into(),
                genres: vec!["psychedelic pop".into()],
                ..Artist::default()
            },
        ],
        recently_played: vec![t1.clone()],
        saved_tracks: vec![t3.clone(), t4.clone()],
        local_hour: 19,
        utc_offset_secs: 0,
        recency_window: crate::taste::RecencyWindow::Current,
    };

    let auth = SpotifyAuth::new("0123456789abcdef0123456789abcdef");
    let api = SpotifyApiClient::new(auth);
    let engine = DiscoveryEngine::new(api, store);

    let mixes = engine
        .build_made_for_you_mixes(&profile, None, None, false, true)
        .await
        .unwrap();
    assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::Daylist));
    assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::DailyMix));
    assert!(mixes.iter().any(|m| m.kind == MadeForYouKind::OnRepeat));
    let rewind = mixes
        .iter()
        .find(|m| m.kind == MadeForYouKind::RepeatRewind)
        .unwrap();
    assert!(!rewind.tracks.iter().any(|t| t.uri == "spotify:track:t1"));
    assert!(rewind.tracks.iter().any(|t| t.uri == "spotify:track:t4"));
}

#[test]
fn time_bucket_for_hour_covers_all_24_hours() {
    for hour in 0..24_u8 {
        let (key, _, _, _) = time_bucket_for_hour(hour);
        let expected = match hour {
            5..12 => "morning",
            12..17 => "afternoon",
            17..22 => "evening",
            _ => "late_night",
        };
        assert_eq!(key, expected, "hour={hour}");
    }
}

#[test]
fn finalize_mix_tracks_dedupes_filters_blocklist_and_caps_covers() {
    let mk = |id: &str, name: &str, artist: &str, cover: &str| Track {
        id: id.into(),
        uri: format!("spotify:track:{id}"),
        name: name.into(),
        artists: vec![SimpleArtist {
            id: artist.to_lowercase(),
            uri: format!("spotify:artist:{}", artist.to_lowercase()),
            name: artist.into(),
        }],
        album: SimpleAlbum {
            images: if cover.is_empty() {
                Vec::new()
            } else {
                vec![Image {
                    url: cover.into(),
                    width: None,
                    height: None,
                }]
            },
            ..SimpleAlbum::default()
        },
        ..Track::default()
    };

    let mut bl = BlocklistFilter::default();
    bl.artists.insert("blocked artist".into());

    let pool = vec![
        mk("t1", "Song 1", "A", "https://img/1.jpg"),
        mk("t1", "Song 1 Dup", "A", "https://img/1.jpg"),
        mk("t2", "Song 2", "Blocked Artist", "https://img/bad.jpg"),
        mk("t3", "Song 3", "B", "https://img/1.jpg"),
        mk("t4", "Song 4", "C", "https://img/2.jpg"),
        mk("t5", "Song 5", "D", "https://img/3.jpg"),
        mk("t6", "Song 6", "E", "https://img/4.jpg"),
        mk("t7", "Song 7", "F", "https://img/5.jpg"),
        Track {
            uri: "spotify:episode:ep1".into(),
            name: "Podcast".into(),
            ..Track::default()
        },
    ];
    let (tracks, covers) = finalize_mix_tracks(pool, &bl, 5);
    assert_eq!(tracks.len(), 5);
    assert_eq!(
        tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t1", "t3", "t4", "t5", "t6"]
    );
    assert_eq!(
        covers,
        vec![
            "https://img/1.jpg",
            "https://img/2.jpg",
            "https://img/3.jpg",
            "https://img/4.jpg",
        ]
    );
}

#[test]
fn cluster_top_artists_groups_by_genre_and_respects_max_clusters() {
    let mk_art = |name: &str, genres: &[&str]| Artist {
        name: name.into(),
        genres: genres.iter().map(|g| (*g).to_owned()).collect(),
        ..Artist::default()
    };
    let artists = vec![
        mk_art("Alpha", &["alt rock"]),
        mk_art("Beta", &["indie rock"]),
        mk_art("Gamma", &["dream pop"]),
        mk_art("Delta", &["synth electronic"]),
        mk_art("Epsilon", &["cool jazz"]),
        mk_art("Zeta", &[]),
    ];
    let clusters = cluster_top_artists(&artists, 2);
    assert_eq!(clusters.len(), 2);
    assert_eq!(clusters[0].0.as_deref(), Some("Rock"));
    assert_eq!(clusters[0].1, vec!["Alpha", "Beta"]);
    assert_eq!(clusters[1].0.as_deref(), Some("Pop"));
    // Genre-less artist gets folded into the smallest existing cluster.
    assert_eq!(clusters[1].1, vec!["Gamma", "Zeta"]);
}

#[test]
fn daylist_flavor_and_title_case_phrase_work() {
    assert_eq!(
        title_case_phrase("  alt   rock  nights "),
        "Alt Rock Nights"
    );
    assert_eq!(title_case_phrase(""), "");

    let tracks = vec![
        Track {
            uri: "spotify:track:x".into(),
            name: "X".into(),
            artists: vec![SimpleArtist {
                name: "Band A".into(),
                ..SimpleArtist::default()
            }],
            ..Track::default()
        },
        Track {
            uri: "spotify:track:y".into(),
            name: "Y".into(),
            artists: vec![SimpleArtist {
                name: "Band B".into(),
                ..SimpleArtist::default()
            }],
            ..Track::default()
        },
    ];
    let top_artists = vec![
        Artist {
            name: "Band A".into(),
            genres: vec!["shoegaze".into(), "indie rock".into()],
            ..Artist::default()
        },
        Artist {
            name: "Band B".into(),
            genres: vec!["indie rock".into()],
            ..Artist::default()
        },
        Artist {
            name: "Other".into(),
            genres: vec!["jazz".into()],
            ..Artist::default()
        },
    ];
    assert_eq!(
        daylist_flavor(&tracks, &top_artists).as_deref(),
        Some("Indie Rock")
    );
    assert_eq!(daylist_flavor(&tracks[..1], &[]).as_deref(), Some("Band A"));
    assert_eq!(daylist_flavor(&[], &top_artists), None);
}

#[test]
fn interleave_candidates_and_upsert_similar_artist_dedupe_cleanly() {
    let interleaved = interleave_candidates(
        vec![
            ("Artist A".into(), "Track 1".into()),
            ("Artist B".into(), "Track 2".into()),
            ("   ".into(), "Skip".into()),
        ],
        vec![
            ("artist a".into(), "track 1".into()),
            ("Artist C".into(), "Track 3".into()),
        ],
    );
    assert_eq!(interleaved.len(), 3);
    assert_eq!(interleaved[0].artist, "Artist A");
    assert_eq!(interleaved[1].artist, "Artist B");
    assert_eq!(interleaved[2].artist, "Artist C");

    let mut map = BTreeMap::new();
    upsert_similar_artist(&mut map, "", "Portishead", 100);
    upsert_similar_artist(&mut map, "mbid-p", "portishead", 50);
    upsert_similar_artist(&mut map, "", "  ", 999);
    assert_eq!(map.len(), 1);
    let entry = map.get("portishead").unwrap();
    assert_eq!(entry.mbid, "mbid-p");
    assert_eq!(entry.total_listen_count, 100);
}
