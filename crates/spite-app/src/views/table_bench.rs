//! Frame-time benchmark for large track tables. Run with:
//! `cargo test -p spite-app table_bench -- --ignored --nocapture`

use std::time::{Duration, Instant};

use egui::{Color32, Rect, pos2, vec2};
use spite_api::{Paging, Playlist, PlaylistTrackItem, SimpleArtist, Track};
use spite_core::{AppState, TrackRef, TrackSource};

use crate::covers::CoverCache;
use crate::state::{LibraryTab, TrackSort, UiState};

const FRAMES: u32 = 60;

fn local_track(i: usize) -> TrackRef {
    let uri = format!("local:file:C:/Music/Album {}/{i:05} Song.flac", i / 12);
    TrackRef {
        id: uri.clone(),
        name: format!("Song number {i}"),
        artists: vec![format!("Artist {}", i % 400), "Guest".to_owned()],
        album_name: format!("Album {}", i / 12),
        duration_ms: 180_000 + (i as u32 * 7919) % 90_000,
        source: TrackSource::Local(uri.trim_start_matches("local:file:").into()),
        uri,
        ..TrackRef::default()
    }
}

fn playlist(count: usize) -> Playlist {
    let items = (0..count)
        .map(|i| PlaylistTrackItem {
            item: Some(Track {
                id: format!("t{i}"),
                uri: format!("spotify:track:t{i}"),
                name: format!("Song number {i}"),
                artists: vec![SimpleArtist {
                    name: format!("Artist {}", i % 400),
                    ..SimpleArtist::default()
                }],
                duration_ms: 200_000,
                ..Track::default()
            }),
            ..PlaylistTrackItem::default()
        })
        .collect();
    Playlist {
        id: "bench".to_owned(),
        name: "Bench".to_owned(),
        items: Some(Paging {
            items,
            total: count as u32,
            ..Paging::default()
        }),
        ..Playlist::default()
    }
}

/// Average time to build one frame of `draw`, after a few warm-up frames.
fn time_frames(mut draw: impl FnMut(&mut egui::Ui)) -> Duration {
    let ctx = egui::Context::default();
    crate::fonts::install(&ctx);
    let mut started = Instant::now();
    for frame in 0..FRAMES + 5 {
        if frame == 5 {
            started = Instant::now();
        }
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1240.0, 800.0))),
            time: Some(f64::from(frame) / 60.0),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| draw(ui));
        });
        output.textures_delta.clear();
    }
    started.elapsed() / FRAMES
}

#[test]
#[ignore = "benchmark"]
fn table_bench() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut covers = CoverCache::new(rt.handle().clone());
    let mut state = UiState::new(AppState::default(), None);
    let accent = Color32::GREEN;

    state.library_tab = LibraryTab::LocalFiles;
    state.local_loaded = true;
    #[allow(clippy::useless_conversion)]
    {
        state.local_tracks = (0..10_000).map(local_track).collect::<Vec<_>>().into();
        state.playlist_detail = Some(playlist(2_000).into());
    }
    for (label, sort) in [
        ("default", TrackSort::Default),
        ("by title", TrackSort::Title),
    ] {
        state.local_sort = sort;
        let t = time_frames(|ui| {
            super::library::draw(ui, &mut state, &mut covers, accent, &mut Vec::new());
        });
        println!("local library, 10000 tracks, {label}: {t:?} per frame");
        state.playlist_sort = sort;
        let t = time_frames(|ui| {
            super::detail::draw_playlist(
                ui,
                "bench",
                &mut state,
                &mut covers,
                accent,
                &mut Vec::new(),
            );
        });
        println!("playlist, 2000 tracks, {label}: {t:?} per frame");
    }
}
