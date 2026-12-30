//! Geometry checks against actual egui output, with no native window or account.
use super::{player_bar, widgets};
use crate::{
    fonts::{self, icon},
    preset,
    state::UiState,
    theme,
};
use egui::{Color32, Context, Pos2, Rect, Ui, vec2};

fn render(
    size: egui::Vec2,
    scale: f32,
    mut draw: impl FnMut(&mut Ui),
) -> Vec<(String, Rect, Rect)> {
    let ctx = Context::default();
    fonts::install_for_preset(&ctx, preset::active());
    theme::install_style(&ctx);
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(scale);
    let mut output = ctx.run_ui(input, |ui| {
        assert!((ui.pixels_per_point() - scale).abs() < 0.01);
        assert!(ui.fonts_mut(|f| f.has_glyph(&fonts::icon_font(17.5), icon::PLAY)));
        draw(ui);
    });
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else {
                return None;
            };
            let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
            Some((t.galley.text().to_owned(), ink, s.clip_rect))
        })
        .collect()
}

fn bounds(texts: &[(String, Rect, Rect)], label: &str) -> Rect {
    let (_, r, clip) = texts
        .iter()
        .find(|(label_text, _, _)| label_text == label)
        .unwrap_or_else(|| panic!("missing {label}"));
    assert!(
        clip.expand(0.5).contains_rect(*r),
        "{label} clipped at {r:?} in {clip:?}"
    );
    *r
}

#[test]
fn control_contents_share_the_row_center_at_fractional_scales() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut slots = Vec::new();
        let texts = render(vec2(680.0, 70.0), scale, |ui| {
            slots.clear();
            widgets::row_centered(ui, 42.0, |ui| {
                slots.push((
                    "Launch".to_owned(),
                    widgets::primary_btn(ui, "Launch", Color32::GREEN).rect,
                ));
                slots.push((
                    "Settings".to_owned(),
                    widgets::secondary_btn(ui, "Settings").rect,
                ));
                slots.push((
                    "Albums".to_owned(),
                    widgets::chip(ui, "Albums", true, Color32::GREEN).rect,
                ));
                slots.push((
                    "Ready".to_owned(),
                    theme::status_pill(ui, "Ready", Color32::GREEN).rect,
                ));
                for glyph in [icon::PLAY, icon::PAUSE, icon::HEART, icon::X, icon::CHECK] {
                    let resp = widgets::ghost_icon_btn(ui, glyph, 17.5, 30.0, "");
                    assert!((resp.rect.center().y - 21.0).abs() < 0.1);
                    slots.push((glyph.to_string(), resp.rect));
                }
            });
        });
        for (label, slot) in slots {
            let painted = bounds(&texts, &label);
            let delta = (painted.center() - slot.center()).abs();
            assert!(
                (slot.center().y - 21.0).abs() < 0.1 && delta.max_elem() * scale <= 0.51,
                "{label} at {scale}: {painted:?} in {slot:?}"
            );
        }
    }
}

#[test]
fn transport_controls_share_one_centerline() {
    let state = UiState::new(Default::default(), None);
    for preset in preset::all() {
        for (width, scale) in [(184.0, 1.0), (210.0, 1.25), (321.0, 1.5), (460.0, 2.0)] {
            let texts = render(vec2(width, 62.0), scale, |ui| {
                player_bar::draw_transport_center(
                    ui,
                    &state,
                    Color32::GREEN,
                    false,
                    12500,
                    4_000_000,
                    width,
                    62.0,
                    &preset.chrome,
                    Color32::GRAY,
                    Color32::GREEN,
                    6.0,
                    &mut Vec::new(),
                );
            });
            let icons = [
                icon::SHUFFLE,
                icon::SKIP_BACK,
                icon::PLAY,
                icon::SKIP_FORWARD,
                icon::REPEAT,
            ]
            .map(|glyph| bounds(&texts, &glyph.to_string()).center());
            let play = icons[2];
            assert!(
                (play.x - width * 0.5).abs() * scale <= 1.0,
                "width {width}, icons {icons:?}"
            );
            let row_y = if preset.chrome.progress_at == preset::ProgressAt::AboveTransport {
                41.0
            } else {
                31.0
            };
            assert!((play.y - row_y).abs() * scale <= 1.0, "{width}: {play:?}");
            for pt in icons {
                assert!((pt.y - play.y).abs() * scale <= 1.01, "{icons:?}");
            }
            for index in [0, 1] {
                let mid = (icons[index].x + icons[4 - index].x) * 0.5;
                assert!((mid - width * 0.5).abs() * scale <= 1.0, "{icons:?}");
            }
        }
    }
}

#[test]
fn action_icons_and_transport_align_without_clipping() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut covers = crate::covers::CoverCache::new(rt.handle().clone());
    let mut state = UiState::new(Default::default(), None);
    state.app.playback.current_track = Some(spite_core::TrackRef {
        id: "sample".into(),
        name: "Night Walk".into(),
        artists: vec!["Echo Fields".into()],
        duration_ms: 234000,
        ..Default::default()
    });
    for (width, scale) in [(620.0, 1.0), (840.0, 1.25), (960.0, 1.5), (1240.0, 2.0)] {
        state.app.settings.player_bar_mode = if width < 800.0 {
            "floating".into()
        } else {
            "docked".into()
        };
        let texts = render(
            vec2(width, preset::active().chrome.bar_height.max(70.0)),
            scale,
            |ui| {
                player_bar::draw(
                    ui,
                    &mut state,
                    &mut covers,
                    Color32::GREEN,
                    false,
                    &mut Vec::new(),
                );
            },
        );
        let row = [
            icon::HISTORY,
            icon::HEADPHONES,
            icon::LIST_MUSIC,
            icon::MIC_VOCAL,
            icon::MONITOR_SPEAKER,
            icon::EXPAND,
            icon::MINIMIZE_2,
        ]
        .map(|glyph| bounds(&texts, &glyph.to_string()).center());
        for pair in row.windows(2) {
            assert!(
                (pair[0].y - pair[1].y).abs() * scale <= 1.01 && pair[1].x - pair[0].x >= 28.0,
                "{width}: {row:?}"
            );
        }
        bounds(&texts, &icon::HEART.to_string());
        let play = bounds(&texts, &icon::PLAY.to_string());
        if width >= 840.0 {
            assert!(
                (play.center().x - width * 0.5).abs() * scale <= 1.0,
                "{width}: {play:?}"
            );
        }
    }
}

#[test]
fn search_and_input_hints_share_their_container_center() {
    let mut state = UiState::new(Default::default(), None);
    state.app.settings.centered_search = true;
    for (width, scale) in [(840.0, 1.0), (1010.0, 1.25), (1240.0, 1.5), (1480.0, 2.0)] {
        let texts = render(vec2(width, 54.0), scale, |ui| {
            super::chrome::draw_top_bar(ui, &mut state, Color32::GREEN, &mut Vec::new());
        });
        let search = bounds(&texts, &icon::SEARCH.to_string()).center();
        let hint = bounds(&texts, "Search Spotify (Ctrl+K)").center();
        assert!(
            (search.y - hint.y).abs() <= 1.5,
            "{width}: search {search:?}, hint {hint:?}"
        );
        let texts = render(vec2(width, 70.0), scale, |ui| {
            widgets::row_centered(ui, 38.0, |ui| {
                widgets::text_input(ui, &mut String::new(), 200.0, "Filter tracks");
            });
        });
        let hint = bounds(&texts, "Filter tracks").center();
        assert!((hint.y - 19.0).abs() <= 1.5, "{width}: hint {hint:?}");
    }
}

#[test]
fn sidebar_scrolls_before_playlists_can_overlap_settings() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut covers = crate::covers::CoverCache::new(rt.handle().clone());
    let mut state = UiState::new(Default::default(), None);
    state.app.settings.player_bar_mode = "docked".into();
    for height in [340.0, 396.0, 480.0, 670.0] {
        let texts = render(vec2(180.0, height), 1.25, |ui| {
            super::sidebar::draw(
                ui,
                &mut state,
                &mut covers,
                Color32::GREEN,
                0.0,
                &mut vec![],
            );
        });
        let settings = bounds(&texts, "Settings");
        let attribution = bounds(&texts, "Powered by Spotify");
        assert!(settings.bottom() < attribution.top());
        for (label, ink, clip) in &texts {
            if matches!(label.as_str(), "Playlists" | "No playlists yet" | "Search") {
                let visible = ink.intersect(*clip);
                assert!(
                    !visible.is_positive() || visible.bottom() < settings.top() - 10.0,
                    "{height}: {label} at {visible:?}, settings {settings:?}"
                );
            }
        }
        if height >= 480.0 {
            bounds(&texts, "No playlists yet");
        }
    }
}

#[test]
fn navigation_resets_a_cached_scroll_area_once_per_visit() {
    use crate::state::Route;
    let mut state = UiState::new(Default::default(), None);
    state.navigate(Route::Home);
    let ctx = Context::default();
    let frame = |state: &mut UiState, force: Option<f32>| {
        let mut offset = -1.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 360.0))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let mut area = super::page_scroll(ui, state, "main_content_scroll");
            if let Some(y) = force {
                area = area.vertical_scroll_offset(y);
            }
            area.show_viewport(ui, |ui, viewport| {
                offset = viewport.top();
                ui.set_min_height(3200.0);
            });
        })
        .textures_delta
        .clear();
        offset
    };
    frame(&mut state, Some(900.0));
    assert_eq!(frame(&mut state, None), 900.0);
    state.navigate(Route::Playlist("cached".into()));
    assert_eq!(frame(&mut state, None), 0.0);
    frame(&mut state, Some(440.0));
    assert_eq!(frame(&mut state, None), 440.0);
    state.navigate(Route::Playlist("second".into()));
    assert_eq!(frame(&mut state, None), 0.0);
    frame(&mut state, Some(250.0));
    assert!(state.go_back());
    assert_eq!(frame(&mut state, None), 0.0);
    frame(&mut state, Some(300.0));
    assert!(state.go_forward());
    assert_eq!(frame(&mut state, None), 0.0);
}
