//! Graphite & Windows 11 material theme tokens for spite-fy (MIT).

use egui::{Color32, CornerRadius, Stroke, Style, Visuals};

use crate::preset::ThemePreset;

#[derive(Clone, Copy, Debug)]
pub struct ThemeTokens {
    pub dark: bool,
    pub accent: Color32,
    pub accent_fg: Color32,
    pub primary_btn_bg: Color32,
    pub primary_btn_fg: Color32,
    pub window_bg: Color32,
    pub sidebar_bg: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub card_bg: Color32,
    pub player_bar_bg: Color32,
    pub titlebar_bg: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_faint: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub corner_radius: f32,
}

fn contrast_fg_for(color: Color32) -> Color32 {
    // Perceived relative luminance threshold (~0.36 keeps >=4.5:1 contrast with dark vs light ink).
    let r = color.r() as f32 / 255.0;
    let g = color.g() as f32 / 255.0;
    let b = color.b() as f32 / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma > 0.36 {
        Color32::from_rgb(17, 17, 19)
    } else {
        Color32::from_rgb(250, 250, 250)
    }
}

impl ThemeTokens {
    pub const DEFAULT_ACCENT: Color32 = Color32::from_rgb(30, 215, 96);

    pub fn fluent(dark: bool, accent: Option<Color32>, backdrop_translucent: bool) -> Self {
        let preset = ThemePreset::default();
        Self::from_preset(&preset, dark, accent, backdrop_translucent)
    }

    pub fn from_preset(
        preset: &ThemePreset,
        dark: bool,
        dynamic_accent: Option<Color32>,
        backdrop_translucent: bool,
    ) -> Self {
        let accent = dynamic_accent.unwrap_or_else(|| preset.palette.default_accent_color());
        let accent_fg = contrast_fg_for(accent);
        let corner_radius = preset.palette.corner_radius.clamp(6.0, 16.0);
        // When the preset draws its own shader behind browse pages, make panel fills translucent so the art subtly breathes through.
        let translucent_panels = backdrop_translucent || !preset.supports_mica;
        let dark_alpha = preset.palette.dark_surface_alpha.max(165);
        let light_alpha = preset.palette.light_surface_alpha.max(185);

        if dark {
            Self {
                dark: true,
                accent,
                accent_fg,
                primary_btn_bg: Color32::from_rgb(237, 237, 237),
                primary_btn_fg: Color32::from_rgb(17, 17, 19),
                window_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(20, 20, 21, dark_alpha.saturating_sub(15))
                } else {
                    Color32::from_rgb(20, 20, 21)
                },
                sidebar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(15, 15, 16, dark_alpha)
                } else {
                    Color32::from_rgb(15, 15, 16)
                },
                card_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(25, 25, 27, dark_alpha.saturating_add(16))
                } else {
                    Color32::from_rgb(25, 25, 27)
                },
                surface: if translucent_panels {
                    Color32::from_rgba_unmultiplied(31, 31, 34, dark_alpha.saturating_add(24))
                } else {
                    Color32::from_rgb(31, 31, 34)
                },
                surface_hover: if translucent_panels {
                    Color32::from_rgba_unmultiplied(44, 44, 48, dark_alpha.saturating_add(36))
                } else {
                    Color32::from_rgb(39, 39, 42)
                },
                player_bar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(17, 17, 19, dark_alpha.saturating_add(38))
                } else {
                    Color32::from_rgb(17, 17, 19)
                },
                titlebar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(15, 15, 16, dark_alpha.saturating_sub(10))
                } else {
                    Color32::from_rgb(15, 15, 16)
                },
                border: Color32::from_rgba_unmultiplied(237, 237, 237, 20),
                text: Color32::from_rgb(237, 237, 237),
                text_muted: Color32::from_rgb(161, 161, 166),
                text_faint: Color32::from_rgb(120, 120, 127),
                success: Color32::from_rgb(76, 195, 138),
                warning: Color32::from_rgb(229, 169, 60),
                danger: Color32::from_rgb(229, 72, 77),
                corner_radius,
            }
        } else {
            Self {
                dark: false,
                accent,
                accent_fg,
                primary_btn_bg: Color32::from_rgb(23, 23, 23),
                primary_btn_fg: Color32::from_rgb(250, 250, 250),
                window_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(250, 250, 250, light_alpha.saturating_sub(20))
                } else {
                    Color32::from_rgb(250, 250, 250)
                },
                sidebar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(244, 244, 245, light_alpha)
                } else {
                    Color32::from_rgb(244, 244, 245)
                },
                card_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(255, 255, 255, light_alpha.saturating_add(24))
                } else {
                    Color32::from_rgb(255, 255, 255)
                },
                surface: if translucent_panels {
                    Color32::from_rgba_unmultiplied(244, 244, 245, light_alpha.saturating_add(16))
                } else {
                    Color32::from_rgb(244, 244, 245)
                },
                surface_hover: if translucent_panels {
                    Color32::from_rgba_unmultiplied(228, 228, 231, light_alpha.saturating_add(30))
                } else {
                    Color32::from_rgb(228, 228, 231)
                },
                player_bar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(247, 247, 248, light_alpha.saturating_add(32))
                } else {
                    Color32::from_rgb(247, 247, 248)
                },
                titlebar_bg: if translucent_panels {
                    Color32::from_rgba_unmultiplied(244, 244, 245, light_alpha.saturating_sub(15))
                } else {
                    Color32::from_rgb(244, 244, 245)
                },
                border: Color32::from_rgba_unmultiplied(23, 23, 23, 20),
                text: Color32::from_rgb(23, 23, 23),
                text_muted: Color32::from_rgb(82, 82, 82),
                text_faint: Color32::from_rgb(115, 115, 115),
                success: Color32::from_rgb(22, 163, 74),
                warning: Color32::from_rgb(202, 138, 4),
                danger: Color32::from_rgb(220, 38, 38),
                corner_radius,
            }
        }
    }
}

pub fn apply_visuals(ctx: &egui::Context, tokens: &ThemeTokens) {
    let mut visuals = if tokens.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = tokens.window_bg;
    visuals.window_fill = tokens.card_bg;
    visuals.extreme_bg_color = tokens.sidebar_bg;
    visuals.faint_bg_color = tokens.surface;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        tokens.accent.r(),
        tokens.accent.g(),
        tokens.accent.b(),
        if tokens.dark { 58 } else { 44 },
    );
    visuals.selection.stroke = Stroke::new(1.5, tokens.accent);
    visuals.hyperlink_color = tokens.accent;
    visuals.override_text_color = Some(tokens.text);
    let r_win = tokens.corner_radius.round() as u8;
    let r_widget = 8u8;
    visuals.window_corner_radius = CornerRadius::same(r_win);
    visuals.menu_corner_radius = CornerRadius::same(r_widget);
    visuals.window_stroke = Stroke::new(1.0, tokens.border);

    visuals.widgets.noninteractive.bg_fill = tokens.surface;
    visuals.widgets.noninteractive.weak_bg_fill = tokens.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tokens.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tokens.text_muted);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(r_widget);

    visuals.widgets.inactive.bg_fill = tokens.surface;
    visuals.widgets.inactive.weak_bg_fill = tokens.surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, tokens.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(r_widget);

    visuals.widgets.hovered.bg_fill = tokens.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = tokens.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.border);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(r_widget);

    visuals.widgets.active.bg_fill = tokens.surface_hover;
    visuals.widgets.active.weak_bg_fill = tokens.surface_hover;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, tokens.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.active.corner_radius = CornerRadius::same(r_widget);

    ctx.global_style_mut(|style: &mut Style| {
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.scroll = egui::style::ScrollStyle {
            floating: true,
            bar_width: 6.0,
            handle_min_length: 24.0,
            bar_inner_margin: 4.0,
            bar_outer_margin: 2.0,
            floating_width: 3.0,
            floating_allocated_width: 0.0,
            ..egui::style::ScrollStyle::default()
        };
    });
}
