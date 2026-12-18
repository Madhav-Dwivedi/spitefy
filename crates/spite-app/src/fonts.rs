use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, RichText};

const SEMIBOLD_FAMILY: &str = "semibold";
const BOLD_FAMILY: &str = "bold";

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    load_windows_font(
        &mut fonts,
        "segoe_ui_regular",
        &[r"C:\Windows\Fonts\segoeui.ttf"],
        FontFamily::Proportional,
    );
    load_windows_font(
        &mut fonts,
        "segoe_ui_semibold",
        &[r"C:\Windows\Fonts\seguisb.ttf"],
        FontFamily::Name(SEMIBOLD_FAMILY.into()),
    );
    load_windows_font(
        &mut fonts,
        "segoe_ui_bold",
        &[r"C:\Windows\Fonts\segoeuib.ttf"],
        FontFamily::Name(BOLD_FAMILY.into()),
    );
    load_windows_font(
        &mut fonts,
        "windows_mono",
        &[
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ],
        FontFamily::Monospace,
    );

    // Ensure semibold and bold families fall back to Proportional + default egui fonts.
    let prop_fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    for fam in [
        FontFamily::Name(SEMIBOLD_FAMILY.into()),
        FontFamily::Name(BOLD_FAMILY.into()),
    ] {
        let entry = fonts.families.entry(fam).or_default();
        for fb in &prop_fallbacks {
            if !entry.contains(fb) {
                entry.push(fb.clone());
            }
        }
    }

    ctx.set_fonts(fonts);
}

fn load_windows_font(
    fonts: &mut FontDefinitions,
    key: &str,
    candidates: &[&str],
    family: FontFamily,
) {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, key.to_owned());
            return;
        }
    }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn rich_regular(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(regular(size)).color(color)
}

pub fn rich_semibold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(semibold(size)).color(color)
}

pub fn rich_bold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(bold(size)).color(color)
}

pub fn rich_mono(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(mono(size)).color(color)
}
