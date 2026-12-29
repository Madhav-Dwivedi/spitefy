mod devices;
mod history;
mod queue;

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Ui};
use spite_core::TrackRef;

use crate::bridge::UiRequest;
use crate::covers::CoverCache;
use crate::fonts::icon;
use crate::preset::{self, SidebarStyle};
use crate::shader;
use crate::state::{DrawerTab, UiState};
use crate::theme;

use super::karaoke::{self, KaraokeState};
use super::widgets;

use devices::draw_devices;
use history::draw_history;
use queue::draw_queue;

pub const DRAWER_W: f32 = 384.0;

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ui: &mut Ui,
    state: &mut UiState,
    covers: &mut CoverCache,
    karaoke_state: &mut KaraokeState,
    accent: Color32,
    bottom_pad: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let app = &preset::active().app;
    let q_look = &app.queue_look;

    let inner = ui.available_rect_before_wrap();
    match app.sidebar {
        SidebarStyle::Solid => {
            ui.painter().rect_filled(inner, 0.0, theme::surface_fill());
        }
        SidebarStyle::Glass | SidebarStyle::Floating => {
            let r_px = if app.sidebar == SidebarStyle::Floating {
                f32::from(theme::panel_radius())
            } else {
                0.0
            };
            let r = if app.sidebar == SidebarStyle::Floating {
                CornerRadius::same(theme::panel_radius())
            } else {
                CornerRadius::ZERO
            };
            if let Some(glass) = app.glass.menu.or(app.glass.bar)
                && shader::glass_ready()
            {
                shader::frost(
                    ui.painter(),
                    inner,
                    shader::Frost {
                        look: glass,
                        radius: r_px,
                        opacity: 1.0,
                        fade: 0.0,
                    },
                );
            }
            let alpha = if theme::light() {
                app.sidebar_alpha.clamp(0.38, 0.72)
            } else {
                app.sidebar_alpha.clamp(0.0, 0.72)
            };
            if alpha > 0.01 {
                ui.painter().rect_filled(inner, r, theme::panel(alpha));
            }
        }
        SidebarStyle::Transparent => {}
    }

    if app.sidebar_border > 0.0 {
        ui.painter().vline(
            inner.left(),
            inner.top() + 8.0..=inner.bottom() - 8.0,
            Stroke::new(1.0, theme::glass(app.sidebar_border)),
        );
    }

    // Universal track drop target on Queue drawer
    if state.track_drag.is_some()
        && state.drawer_tab == DrawerTab::Queue
        && ui.rect_contains_pointer(inner)
    {
        ui.painter().rect_stroke(
            inner.shrink(2.0),
            CornerRadius::same(theme::panel_radius()),
            Stroke::new(2.0, theme::with_alpha(accent, 0.85)),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released())
            && let Some(drag) = state.track_drag.take()
        {
            let count = drag.tracks.len();
            for tr in drag.tracks.into_iter().rev() {
                reqs.push(UiRequest::PlayNext(tr));
            }
            if count > 0 {
                state.set_toast(format!("Added {count} track(s) to Up Next."));
            }
        }
    }

    Frame::NONE
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            // Tab strip: Queue | Lyrics | Devices | History + Close X
            widgets::row_centered(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (tab, label) in [
                    (DrawerTab::Queue, "Queue"),
                    (DrawerTab::Lyrics, "Lyrics"),
                    (DrawerTab::Devices, "Devices"),
                    (DrawerTab::History, "History"),
                ] {
                    if widgets::chip(ui, label, state.drawer_tab == tab, accent).clicked() {
                        state.drawer_tab = tab;
                        if tab == DrawerTab::Queue {
                            state.loading_queue = true;
                            reqs.push(UiRequest::LoadQueue);
                        } else if tab == DrawerTab::Devices {
                            reqs.push(UiRequest::RefreshDevices);
                        } else if tab == DrawerTab::History
                            && !state.history_loaded
                            && !state.loading_history
                        {
                            state.loading_history = true;
                            reqs.push(UiRequest::LoadHistory);
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::ghost_icon_btn(ui, icon::X, 15.0, 28.0, "Close panel").clicked() {
                        state.drawer_open = false;
                    }
                });
            });

            ui.add_space(10.0);
            ui.painter().hline(
                inner.left() + 12.0..=inner.right() - 12.0,
                ui.cursor().top(),
                Stroke::new(1.0, theme::glass(0.08)),
            );
            ui.add_space(10.0);

            match state.drawer_tab {
                DrawerTab::Queue => {
                    draw_queue(ui, state, covers, accent, q_look, bottom_pad, reqs);
                }
                DrawerTab::Lyrics => {
                    karaoke::draw(
                        ui,
                        state,
                        karaoke_state,
                        &preset::active().lyrics,
                        accent,
                        true,
                        !theme::light(),
                        reqs,
                    );
                }
                DrawerTab::Devices => draw_devices(ui, state, accent, bottom_pad, reqs),
                DrawerTab::History => {
                    draw_history(ui, state, covers, accent, bottom_pad, reqs);
                }
            }
        });
}

pub fn play_queue_item(items: &[TrackRef], index: usize) -> UiRequest {
    UiRequest::PlayQueueItem {
        index,
        uris: items[index..].iter().map(|t| t.uri.clone()).collect(),
    }
}
