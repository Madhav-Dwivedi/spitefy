mod appearance;
mod discovery;
mod integrations;
mod playback;
mod spotify;

use std::path::Path;

use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui, vec2};

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts;
use crate::state::{SettingsCategory, UiState};
use crate::theme;
use crate::views::widgets;

use appearance::{draw_appearance, draw_window};
use discovery::draw_discovery;
use integrations::{draw_data, draw_integrations};
use playback::{draw_playback, draw_shortcuts};
use spotify::draw_spotify_and_soloist;

pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    draw_inner(ui, state, covers, themes_dir, accent, reqs, true);
}

pub fn draw_embedded(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    draw_inner(ui, state, covers, themes_dir, accent, reqs, false);
}

fn draw_inner(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    themes_dir: &Path,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
    show_title: bool,
) {
    if show_title {
        ui.label(fonts::rich_bold("Settings", 26.0, theme::text()));
        ui.add_space(12.0);
    }

    // Category tabs
    widgets::row_wrapped_centered(ui, 34.0, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for cat in SettingsCategory::ALL {
            if widgets::chip(ui, cat.label(), state.settings_tab == cat, accent).clicked() {
                if cat != SettingsCategory::Shortcuts {
                    state.shortcut_capture_target = None;
                }
                state.settings_tab = cat;
            }
        }
    });
    ui.add_space(18.0);

    ui.set_max_width(940.0);

    match state.settings_tab {
        SettingsCategory::Appearance => {
            draw_appearance(ui, state, covers, themes_dir, accent, reqs)
        }
        SettingsCategory::Playback => draw_playback(ui, state, accent, reqs),
        SettingsCategory::Window => draw_window(ui, state, accent, reqs),
        SettingsCategory::Shortcuts => draw_shortcuts(ui, state, accent, reqs),
        SettingsCategory::Spotify => draw_spotify_and_soloist(ui, state, accent, reqs),
        SettingsCategory::Discovery => draw_discovery(ui, state, accent, reqs),
        SettingsCategory::Integrations => draw_integrations(ui, state, accent, reqs),
        SettingsCategory::Data => draw_data(ui, state, themes_dir, accent, reqs),
    }
}

pub(super) fn section_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(theme::glass(0.05))
        .stroke(Stroke::new(1.0, theme::glass(0.09)))
        .corner_radius(CornerRadius::same(theme::panel_radius()))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}
