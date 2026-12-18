use egui::{Align, Color32, CornerRadius, Layout, Sense, Stroke, ViewportCommand, pos2, vec2};
use spite_soloist::SoloistState;

use crate::bridge::UiRequest;
use crate::controls;
use crate::fonts;
use crate::icons::{self, Icon};
use crate::state::{DrawerTab, Route, UiState};
use crate::theme::ThemeTokens;

pub const TITLEBAR_HEIGHT: f32 = 44.0;

pub fn draw(
    ui: &mut egui::Ui,
    state: &mut UiState,
    tokens: &ThemeTokens,
    reqs: &mut Vec<UiRequest>,
) {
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
        Stroke::new(1.0, tokens.border),
    );

    ui.horizontal_centered(|ui| {
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.x = 6.0;

        // Flat BrandMark + title
        let (brand_rect, brand_resp) = ui.allocate_exact_size(vec2(82.0, 28.0), Sense::click());
        if ui.is_rect_visible(brand_rect) {
            icons::paint_icon(
                ui.painter(),
                pos2(brand_rect.left() + 10.0, brand_rect.center().y),
                17.0,
                Icon::BrandMark,
                tokens.accent,
            );
            ui.painter().text(
                pos2(brand_rect.left() + 24.0, brand_rect.center().y),
                egui::Align2::LEFT_CENTER,
                "spite-fy",
                fonts::semibold(13.5),
                tokens.text,
            );
        }
        if brand_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if brand_resp.clicked() {
            state.now_playing_open = false;
            let target = if state.app.auth.connected {
                Route::Home
            } else {
                Route::Setup
            };
            state.navigate(target);
        }

        ui.add_space(4.0);

        let can_back = !state.back_stack.is_empty();
        if controls::icon_btn(
            ui,
            Icon::ChevronLeft,
            15.0,
            vec2(28.0, 28.0),
            if can_back {
                tokens.text
            } else {
                tokens.text_faint
            },
            tokens.surface_hover,
            None,
            6.0,
            "Back",
        )
        .clicked()
            && can_back
        {
            state.now_playing_open = false;
            state.go_back();
        }

        let can_fwd = !state.forward_stack.is_empty();
        if controls::icon_btn(
            ui,
            Icon::ChevronRight,
            15.0,
            vec2(28.0, 28.0),
            if can_fwd {
                tokens.text
            } else {
                tokens.text_faint
            },
            tokens.surface_hover,
            None,
            6.0,
            "Forward",
        )
        .clicked()
            && can_fwd
        {
            state.now_playing_open = false;
            state.go_forward();
        }

        ui.add_space(8.0);

        // Clean search pill with inline vector Search icon + Ctrl+K keycap
        egui::Frame::NONE
            .fill(tokens.surface)
            .stroke(Stroke::new(1.0, tokens.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    icons::icon_widget(ui, 13.5, Icon::Search, tokens.text_muted);
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.title_search_input)
                            .frame(egui::Frame::NONE)
                            .desired_width(210.0)
                            .hint_text("Search"),
                    );
                    if state.focus_search_box {
                        search_resp.request_focus();
                        state.focus_search_box = false;
                    }
                    if search_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let q = state.title_search_input.trim().to_owned();
                        if !q.is_empty() {
                            state.now_playing_open = false;
                            state.search_input = q.clone();
                            state.loading_search = true;
                            state.navigate(Route::Search);
                            reqs.push(UiRequest::Search(q));
                        }
                    }
                    controls::keycap(ui, "Ctrl K", tokens);
                });
            });

        // Right-aligned window controls + quiet Soloist/Auth status dot
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(4.0);

            if controls::icon_btn(
                ui,
                Icon::WinClose,
                14.0,
                vec2(36.0, 28.0),
                tokens.text_muted,
                Color32::from_rgba_unmultiplied(229, 72, 77, 175),
                None,
                6.0,
                "Close",
            )
            .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            if controls::icon_btn(
                ui,
                if is_max {
                    Icon::WinRestore
                } else {
                    Icon::WinMaximize
                },
                14.0,
                vec2(34.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                if is_max { "Restore" } else { "Maximize" },
            )
            .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            }
            if controls::icon_btn(
                ui,
                Icon::WinMinimize,
                14.0,
                vec2(34.0, 28.0),
                tokens.text_muted,
                tokens.surface_hover,
                None,
                6.0,
                "Minimize",
            )
            .clicked()
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }

            ui.add_space(8.0);

            // Quiet status dot (clickable to inspect Devices & Soloist pairing)
            let (dot_col, status_tip) = match (state.app.auth.connected, state.app.soloist.state) {
                (false, _) => (tokens.warning, "Spotify signed out — click to sign in"),
                (true, SoloistState::Ready) if state.app.soloist.is_active => {
                    (tokens.success, "Soloist local audio active")
                }
                (true, SoloistState::Ready) => (tokens.accent, "Connected — Soloist ready"),
                (true, SoloistState::NeedsPairing) => (
                    tokens.warning,
                    "Pair Soloist: select \"spite-fy\" once in any official Spotify app's Connect picker",
                ),
                (true, SoloistState::Error) => (tokens.danger, "Soloist error — open Devices"),
                _ => (tokens.text_muted, "Connected"),
            };

            let status_txt = if state.app.auth.connected {
                state
                    .app
                    .auth
                    .display_name
                    .as_deref()
                    .or(state.app.auth.user_id.as_deref())
                    .unwrap_or("Connected")
            } else {
                "Signed out"
            };
            let galley = ui.painter().layout_no_wrap(
                status_txt.to_owned(),
                fonts::regular(12.0),
                tokens.text_muted,
            );
            let pill_w = galley.size().x + 28.0;
            let (pill_rect, pill_resp) =
                ui.allocate_exact_size(vec2(pill_w, 26.0), Sense::click());
            if ui.is_rect_visible(pill_rect) {
                if pill_resp.hovered() {
                    ui.painter().rect_filled(
                        pill_rect,
                        CornerRadius::same(6),
                        tokens.surface_hover,
                    );
                }
                ui.painter().circle_filled(
                    pos2(pill_rect.left() + 10.0, pill_rect.center().y),
                    3.5,
                    dot_col,
                );
                ui.painter().galley(
                    pos2(
                        pill_rect.left() + 20.0,
                        pill_rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    tokens.text_muted,
                );
            }
            if pill_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if pill_resp.on_hover_text(status_tip).clicked() {
                if state.app.auth.connected {
                    state.now_playing_open = false;
                    state.drawer_open = true;
                    state.drawer_tab = DrawerTab::Devices;
                    reqs.push(UiRequest::RefreshDevices);
                } else {
                    state.now_playing_open = false;
                    state.navigate(Route::Setup);
                }
            }
        });
    });
}
