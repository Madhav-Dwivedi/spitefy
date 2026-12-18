use egui::{RichText, Sense, Stroke, ViewportCommand, pos2, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::state::{DrawerTab, Route, UiState};
use crate::theme::{DARK, status_pill};

pub const TITLEBAR_HEIGHT: f32 = 40.0;

pub fn draw(ui: &mut egui::Ui, state: &mut UiState, reqs: &mut Vec<UiRequest>) {
    let rect = ui.max_rect();
    let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));

    let drag_resp = ui.interact(
        rect,
        ui.scope_id().with("titlebar_drag"),
        Sense::click_and_drag(),
    );
    if drag_resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    }

    ui.painter().line_segment(
        [pos2(rect.left(), rect.bottom()), pos2(rect.right(), rect.bottom())],
        Stroke::new(1.0, DARK.border),
    );

    ui.horizontal_centered(|ui| {
        ui.add_space(12.0);
        if ui
            .add(
                egui::Button::new(
                    RichText::new("spite-fy")
                        .size(14.5)
                        .color(DARK.text_primary)
                        .strong(),
                )
                .frame(false),
            )
            .clicked()
        {
            let target = if state.app.auth.connected {
                Route::Home
            } else {
                Route::Setup
            };
            state.navigate(target);
        }

        ui.add_space(10.0);

        let can_back = !state.back_stack.is_empty();
        if ui
            .add_enabled(can_back, egui::Button::new("◀").small())
            .on_hover_text("Back")
            .clicked()
        {
            state.go_back();
        }
        let can_fwd = !state.forward_stack.is_empty();
        if ui
            .add_enabled(can_fwd, egui::Button::new("▶").small())
            .on_hover_text("Forward")
            .clicked()
        {
            state.go_forward();
        }

        ui.add_space(12.0);
        let search_resp = ui.add(
            egui::TextEdit::singleline(&mut state.title_search_input)
                .desired_width(240.0)
                .hint_text("Quick search (Ctrl+K)"),
        );
        if state.focus_search_box {
            search_resp.request_focus();
            state.focus_search_box = false;
        }
        if search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let q = state.title_search_input.trim().to_owned();
            if !q.is_empty() {
                state.search_input = q.clone();
                state.loading_search = true;
                state.navigate(Route::Search);
                reqs.push(UiRequest::Search(q));
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            if ui
                .add_sized(vec2(32.0, 26.0), egui::Button::new("✕"))
                .on_hover_text("Close")
                .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            let max_lbl = if is_max { "❐" } else { "□" };
            if ui
                .add_sized(vec2(32.0, 26.0), egui::Button::new(max_lbl))
                .on_hover_text(if is_max { "Restore" } else { "Maximize" })
                .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            }
            if ui
                .add_sized(vec2(32.0, 26.0), egui::Button::new("—"))
                .on_hover_text("Minimize")
                .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }

            ui.add_space(8.0);

            // Soloist status pill
            let (sol_label, sol_color) = match state.app.soloist.state {
                SoloistState::Ready if state.app.soloist.is_active => {
                    ("Soloist Active", DARK.accent)
                }
                SoloistState::Ready => ("Soloist Ready", DARK.accent),
                SoloistState::NeedsPairing => ("Soloist: Pair", DARK.warning),
                SoloistState::Downloading | SoloistState::Updating | SoloistState::Starting => {
                    ("Soloist Starting…", DARK.warning)
                }
                SoloistState::Error => ("Soloist Error", DARK.danger),
                SoloistState::SetupRequired => ("Soloist Setup", DARK.text_muted),
                SoloistState::Off => ("Soloist Off", DARK.text_muted),
            };
            status_pill(ui, sol_label, sol_color);

            // Auth status pill
            if state.app.auth.connected {
                let name = state
                    .app
                    .auth
                    .display_name
                    .as_deref()
                    .or(state.app.auth.user_id.as_deref())
                    .unwrap_or("Signed In");
                status_pill(ui, name, DARK.accent);
            } else {
                status_pill(ui, "Signed Out", DARK.warning);
            }

            if ui
                .small_button("Devices")
                .on_hover_text("Open Devices & Connect picker")
                .clicked()
            {
                if state.drawer_open && state.drawer_tab == DrawerTab::Devices {
                    state.drawer_open = false;
                } else {
                    state.drawer_open = true;
                    state.drawer_tab = DrawerTab::Devices;
                    reqs.push(UiRequest::RefreshDevices);
                }
            }
        });
    });
}
