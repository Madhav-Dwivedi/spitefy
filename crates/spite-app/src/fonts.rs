use std::collections::HashSet;
use std::sync::{Arc, LazyLock, OnceLock};

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, RichText};

use crate::preset::{Preset, Weight};

/// Inter (SIL OFL 1.1) — primary interface typeface across all weights.
const INTER: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-ExtraBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-Light.ttf"),
];

/// Lucide icon font (ISC) — subset to monochrome UI icons.
const LUCIDE: &[u8] = include_bytes!("../assets/fonts/lucide.ttf");

/// Bundled lyric / preset typefaces (all SIL OFL 1.1).
const LYRIC_FONTS: &[(&str, [&[u8]; 5])] = &[
    (
        "dmsans",
        [
            include_bytes!("../assets/fonts/DMSans-Regular.ttf"),
            include_bytes!("../assets/fonts/DMSans-SemiBold.ttf"),
            include_bytes!("../assets/fonts/DMSans-Bold.ttf"),
            include_bytes!("../assets/fonts/DMSans-Medium.ttf"),
            include_bytes!("../assets/fonts/DMSans-Regular.ttf"),
        ],
    ),
    (
        "googlesansflex",
        [
            include_bytes!("../assets/fonts/GoogleSansFlex-Regular.ttf"),
            include_bytes!("../assets/fonts/GoogleSansFlex-SemiBold.ttf"),
            include_bytes!("../assets/fonts/GoogleSansFlex-Bold.ttf"),
            include_bytes!("../assets/fonts/GoogleSansFlex-Medium.ttf"),
            include_bytes!("../assets/fonts/GoogleSansFlex-Regular.ttf"),
        ],
    ),
    (
        "figtree",
        [
            include_bytes!("../assets/fonts/Figtree-Regular.ttf"),
            include_bytes!("../assets/fonts/Figtree-SemiBold.ttf"),
            include_bytes!("../assets/fonts/Figtree-ExtraBold.ttf"),
            include_bytes!("../assets/fonts/Figtree-Medium.ttf"),
            include_bytes!("../assets/fonts/Figtree-Regular.ttf"),
        ],
    ),
    (
        "instrumentsans",
        [
            include_bytes!("../assets/fonts/InstrumentSans-Regular.ttf"),
            include_bytes!("../assets/fonts/InstrumentSans-SemiBold.ttf"),
            include_bytes!("../assets/fonts/InstrumentSans-SemiBold.ttf"),
            include_bytes!("../assets/fonts/InstrumentSans-Medium.ttf"),
            include_bytes!("../assets/fonts/InstrumentSans-Regular.ttf"),
        ],
    ),
];

/// Lucide glyph codepoints matching the bundled `lucide.ttf` font.
#[allow(dead_code)]
pub mod icon {
    pub const HOUSE: char = '\u{e0f5}';
    pub const COMPASS: char = '\u{e09b}';
    pub const LIBRARY: char = '\u{e100}';
    pub const SEARCH: char = '\u{e151}';
    pub const CHEVRON_LEFT: char = '\u{e06e}';
    pub const CHEVRON_RIGHT: char = '\u{e06f}';
    pub const CHEVRON_UP: char = '\u{e070}';
    pub const CHEVRON_DOWN: char = '\u{e06d}';
    pub const PLAY: char = '\u{e13c}';
    pub const PAUSE: char = '\u{e12e}';
    pub const SKIP_BACK: char = '\u{e15f}';
    pub const SKIP_FORWARD: char = '\u{e160}';
    pub const SHUFFLE: char = '\u{e15e}';
    pub const REPEAT: char = '\u{e146}';
    pub const REPEAT_1: char = '\u{e1fd}';
    pub const VOLUME_2: char = '\u{e1ab}';
    pub const VOLUME_1: char = '\u{e1aa}';
    pub const VOLUME_X: char = '\u{e1ac}';
    pub const HEART: char = '\u{e0f2}';
    pub const THUMBS_DOWN: char = '\u{e189}';
    pub const LIST_MUSIC: char = '\u{e2e0}';
    pub const MONITOR_SPEAKER: char = '\u{e210}';
    pub const MIC_VOCAL: char = '\u{e349}';
    pub const X: char = '\u{e1b2}';
    pub const HISTORY: char = '\u{e1f5}';
    pub const TRASH_2: char = '\u{e18e}';
    pub const ELLIPSIS_VERTICAL: char = '\u{e0b7}';
    pub const LIST_PLUS: char = '\u{e23f}';
    pub const LIST_MINUS: char = '\u{e23e}';
    pub const LIST_CHECKS: char = '\u{e1d0}';
    pub const RADIO: char = '\u{e142}';
    pub const DISC_3: char = '\u{e494}';
    pub const USER: char = '\u{e19f}';
    pub const SETTINGS: char = '\u{e154}';
    pub const LOG_OUT: char = '\u{e10e}';
    pub const MUSIC: char = '\u{e122}';
    pub const SPARKLES: char = '\u{e412}';
    pub const CHECK: char = '\u{e06c}';
    pub const CIRCLE_USER: char = '\u{e461}';
    pub const EXPAND: char = '\u{e21a}';
    pub const SHRINK: char = '\u{e220}';
    pub const UPLOAD: char = '\u{e19e}';
    pub const USERS: char = '\u{e1a4}';
    pub const COPY: char = '\u{e09e}';
    pub const LINK: char = '\u{e102}';
    pub const HEADPHONES: char = '\u{e0f1}';
    pub const DOWNLOAD: char = '\u{e0b2}';
    pub const FOLDER_OPEN: char = '\u{e247}';
    pub const PIN: char = '\u{e259}';
    pub const PIN_OFF: char = '\u{e2b6}';
    pub const MAXIMIZE_2: char = '\u{e113}';
    pub const MINIMIZE_2: char = '\u{e11b}';
    pub const PICTURE_IN_PICTURE_2: char = '\u{e3af}';
    pub const PLUS: char = '\u{e13d}';
}

static SEMIBOLD: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("semibold".into()));
static BOLD: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("bold".into()));
static MEDIUM: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("medium".into()));
static LIGHT: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("light".into()));
static EXTRABOLD: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("extrabold".into()));
static ICONS: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("icons".into()));

#[cfg(windows)]
static SYS_FONTS_CACHE: OnceLock<Vec<(&'static str, Arc<FontData>)>> = OnceLock::new();
#[cfg(windows)]
static CASCADIA_CACHE: OnceLock<Option<Arc<FontData>>> = OnceLock::new();

#[cfg(windows)]
fn windir_fonts_dir() -> std::path::PathBuf {
    let base = std::env::var_os("WINDIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    base.join("Fonts")
}

#[cfg(windows)]
fn cached_system_fonts() -> &'static [(&'static str, Arc<FontData>)] {
    SYS_FONTS_CACHE.get_or_init(|| {
        let dir = windir_fonts_dir();
        let mut loaded = Vec::new();
        for (k, file) in [
            ("sys_segoe", "segoeui.ttf"),
            ("sys_sym", "seguisym.ttf"),
            ("sys_ja", "YuGothM.ttc"),
            ("sys_zh", "msyh.ttc"),
            ("sys_ko", "malgun.ttf"),
            ("sys_emoji", "seguiemj.ttf"),
        ] {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                loaded.push((k, Arc::new(FontData::from_owned(bytes))));
            }
        }
        loaded
    })
}

#[cfg(windows)]
fn cached_cascadia_mono() -> Option<Arc<FontData>> {
    CASCADIA_CACHE
        .get_or_init(|| {
            std::fs::read(windir_fonts_dir().join("CascadiaMono.ttf"))
                .ok()
                .map(|bytes| Arc::new(FontData::from_owned(bytes)))
        })
        .clone()
}

fn lyric_key(name: &str) -> &'static str {
    match name.to_ascii_lowercase().replace(' ', "").as_str() {
        "dmsans" => "dmsans",
        "googlesansflex" | "googlesans" => "googlesansflex",
        "figtree" | "spotifymixuititle" | "spotifymix" | "circular" => "figtree",
        "switzer" | "instrumentsans" => "instrumentsans",
        _ => "inter",
    }
}

#[allow(dead_code)]
pub fn install(ctx: &egui::Context) {
    install_ui_font(ctx, "inter");
}

pub fn install_for_preset(ctx: &egui::Context, preset: &Preset) {
    let key = lyric_key(&preset.app.font);
    install_ui_font(ctx, key);
}

pub fn install_ui_font(ctx: &egui::Context, ui_key: &'static str) {
    // Font definitions belong to the context. A second window or test
    // context still needs its own icon family even with the same preset.
    let installed = egui::Id::unique("spitefy_installed_ui_font");
    if ctx.data(|data| data.get_temp::<&'static str>(installed)) == Some(ui_key) {
        return;
    }
    let mut defs = FontDefinitions::default();
    let egui_default = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    defs.font_data
        .insert("lucide".into(), Arc::new(FontData::from_static(LUCIDE)));
    defs.families
        .insert(ICONS.clone(), vec!["lucide".to_owned()]);

    // Optional system fallbacks for non-Latin scripts and color emoji (cached once across theme switches).
    let mut fallbacks = Vec::new();
    #[cfg(windows)]
    {
        for (k, font_data) in cached_system_fonts() {
            defs.font_data
                .insert((*k).to_owned(), Arc::clone(font_data));
            fallbacks.push((*k).to_owned());
        }
    }

    let mut seen_default = HashSet::new();
    for name in &egui_default {
        if name != "Ubuntu-Light" && seen_default.insert(name.clone()) {
            fallbacks.push(name.clone());
        }
    }

    let mut groups: Vec<(&'static str, [&'static [u8]; 5])> = vec![("inter", INTER)];
    groups.extend(LYRIC_FONTS.iter().copied());

    for (key, faces) in &groups {
        for (w, bytes) in faces.iter().enumerate() {
            let font_id = format!("{key}-{w}");
            defs.font_data
                .insert(font_id.clone(), Arc::new(FontData::from_static(bytes)));
            let mut chain = vec![font_id.clone()];
            if *key != "inter" {
                chain.push(format!("inter-{w}"));
            }
            chain.extend(fallbacks.iter().cloned());
            defs.families
                .insert(FontFamily::Name(font_id.clone().into()), chain.clone());

            if *key == ui_key {
                let target_family = match w {
                    0 => FontFamily::Proportional,
                    1 => SEMIBOLD.clone(),
                    2 => EXTRABOLD.clone(),
                    3 => MEDIUM.clone(),
                    _ => LIGHT.clone(),
                };
                defs.families.insert(target_family, chain.clone());
                let is_bold_weight = match *key {
                    "inter" | "figtree" => w == 1,
                    _ => w == 2,
                };
                if is_bold_weight {
                    defs.families.insert(BOLD.clone(), chain);
                }
            }
        }
        // Alias weight 5 (ExtraBold) for lyric fonts too.
        let bold_chain = defs.families[&FontFamily::Name(format!("{key}-2").into())].clone();
        defs.families
            .insert(FontFamily::Name(format!("{key}-5").into()), bold_chain);
    }

    if let Some(mono) = defs.families.get_mut(&FontFamily::Monospace) {
        #[cfg(windows)]
        if let Some(cascadia) = cached_cascadia_mono() {
            defs.font_data.insert("cascadia_mono".into(), cascadia);
            mono.insert(0, "cascadia_mono".to_owned());
        }
        for fb in &fallbacks {
            if !mono.contains(fb) {
                mono.push(fb.clone());
            }
        }
    }

    ctx.set_fonts(defs);
    ctx.data_mut(|data| data.insert_temp(installed, ui_key));
}

pub fn regular(size: f32) -> FontId {
    if crate::preset::active().app.all_bold {
        return bold(size);
    }
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    if crate::preset::active().app.all_bold {
        return bold(size);
    }
    FontId::new(size, SEMIBOLD.clone())
}

pub fn medium(size: f32) -> FontId {
    if crate::preset::active().app.all_bold {
        return bold(size);
    }
    FontId::new(size, MEDIUM.clone())
}

pub fn light_face(size: f32) -> FontId {
    if crate::preset::active().app.all_bold {
        return bold(size);
    }
    FontId::new(size, LIGHT.clone())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, BOLD.clone())
}

pub fn extra_bold(size: f32) -> FontId {
    FontId::new(size, EXTRABOLD.clone())
}

pub fn weighted(w: Weight, size: f32) -> FontId {
    match w {
        Weight::ExtraBold => extra_bold(size),
        Weight::Regular => regular(size),
        Weight::Semibold => semibold(size),
        Weight::Bold => bold(size),
        Weight::Medium => medium(size),
        Weight::Light => light_face(size),
    }
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// The line box includes leading and side bearings. Position the actual
/// painted pixels in the control, then snap once at the current display scale.
pub fn paint_centered(
    p: &egui::Painter,
    center: egui::Pos2,
    galley: Arc<egui::Galley>,
    color: Color32,
) {
    use egui::emath::GuiRounding as _;
    let bounds = galley.mesh_bounds;
    if bounds.is_positive() && bounds.is_finite() {
        let origin = (center - bounds.center().to_vec2()).round_to_pixels(p.pixels_per_point());
        p.galley_with_override_text_color(origin, galley, color);
    }
}

pub fn paint_icon(p: &egui::Painter, center: egui::Pos2, glyph: char, size: f32, color: Color32) {
    let galley = p.layout_no_wrap(glyph.to_string(), icon_font(size), color);
    paint_centered(p, center, galley, color);
}

/// Allocate a square slot so inline icons share the row center with nearby buttons.
pub fn inline_icon(ui: &mut egui::Ui, glyph: char, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size.ceil()), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect.center(), glyph, size, color);
    }
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, ICONS.clone())
}

pub fn lyric_font(name: &str, weight: Weight, size: f32) -> FontId {
    let key = lyric_key(name);
    let w = match weight {
        Weight::Regular => 0,
        Weight::Semibold => 1,
        Weight::Bold => 2,
        Weight::Medium => 3,
        Weight::Light => 4,
        Weight::ExtraBold => 5,
    };
    FontId::new(size, FontFamily::Name(format!("{key}-{w}").into()))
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

#[allow(dead_code)]
pub fn rich_weighted(text: impl Into<String>, w: Weight, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(weighted(w, size)).color(color)
}

pub fn rich_mono(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(mono(size)).color(color)
}
