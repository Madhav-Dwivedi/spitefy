use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Stroke, StrokeKind, TextEdit, Ui,
    pos2, vec2,
};
use spite_core::{JamRole, PlaybackTarget};

use super::{titlebar, widgets};
use crate::bridge::UiRequest;
use crate::fonts::{self, icon};
use crate::preset;
use crate::shader;
use crate::state::{DrawerTab, Route, UiState};
use crate::theme;

pub(super) fn draw_top_bar(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) -> bool {
    let mut route_changed = false;
    let rect = ui.available_rect_before_wrap();
    let app = &preset::active().app;

    if state.page_scrolled > 2.0 {
        if let Some(glass) = app.glass.top_bar
            && shader::glass_ready()
        {
            shader::frost(
                ui.painter(),
                rect,
                shader::Frost {
                    look: glass,
                    radius: 0.0,
                    opacity: 1.0,
                    fade: 0.0,
                },
            );
        } else {
            ui.painter().rect_filled(rect, 0.0, theme::panel(0.72));
        }
    }

    titlebar::drag_area_over_search(ui, rect, "top_bar_drag");

    let r_gap = titlebar::right_gap(ui.ctx(), rect, 4.0);
    Frame::NONE
        .inner_margin(Margin {
            left: 12,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            widgets::row_centered(ui, 38.0, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Distinct sidebar rail vector icon button (never looks like '<' Back button)
                let (sb_rect, sb_resp) =
                    ui.allocate_exact_size(vec2(32.0, 30.0), egui::Sense::click());
                let sb_hv =
                    theme::anim_bool(ui.ctx(), sb_resp.id.with("h"), sb_resp.hovered(), 0.1);
                if ui.is_rect_visible(sb_rect) {
                    let p = ui.painter();
                    if sb_hv > 0.01 {
                        p.circle_filled(
                            sb_rect.center(),
                            15.0,
                            theme::glass(0.11 * sb_hv * theme::hover_k()),
                        );
                    }
                    let stroke_col = theme::lerp_color(theme::text_dim(), theme::text(), sb_hv);
                    let icon_r = egui::Rect::from_center_size(sb_rect.center(), vec2(15.0, 12.0));
                    p.rect_stroke(
                        icon_r,
                        CornerRadius::same(3),
                        Stroke::new(1.3, stroke_col),
                        StrokeKind::Inside,
                    );
                    if !state.sidebar_collapsed {
                        p.rect_filled(
                            egui::Rect::from_min_max(
                                icon_r.min + vec2(2.0, 2.0),
                                pos2(icon_r.left() + 5.0, icon_r.bottom() - 2.0),
                            ),
                            CornerRadius::same(1),
                            theme::with_alpha(stroke_col, 0.75),
                        );
                    }
                    p.vline(
                        icon_r.left() + 5.5,
                        icon_r.top() + 1.5..=icon_r.bottom() - 1.5,
                        Stroke::new(1.2, stroke_col),
                    );
                }
                if sb_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if sb_resp
                    .on_hover_text(if state.sidebar_collapsed {
                        "Expand sidebar"
                    } else {
                        "Collapse sidebar"
                    })
                    .clicked()
                {
                    state.sidebar_collapsed = !state.sidebar_collapsed;
                    state.app.settings.sidebar_collapsed = state.sidebar_collapsed;
                    reqs.push(UiRequest::SetSidebarCollapsed(state.sidebar_collapsed));
                }

                let back_en = !state.back_stack.is_empty();
                let fwd_en = !state.forward_stack.is_empty();
                ui.add_enabled_ui(back_en, |ui| {
                    if widgets::ghost_icon_btn(
                        ui,
                        icon::CHEVRON_LEFT,
                        16.0,
                        30.0,
                        "Back (Alt+Left)",
                    )
                    .clicked()
                        && state.go_back()
                    {
                        route_changed = true;
                    }
                });
                ui.add_enabled_ui(fwd_en, |ui| {
                    if widgets::ghost_icon_btn(
                        ui,
                        icon::CHEVRON_RIGHT,
                        16.0,
                        30.0,
                        "Forward (Alt+Right)",
                    )
                    .clicked()
                        && state.go_forward()
                    {
                        route_changed = true;
                    }
                });

                // Search pill sized to guarantee zero collision with right-side status pills & window buttons
                let sl = &app.search_look;
                let loading_any = state.loading_home
                    || state.loading_discover
                    || state.loading_library
                    || state.loading_search
                    || state.loading_detail;
                // Measure the actual status group before positioning search. Its width
                // varies with the account name, connection state and active font.
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(ui.available_rect_before_wrap())
                        .layout(Layout::right_to_left(Align::Center)),
                );
                {
                    let ui = &mut right;
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().interact_size.y = 38.0;
                    if r_gap > 0.0 {
                        ui.add_space(r_gap);
                    }
                    if widgets::ghost_icon_btn(
                        ui,
                        icon::SETTINGS,
                        15.0,
                        28.0,
                        "Quick Settings (Ctrl+,)",
                    )
                    .clicked()
                    {
                        state.context_menu = None;
                        state.command_palette_open = false;
                        state.settings_overlay_open = !state.settings_overlay_open;
                    }
                    if state.app.auth.connected {
                        let user = state
                            .app
                            .auth
                            .display_name
                            .as_deref()
                            .or(state.app.auth.user_id.as_deref())
                            .unwrap_or("Connected");
                        theme::status_pill(ui, &widgets::ellipsis(user, 18), accent);
                    } else {
                        let (lbl, col, tip) = if state.app.auth.authorization_pending {
                            (
                                "Signing in…",
                                Color32::from_rgb(240, 185, 65),
                                "Open Setup to re-open browser or cancel sign-in",
                            )
                        } else {
                            (
                                "Signed Out",
                                Color32::from_rgb(235, 100, 100),
                                "Open Setup to sign in with Spotify",
                            )
                        };
                        let pill_resp = theme::status_pill(ui, lbl, col)
                            .interact(egui::Sense::click())
                            .on_hover_text(tip);
                        if pill_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if pill_resp.clicked() {
                            state.settings_overlay_open = false;
                            state.navigate(Route::Setup);
                            route_changed = true;
                        }
                    }
                    if state.app.soloist.state == spite_soloist::SoloistState::Ready {
                        theme::status_pill(ui, "Soloist", accent);
                    }
                    if state.app.jam.is_active() {
                        let (jam_lbl, jam_col) = match state.app.jam.role {
                            JamRole::HostOutput => ("Jam · Host", accent),
                            JamRole::Participant => {
                                ("Jam · Guest", Color32::from_rgb(240, 185, 65))
                            }
                            JamRole::Inactive => ("Jam", accent),
                        };
                        let jam_resp =
                            theme::status_pill(ui, jam_lbl, jam_col).interact(egui::Sense::click());
                        if jam_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if jam_resp
                            .on_hover_text("Open Playback Routing & Jam Companion")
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
                    }
                    if loading_any {
                        let r = ui
                            .allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover())
                            .0;
                        widgets::paint_loader(ui, r.center(), 7.0, accent);
                    }
                }
                let search_end = right.min_rect().left() - 12.0;
                let home_btn_w = if state.app.settings.centered_search {
                    38.0
                } else {
                    0.0
                };
                let avail_for_search =
                    (search_end - ui.cursor().left() - 8.0 - home_btn_w).max(1.0);
                let max_search_w = sl.max_px.clamp(240.0, 460.0);
                let search_w = if state.app.settings.centered_search {
                    (rect.width() * 0.34)
                        .clamp(200.0, max_search_w)
                        .min(((search_end - rect.center().x) * 2.0).max(200.0))
                        .min(avail_for_search)
                } else {
                    (rect.width() * 0.28)
                        .clamp(180.0, 340.0)
                        .min(avail_for_search)
                };
                if state.app.settings.centered_search {
                    let ideal_pad =
                        (rect.center().x - search_w * 0.5 - home_btn_w - ui.cursor().left())
                            .max(8.0);
                    let max_pad = (avail_for_search - search_w).max(0.0) + 8.0;
                    ui.add_space(ideal_pad.min(max_pad));
                    let home_active = state.route == Route::Home;
                    let (h_rect, h_resp) =
                        ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                    let h_hv =
                        theme::anim_bool(ui.ctx(), h_resp.id.with("h"), h_resp.hovered(), 0.12);
                    if ui.is_rect_visible(h_rect) {
                        let p = ui.painter();
                        let fill = if home_active {
                            theme::with_alpha(accent, 0.22)
                        } else {
                            theme::glass(0.08 + 0.08 * h_hv)
                        };
                        p.circle_filled(h_rect.center(), 16.0, fill);
                        if home_active {
                            p.circle_stroke(
                                h_rect.center(),
                                15.5,
                                Stroke::new(1.0, theme::with_alpha(accent, 0.45)),
                            );
                        }
                        fonts::paint_icon(
                            p,
                            h_rect.center(),
                            icon::HOUSE,
                            15.5,
                            if home_active {
                                theme::accent_fg(accent)
                            } else {
                                theme::lerp_color(theme::text_dim(), theme::text(), h_hv)
                            },
                        );
                    }
                    if h_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if h_resp.on_hover_text("Home").clicked() {
                        state.navigate(Route::Home);
                        route_changed = true;
                    }
                } else {
                    ui.add_space(8.0);
                }

                let search_rect = draw_search_pill(ui, state, search_w, sl, accent, reqs);
                titlebar::set_search_box(ui.ctx(), search_rect);
            });
        });
    route_changed
}

pub(super) fn draw_jam_connect_banner(
    ui: &mut Ui,
    state: &mut UiState,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) {
    let jam_active = state.app.jam.is_active();
    let remote_name = match &state.app.playback.target {
        PlaybackTarget::RemoteConnect { device_name, .. } => Some(device_name.clone()),
        _ => None,
    };
    let show_remote = !jam_active && remote_name.is_some() && !state.jam_banner_dismissed;
    if !jam_active && !show_remote {
        return;
    }

    let soloist_ready = state.app.soloist.state == spite_soloist::SoloistState::Ready;
    let accent_fg = theme::accent_fg(accent);
    let fill = if jam_active {
        theme::with_alpha(accent, 0.11)
    } else {
        theme::glass(0.07)
    };
    let stroke = if jam_active {
        theme::with_alpha(accent, 0.35)
    } else {
        theme::glass(0.12)
    };

    Frame::NONE
        .inner_margin(Margin {
            left: 22,
            right: 22,
            top: 6,
            bottom: 4,
        })
        .show(ui, |ui| {
            Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(theme::panel_radius()))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    widgets::row_centered(ui, 34.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let glyph = if jam_active {
                            icon::USERS
                        } else {
                            icon::MONITOR_SPEAKER
                        };
                        fonts::inline_icon(ui, glyph, 15.5, accent_fg);

                        let (title, sub) = if jam_active {
                            let dev = if !state.app.jam.output_device_name.is_empty() {
                                state.app.jam.output_device_name.as_str()
                            } else {
                                remote_name.as_deref().unwrap_or("Connect")
                            };
                            let t = match state.app.jam.role {
                                JamRole::HostOutput => {
                                    "Jam Host Output · spitefy Speaker".to_owned()
                                }
                                JamRole::Participant => format!("Jam Companion · Playing on {dev}"),
                                JamRole::Inactive => "Jam Companion".to_owned(),
                            };
                            let mut cues = vec!["Autoplay paused"];
                            if state.app.jam.safe_queue_mode {
                                cues.push("Safe Queue");
                            }
                            if state.app.jam.disallows.is_restricted_participant() {
                                cues.push("Host-Controlled");
                            }
                            (t, cues.join(" · "))
                        } else {
                            let dev = remote_name.as_deref().unwrap_or("Spotify Connect");
                            (
                                format!("Playing on Spotify Connect: {dev}"),
                                "Switch audio to spitefy or enable Jam Companion".to_owned(),
                            )
                        };

                        let show_use_spitefy = if jam_active {
                            state.app.jam.role != JamRole::HostOutput
                                && soloist_ready
                                && !state.app.soloist.is_active
                        } else {
                            soloist_ready
                        };
                        let right_reserve = if jam_active {
                            184.0 + if show_use_spitefy { 108.0 } else { 0.0 }
                        } else {
                            208.0 + if show_use_spitefy { 108.0 } else { 0.0 }
                        };
                        let left_w = (ui.available_width() - right_reserve).max(90.0);
                        let (t_rect, _) =
                            ui.allocate_exact_size(vec2(left_w, 32.0), egui::Sense::hover());
                        if ui.is_rect_visible(t_rect) {
                            let p = ui.painter();
                            let t_gal = widgets::truncate_to_width(
                                p,
                                &title,
                                fonts::semibold(13.0),
                                theme::text(),
                                left_w,
                            );
                            let s_gal = widgets::truncate_to_width(
                                p,
                                &sub,
                                fonts::regular(11.5),
                                theme::text_dim(),
                                left_w,
                            );
                            let total_h = t_gal.size().y + 1.0 + s_gal.size().y;
                            let top_y = t_rect.center().y - total_h * 0.5;
                            let t_h = t_gal.size().y;
                            let mut clip = p.clone();
                            clip.set_clip_rect(p.clip_rect().intersect(t_rect));
                            clip.galley(pos2(t_rect.left(), top_y), t_gal, theme::text());
                            clip.galley(
                                pos2(t_rect.left(), top_y + t_h + 1.0),
                                s_gal,
                                theme::text_dim(),
                            );
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if jam_active {
                                if widgets::secondary_btn(ui, "Leave Jam").clicked() {
                                    reqs.push(UiRequest::SetJamCompanion(false));
                                }
                                if widgets::secondary_btn(ui, "Devices").clicked() {
                                    state.drawer_open = true;
                                    state.drawer_tab = DrawerTab::Devices;
                                    reqs.push(UiRequest::RefreshDevices);
                                }
                                if show_use_spitefy
                                    && widgets::primary_btn(ui, "Use spitefy", accent).clicked()
                                {
                                    reqs.push(UiRequest::ActivateSoloist);
                                }
                            } else {
                                if widgets::ghost_icon_btn(
                                    ui,
                                    icon::X,
                                    14.0,
                                    26.0,
                                    "Dismiss banner",
                                )
                                .clicked()
                                {
                                    state.jam_banner_dismissed = true;
                                }
                                if widgets::secondary_btn(ui, "Devices").clicked() {
                                    state.drawer_open = true;
                                    state.drawer_tab = DrawerTab::Devices;
                                    reqs.push(UiRequest::RefreshDevices);
                                }
                                if widgets::secondary_btn(ui, "Jam Mode").clicked() {
                                    reqs.push(UiRequest::SetJamCompanion(true));
                                }
                                if show_use_spitefy
                                    && widgets::primary_btn(ui, "Use spitefy", accent).clicked()
                                {
                                    reqs.push(UiRequest::ActivateSoloist);
                                }
                            }
                        });
                    });
                });
        });
}

fn draw_search_pill(
    ui: &mut Ui,
    state: &mut UiState,
    width: f32,
    sl: &preset::SearchLook,
    accent: Color32,
    reqs: &mut Vec<UiRequest>,
) -> Rect {
    let h = sl.height.clamp(34.0, 38.0);
    let r = CornerRadius::same(preset::active().app.search_radius.clamp(6.0, 24.0) as u8);
    let fill = if !sl.color.is_empty() && !theme::light() {
        preset::paint(&sl.color, accent)
    } else {
        theme::glass(preset::active().app.search_alpha.max(0.08))
    };

    let (box_rect, _) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
    ui.painter().rect_filled(box_rect, r, fill);
    if preset::active().app.search_border > 0.0 {
        ui.painter().rect_stroke(
            box_rect,
            r,
            Stroke::new(1.0, theme::glass(preset::active().app.search_border)),
            StrokeKind::Inside,
        );
    }

    let inner_rect = box_rect.shrink2(vec2(10.0, 4.0));
    let mut inner_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    inner_ui.set_clip_rect(ui.clip_rect().intersect(box_rect));
    inner_ui.spacing_mut().item_spacing.x = 6.0;
    inner_ui.spacing_mut().interact_size.y = inner_rect.height();
    fonts::inline_icon(
        &mut inner_ui,
        icon::SEARCH,
        14.5,
        if sl.accent_icon {
            theme::accent_fg(accent)
        } else {
            theme::text_dim()
        },
    );

    let clear_reserve = if !state.title_search_input.is_empty() {
        28.0
    } else {
        0.0
    };
    let input_w = (inner_ui.available_width() - clear_reserve).max(1.0);
    let resp = inner_ui.add_sized(
        vec2(input_w, inner_rect.height()),
        TextEdit::singleline(&mut state.title_search_input)
            .frame(Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .hint_text("Search Spotify (Ctrl+K)")
            .font(fonts::regular(13.5)),
    );

    if resp.changed() {
        state.search_input = state.title_search_input.clone();
    }

    if state.focus_search_box {
        resp.request_focus();
        state.focus_search_box = false;
    }

    let enter_pressed = resp.lost_focus() && inner_ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter_pressed && !state.title_search_input.trim().is_empty() {
        let q = state.title_search_input.trim().to_owned();
        state.search_input = q.clone();
        state.active_search_query = q.clone();
        state.navigate(Route::Search);
        if state.app.auth.connected {
            state.loading_search = true;
            reqs.push(UiRequest::Search(q));
        }
    }

    if !state.title_search_input.is_empty()
        && widgets::ghost_icon_btn(&mut inner_ui, icon::X, 13.0, 22.0, "Clear").clicked()
    {
        state.title_search_input.clear();
        state.search_input.clear();
        state.active_search_query.clear();
        state.loading_search = false;
        state.search = spite_core::SearchBundle::default();
    }

    box_rect
}

pub(super) fn draw_update_banner(
    ctx: &egui::Context,
    state: &mut UiState,
    accent: Color32,
    bar_h: f32,
    reqs: &mut Vec<UiRequest>,
) {
    let show = matches!(
        state.update_state,
        spite_core::UpdateState::Available(_)
            | spite_core::UpdateState::Downloading { .. }
            | spite_core::UpdateState::Verifying { .. }
            | spite_core::UpdateState::ReadyToRestart { .. }
    );
    if !show {
        return;
    }

    egui::Area::new(egui::Id::unique("spite_update_banner"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-18.0, -(bar_h + 18.0)))
        .show(ctx, |ui| {
            Frame::NONE
                .fill(theme::menu_fill_solid())
                .stroke(Stroke::new(1.0, theme::with_alpha(accent, 0.45)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_max_width(360.0);
                    match state.update_state.clone() {
                        spite_core::UpdateState::Available(rel) => {
                            ui.label(fonts::rich_semibold(
                                format!("spitefy {} is available", rel.tag),
                                13.5,
                                theme::text(),
                            ));
                            if !rel.body_markdown.trim().is_empty() && state.update_notes_expanded {
                                ui.add_space(4.0);
                                let preview: String = rel.body_markdown.chars().take(360).collect();
                                ui.label(fonts::rich_regular(preview, 11.5, theme::text_dim()));
                            }
                            ui.add_space(8.0);
                            widgets::row_wrapped_centered(ui, 28.0, |ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                                if widgets::primary_btn(ui, "Update & Restart", accent).clicked() {
                                    reqs.push(UiRequest::DownloadAndApplyUpdate(rel.clone()));
                                }
                                if !rel.body_markdown.trim().is_empty()
                                    && widgets::secondary_btn(
                                        ui,
                                        if state.update_notes_expanded {
                                            "Hide Notes"
                                        } else {
                                            "Notes"
                                        },
                                    )
                                    .clicked()
                                {
                                    state.update_notes_expanded = !state.update_notes_expanded;
                                }
                                if widgets::secondary_btn(ui, "Dismiss").clicked() {
                                    reqs.push(UiRequest::DismissUpdateTag(rel.tag.clone()));
                                }
                            });
                        }
                        spite_core::UpdateState::Downloading {
                            tag,
                            received,
                            total,
                        } => {
                            let label = match total {
                                Some(t) if t > 0 => format!(
                                    "Downloading {tag}… {:.1} / {:.1} MB",
                                    received as f64 / 1_048_576.0,
                                    t as f64 / 1_048_576.0
                                ),
                                _ => format!("Downloading {tag}…"),
                            };
                            ui.label(fonts::rich_semibold(label, 13.0, accent));
                        }
                        spite_core::UpdateState::Verifying { tag } => {
                            ui.label(fonts::rich_semibold(
                                format!("Verifying SHA-256 for {tag}…"),
                                13.0,
                                accent,
                            ));
                        }
                        spite_core::UpdateState::ReadyToRestart { tag, .. } => {
                            ui.label(fonts::rich_semibold(
                                format!("Restarting to apply {tag}…"),
                                13.0,
                                accent,
                            ));
                        }
                        _ => {}
                    }
                });
        });
}

pub(super) fn draw_toast(ctx: &egui::Context, state: &mut UiState, accent: Color32, bar_h: f32) {
    let Some((is_err, msg, created_at)) = state.toast.clone() else {
        return;
    };
    let tl = &preset::active().app.toast_look;
    let ttl = f64::from(tl.secs.clamp(2.0, 8.0));
    let elapsed = state.last_frame - created_at;
    if elapsed >= ttl {
        state.toast = None;
        return;
    }
    if elapsed < 0.2 || elapsed > ttl - 0.35 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64((ttl - 0.35 - elapsed).max(0.05)));
    }

    let alpha = if elapsed < 0.2 {
        (elapsed / 0.2) as f32
    } else if elapsed > ttl - 0.35 {
        ((ttl - elapsed) / 0.35) as f32
    } else {
        1.0
    }
    .clamp(0.0, 1.0);

    let fill = if is_err {
        Color32::from_rgb(185, 52, 58)
    } else if !tl.color.is_empty() {
        preset::paint(&tl.color, accent)
    } else {
        theme::menu_fill_solid()
    };

    egui::Area::new(egui::Id::unique("spite_toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -(bar_h + 18.0)))
        .show(ctx, |ui| {
            Frame::NONE
                .fill(theme::with_alpha(fill, tl.alpha * alpha))
                .stroke(Stroke::new(1.0, theme::glass(0.14 * alpha)))
                .corner_radius(CornerRadius::same(tl.radius.clamp(6.0, 24.0) as u8))
                .inner_margin(Margin::symmetric(16, 9))
                .show(ui, |ui| {
                    let fg = if is_err {
                        Color32::WHITE
                    } else if !tl.text_color.is_empty() {
                        preset::paint(&tl.text_color, accent)
                    } else {
                        theme::text()
                    };
                    ui.label(fonts::rich_semibold(msg, 13.0, fg.gamma_multiply(alpha)));
                });
        });
}
