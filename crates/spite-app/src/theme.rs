//! Visual design tokens, Light/Dark mode, FileTheme (`theme.conf`),
//! dynamic "React to Cover" accent resolution, and motion curves.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Margin, Stroke, Visuals, vec2};

use crate::fonts;
use crate::preset::{self, Preset};

/// Native Spotify green default accent when idle or when no cover/override applies.
pub const SPOTIFY_GREEN: Color32 = Color32::from_rgb(30, 215, 96);

const BG_DARK: Color32 = Color32::from_rgb(12, 10, 14);
pub const TEXT_DARK: Color32 = Color32::from_rgb(242, 240, 245);
const TEXT_DIM_DARK: Color32 = Color32::from_rgb(178, 172, 186);
const TEXT_FAINT_DARK: Color32 = Color32::from_rgb(130, 124, 140);

const BG_LIGHT: Color32 = Color32::from_rgb(246, 244, 248);
const TEXT_LIGHT: Color32 = Color32::from_rgb(22, 20, 26);
const TEXT_DIM_LIGHT: Color32 = Color32::from_rgb(86, 82, 94);
const TEXT_FAINT_LIGHT: Color32 = Color32::from_rgb(124, 118, 132);

static LIGHT: AtomicBool = AtomicBool::new(false);
static TEXT_OVER: AtomicU32 = AtomicU32::new(0);
static DIM: AtomicU32 = AtomicU32::new(u32::from_le_bytes(TEXT_DIM_DARK.to_array()));
static FADE: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32
static GLASS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0f32

pub const MENU_INSET: i8 = 6;
const SPEED: f32 = 0.65;

pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub fn set_mode(ctx: &egui::Context, is_light: bool) -> bool {
    let was = LIGHT.swap(is_light, Ordering::Relaxed);
    if was != is_light {
        ctx.global_style_mut(|s| s.visuals = visuals());
    }
    was
}

pub fn luma(c: Color32) -> f32 {
    0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32
}

pub fn bg() -> Color32 {
    filed(F_BACKGROUND).unwrap_or(if light() { BG_LIGHT } else { BG_DARK })
}

pub fn text() -> Color32 {
    if let Some(c) = filed(F_TEXT) {
        return c;
    }
    if light() {
        return TEXT_LIGHT;
    }
    match TEXT_OVER.load(Ordering::Relaxed) {
        0 => TEXT_DARK,
        v => {
            let [r, g, b, a] = v.to_le_bytes();
            Color32::from_rgba_premultiplied(r, g, b, a)
        }
    }
}

pub fn text_dim() -> Color32 {
    if let Some(c) = filed(F_TEXT_DIM) {
        return c;
    }
    if light() {
        return TEXT_DIM_LIGHT;
    }
    let [r, g, b, a] = DIM.load(Ordering::Relaxed).to_le_bytes();
    Color32::from_rgba_premultiplied(r, g, b, a)
}

pub fn text_faint() -> Color32 {
    filed(F_TEXT_FAINT).unwrap_or(if light() {
        TEXT_FAINT_LIGHT
    } else {
        TEXT_FAINT_DARK
    })
}

#[allow(dead_code)]
pub fn on_text() -> Color32 {
    match filed(F_TEXT) {
        Some(t) => {
            if luma(t) > 140.0 {
                Color32::from_gray(15)
            } else {
                Color32::WHITE
            }
        }
        None if light() => Color32::WHITE,
        None => Color32::from_gray(15),
    }
}

pub fn surface_fill() -> Color32 {
    filed(F_SURFACE).unwrap_or(if light() {
        Color32::from_rgb(252, 251, 253)
    } else {
        Color32::from_rgb(28, 24, 32)
    })
}

#[allow(dead_code)]
pub fn menu_fill() -> Color32 {
    if let Some(c) = filed(F_MENU) {
        return c;
    }
    if light() {
        return Color32::WHITE;
    }
    let look = &preset::active().app;
    let alpha = if look.glass.menu.is_some() && crate::shader::glass_ready() {
        look.menu_look.alpha
    } else {
        look.menu_look.alpha.max(0.88)
    };
    let color = preset::hex(&look.menu_color)
        .filter(|c| {
            alpha >= look.menu_look.alpha.max(0.6)
                || c.r() as u32 + c.g() as u32 + c.b() as u32 <= 380
        })
        .unwrap_or(Color32::from_rgb(38, 34, 42));
    with_alpha(color, alpha)
}

pub fn menu_fill_solid() -> Color32 {
    if let Some(c) = filed(F_MENU) {
        return c;
    }
    if light() {
        return Color32::WHITE;
    }
    let look = &preset::active().app;
    let color = preset::hex(&look.menu_color).unwrap_or(Color32::from_rgb(38, 34, 42));
    with_alpha(color, look.menu_look.alpha.max(0.88))
}

#[allow(dead_code)]
pub fn menu_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::popup(style).fill(menu_fill())
}

// ------------------------------------------------------------------ Glass & color math

fn glass_scale() -> f32 {
    f32::from_bits(GLASS.load(Ordering::Relaxed))
}

fn glass_at(a: f32) -> Color32 {
    let a = (a.clamp(0.0, 1.0) * 255.0) as u8;
    if light() {
        Color32::from_black_alpha(a)
    } else {
        Color32::from_white_alpha(a)
    }
}

pub fn glass(a: f32) -> Color32 {
    glass_at(a * glass_scale().max(1.0))
}

pub fn shade(a: f32) -> Color32 {
    Color32::from_black_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
}

pub fn panel(a: f32) -> Color32 {
    if light() {
        Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
    } else {
        shade(a)
    }
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        l(a.r(), b.r()),
        l(a.g(), b.g()),
        l(a.b(), b.b()),
        l(a.a(), b.a()),
    )
}

#[allow(dead_code)]
pub fn over(fg: Color32, bg: Color32) -> Color32 {
    let k = 1.0 - fg.a() as f32 / 255.0;
    let c = |f: u8, b: u8| (f as f32 + b as f32 * k).round().min(255.0) as u8;
    Color32::from_rgb(c(fg.r(), bg.r()), c(fg.g(), bg.g()), c(fg.b(), bg.b()))
}

fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn on_fill(fill: Color32) -> Color32 {
    let dark = Color32::from_gray(15);
    if contrast(dark, fill) > contrast(Color32::WHITE, fill) {
        dark
    } else {
        Color32::WHITE
    }
}

pub fn deepen(c: Color32, bg: Color32, ratio: f32) -> Color32 {
    if contrast(c, bg) >= ratio {
        return c;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..8 {
        let mid = (lo + hi) / 2.0;
        if contrast(lerp_color(c, Color32::BLACK, mid), bg) >= ratio {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lerp_color(c, Color32::BLACK, hi)
}

// ------------------------------------------------------------------ Appearance & System Accent

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_key(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|a| a.key() == s.trim())
            .unwrap_or_default()
    }

    pub fn is_light(self, ctx: &egui::Context) -> bool {
        match self {
            Self::Light => true,
            Self::Dark => false,
            Self::System => {
                system_light().unwrap_or_else(|| ctx.system_theme() == Some(egui::Theme::Light))
            }
        }
    }
}

#[cfg(windows)]
fn system_light() -> Option<bool> {
    static MODE: std::sync::Mutex<Option<(Instant, Option<bool>)>> = std::sync::Mutex::new(None);
    let mut cached = MODE.lock().unwrap();
    match *cached {
        Some((at, m)) if at.elapsed() < Duration::from_secs(2) => m,
        _ => {
            let m = read_light_preference(windows::core::w!("AppsUseLightTheme"));
            *cached = Some((Instant::now(), m));
            m
        }
    }
}

#[cfg(windows)]
pub(crate) fn read_light_preference(value: windows::core::PCWSTR) -> Option<bool> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        )
        .is_ok()
        .then_some(v != 0)
    }
}

#[cfg(not(windows))]
fn system_light() -> Option<bool> {
    None
}

pub fn system_accent() -> Option<Color32> {
    type Shades = Option<[Color32; 2]>;
    static ACCENT: std::sync::Mutex<Option<(Instant, Shades)>> = std::sync::Mutex::new(None);
    let mut cached = ACCENT.lock().unwrap();
    let shades = match *cached {
        Some((at, c)) if at.elapsed() < Duration::from_secs(2) => c,
        _ => {
            let c = read_system_accent();
            *cached = Some((Instant::now(), c));
            c
        }
    };
    shades.map(|[dark, light_shade]| if light() { light_shade } else { dark })
}

#[cfg(windows)]
fn read_system_accent() -> Option<[Color32; 2]> {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
    };
    use windows::core::w;
    unsafe {
        let mut palette = [0u8; 32];
        let mut size = palette.len() as u32;
        let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
        if RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(palette.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .is_ok()
            && size >= 20
        {
            return Some([
                Color32::from_rgb(palette[4], palette[5], palette[6]),
                Color32::from_rgb(palette[16], palette[17], palette[18]),
            ]);
        }
        let mut abgr = 0u32;
        let mut size = 4u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut abgr as *mut u32 as *mut _),
            Some(&mut size),
        )
        .is_ok()
        .then(|| {
            [
                Color32::from_rgb(abgr as u8, (abgr >> 8) as u8, (abgr >> 16) as u8),
                Color32::from_rgb(abgr as u8, (abgr >> 8) as u8, (abgr >> 16) as u8),
            ]
        })
    }
}

#[cfg(not(windows))]
fn read_system_accent() -> Option<[Color32; 2]> {
    None
}

// ------------------------------------------------------------------ FileTheme (theme.conf)

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct FileTheme {
    pub accent: Option<Color32>,
    pub background: Option<Color32>,
    pub surface: Option<Color32>,
    pub menu: Option<Color32>,
    pub text: Option<Color32>,
    pub text_dim: Option<Color32>,
    pub text_faint: Option<Color32>,
}

fn parse_accent(s: &str) -> Option<Color32> {
    preset::hex(&format!(
        "#{}",
        s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .trim_start_matches('#')
    ))
}

fn decode_text(bytes: &[u8]) -> String {
    match bytes {
        [0xff, 0xfe, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

impl FileTheme {
    pub fn parse(s: &str) -> Self {
        let mut t = Self::default();
        for line in s
            .lines()
            .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))
        {
            if line.starts_with('#') || line.starts_with("//") || line.starts_with(';') {
                continue;
            }
            let Some((name, value)) = line.split_once(['=', ':']) else {
                continue;
            };
            let Some(c) = parse_accent(value.trim().trim_matches(['"', '\'', ',', ';'])) else {
                continue;
            };
            let slot = match name
                .trim()
                .trim_matches(['"', '\''])
                .to_ascii_lowercase()
                .replace('_', "-")
                .as_str()
            {
                "accent" => &mut t.accent,
                "background" | "bg" => &mut t.background,
                "surface" => &mut t.surface,
                "menu" => &mut t.menu,
                "text" | "foreground" | "fg" => &mut t.text,
                "text-dim" | "aux-foreground" | "secondary" => &mut t.text_dim,
                "text-faint" | "faint" => &mut t.text_faint,
                _ => continue,
            };
            *slot = Some(c);
        }
        t
    }

    pub fn filled(mut self) -> Self {
        if let Some(bg) = self.background {
            let ink = self.text.unwrap_or(if luma(bg) > 140.0 {
                TEXT_LIGHT
            } else {
                TEXT_DARK
            });
            self.text = Some(ink);
            self.surface = self.surface.or(Some(lerp_color(bg, ink, 0.06)));
            self.menu = self.menu.or(Some(lerp_color(bg, ink, 0.11)));
            self.text_dim = self.text_dim.or(Some(lerp_color(ink, bg, 0.28)));
            self.text_faint = self.text_faint.or(Some(lerp_color(ink, bg, 0.5)));
        } else if let Some(ink) = self.text {
            let bg = if luma(ink) > 140.0 { BG_DARK } else { BG_LIGHT };
            self.text_dim = self.text_dim.or(Some(lerp_color(ink, bg, 0.28)));
            self.text_faint = self.text_faint.or(Some(lerp_color(ink, bg, 0.5)));
        }
        self
    }

    pub fn light(&self) -> Option<bool> {
        self.background.map(|bg| luma(bg) > 140.0)
    }

    pub fn mode(&self) -> Option<bool> {
        self.light().or(self.text.map(|t| luma(t) <= 140.0))
    }
}

const F_BACKGROUND: usize = 0;
const F_SURFACE: usize = 1;
const F_MENU: usize = 2;
const F_TEXT: usize = 3;
const F_TEXT_DIM: usize = 4;
const F_TEXT_FAINT: usize = 5;
static FILED: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
static FILED_MODE: AtomicU8 = AtomicU8::new(0);

fn filed(slot: usize) -> Option<Color32> {
    let v = FILED[slot].load(Ordering::Relaxed);
    if v == 0 {
        return None;
    }
    let mode = FILED_MODE.load(Ordering::Relaxed);
    if mode != 0 && (mode == 2) != light() {
        return None;
    }
    let [r, g, b, _] = v.to_le_bytes();
    Some(Color32::from_rgb(r, g, b))
}

pub fn set_file_theme(ctx: &egui::Context, t: FileTheme) {
    let t = t.filled();
    let slots = [
        t.background,
        t.surface,
        t.menu,
        t.text,
        t.text_dim,
        t.text_faint,
    ];
    let mode = match t.mode() {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    let mut changed = FILED_MODE.swap(mode, Ordering::Relaxed) != mode;
    for (slot, c) in FILED.iter().zip(slots) {
        let v = c.map_or(0, |c| u32::from_le_bytes([c.r(), c.g(), c.b(), 255]));
        changed |= slot.swap(v, Ordering::Relaxed) != v;
    }
    if changed {
        ctx.global_style_mut(|s| s.visuals = visuals());
    }
}

#[allow(dead_code)]
pub fn file_background() -> Option<Color32> {
    filed(F_BACKGROUND)
}

pub fn file_light() -> Option<bool> {
    if FILED[F_BACKGROUND].load(Ordering::Relaxed) == 0 {
        return None;
    }
    Some(FILED_MODE.load(Ordering::Relaxed) == 2)
}

pub fn file_theme(path: &Path) -> FileTheme {
    static THEME: std::sync::Mutex<Option<(Instant, FileTheme)>> = std::sync::Mutex::new(None);
    let mut cached = THEME.lock().unwrap();
    match *cached {
        Some((at, t)) if at.elapsed() < Duration::from_secs(2) => t,
        _ => {
            let t = std::fs::read(path)
                .map(|b| FileTheme::parse(&decode_text(&b)))
                .unwrap_or_default();
            *cached = Some((Instant::now(), t));
            t
        }
    }
}

pub fn ensure_theme_file(path: &Path, accent: Color32) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let body = format!(
        "# spitefy colours. One \"name = #rrggbb\" on each line.\n\
         # Save the file and the app follows within a couple of seconds.\n\
         \n\
         accent = {}\n\
         \n\
         text = {}\n\
         text-dim = {}\n\
         text-faint = {}\n\
         \n\
         # background = {}\n\
         # surface = #1c1820\n\
         # menu = #26222a\n",
        hex(accent),
        hex(TEXT_DARK),
        hex(TEXT_DIM_DARK),
        hex(TEXT_FAINT_DARK),
        hex(BG_DARK),
    );
    std::fs::write(path, body)
}

pub fn open_in_editor(path: &Path) {
    #[cfg(windows)]
    let res = std::process::Command::new("notepad").arg(path).spawn();
    #[cfg(not(windows))]
    let res = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = res {
        log::warn!("could not open theme file {}: {e}", path.display());
    }
}

// ------------------------------------------------------------------ Accent Resolution ("React to Cover")

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AccentSource {
    #[default]
    Theme,
    System,
    File,
}

impl AccentSource {
    pub const ALL: [Self; 3] = [Self::Theme, Self::System, Self::File];

    pub fn key(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::System => "system",
            Self::File => "file",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::System => "System",
            Self::File => "Theme file",
        }
    }

    pub fn from_key(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|a| a.key() == s.trim())
            .unwrap_or_default()
    }
}

/// Resolve the active UI accent:
/// - When `react_to_cover` is enabled AND a track cover accent is available, return that cover's accent.
/// - Otherwise (disabled, or nothing is playing), fall back cleanly to the selected accent source / preset accent.
pub fn resolve_accent(
    react_to_cover: bool,
    accent_source: AccentSource,
    preset: &Preset,
    cover_accent: Option<Color32>,
    file_accent: Option<Color32>,
) -> Color32 {
    if react_to_cover && let Some(cov) = cover_accent {
        return cov;
    }
    let fallback = preset::hex(&preset.accent).unwrap_or(SPOTIFY_GREEN);
    match accent_source {
        AccentSource::Theme => preset.accent(fallback),
        AccentSource::System => system_accent().unwrap_or(fallback),
        AccentSource::File => file_accent.unwrap_or(fallback),
    }
}

// ------------------------------------------------------------------ Corner radii & motion

pub fn card_radius() -> f32 {
    preset::active().app.card_radius.clamp(0.0, 40.0)
}

pub fn thumb_radius() -> f32 {
    preset::active().app.thumb_radius.clamp(0.0, 20.0)
}

pub fn panel_radius() -> u8 {
    preset::active().app.panel_radius.clamp(0.0, 32.0) as u8
}

pub fn menu_radius() -> u8 {
    let a = &preset::active().app;
    a.menu_radius
        .unwrap_or(a.panel_radius.max(12.0))
        .clamp(0.0, 32.0) as u8
}

#[allow(dead_code)]
pub fn menu_item_radius() -> f32 {
    (menu_radius() as f32 - MENU_INSET as f32).max(0.0)
}

#[allow(dead_code)]
pub fn menu_row_radius() -> f32 {
    preset::active()
        .app
        .menu_look
        .row_radius
        .map_or_else(menu_item_radius, |r| r.clamp(0.0, 32.0))
}

pub fn corner(px: f32) -> f32 {
    const BASE: f32 = 14.0;
    (px * menu_radius() as f32 / BASE).round().clamp(0.0, 32.0)
}

pub fn hover_k() -> f32 {
    preset::active().app.hover.clamp(0.0, 2.5)
}

fn fade() -> f32 {
    f32::from_bits(FADE.load(Ordering::Relaxed))
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[allow(dead_code)]
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn ease_back(t: f32) -> f32 {
    const C: f32 = 1.70158;
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + (C + 1.0) * u * u * u + C * u * u
}

fn eased(t: f32) -> f32 {
    if preset::active().app.controls.spring {
        ease_back(t)
    } else {
        ease_out(t)
    }
}

#[allow(dead_code)]
pub fn anim(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target: f32,
    secs: f32,
) -> f32 {
    ctx.animate_value_with_time(egui::Id::unique(id), target, secs * SPEED * fade())
}

pub fn anim_bool(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    secs: f32,
) -> f32 {
    eased(anim_bool_linear(ctx, id, on, secs))
}

pub fn anim_bool_linear(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    secs: f32,
) -> f32 {
    ctx.animate_bool_with_time(egui::Id::unique(id), on, secs * SPEED * fade())
}

#[allow(dead_code)]
pub fn anim_bool_soft(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    secs: f32,
) -> f32 {
    ease_in_out(ctx.animate_bool_with_time(egui::Id::unique(id), on, secs * SPEED * fade()))
}

#[allow(dead_code)]
pub fn anim_bool_timed(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    secs: f32,
) -> f32 {
    eased(ctx.animate_bool_with_time(egui::Id::unique(id), on, secs * SPEED))
}

// ------------------------------------------------------------------ Chrome & egui style

pub fn apply_chrome(ctx: &egui::Context, p: &Preset) {
    GLASS.store(p.chrome.glass.clamp(0.0, 2.5).to_bits(), Ordering::Relaxed);
    let dim = preset::hex(&p.app.text_dim).unwrap_or(TEXT_DIM_DARK);
    DIM.store(u32::from_le_bytes(dim.to_array()), Ordering::Relaxed);
    TEXT_OVER.store(
        preset::hex(&p.app.text_color).map_or(0, |c| u32::from_le_bytes(c.to_array())),
        Ordering::Relaxed,
    );
    FADE.store(
        p.app
            .ui_fade_secs
            .map_or(1.0, |s| (s / 0.18).clamp(0.3, 3.0))
            .to_bits(),
        Ordering::Relaxed,
    );
    fonts::install_for_preset(ctx, p);
    install_style(ctx);
}

pub fn install_style(ctx: &egui::Context) {
    ctx.options_mut(|o| o.sync_window_theme = false);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.spacing.menu_margin = Margin::same(MENU_INSET);
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.spacing.scroll.fade.strength = 0.0;
        s.spacing.scroll.kinetic.rubber_band = false;
        if preset::active().app.hide_scrollbars {
            let bar = &mut s.spacing.scroll;
            (
                bar.dormant_handle_opacity,
                bar.active_handle_opacity,
                bar.interact_handle_opacity,
            ) = (0.0, 0.0, 0.0);
            (
                bar.dormant_background_opacity,
                bar.active_background_opacity,
                bar.interact_background_opacity,
            ) = (0.0, 0.0, 0.0);
        }
        if let Some([w, a]) = preset::active().app.scrollbar {
            let bar = &mut s.spacing.scroll;
            bar.bar_width = w;
            (
                bar.dormant_handle_opacity,
                bar.active_handle_opacity,
                bar.interact_handle_opacity,
            ) = (a * 0.6, a, (a * 2.0).min(1.0));
        }

        s.text_styles
            .insert(egui::TextStyle::Body, fonts::regular(14.0));
        s.text_styles
            .insert(egui::TextStyle::Button, fonts::semibold(14.0));
        s.text_styles
            .insert(egui::TextStyle::Heading, fonts::bold(22.0));
        s.text_styles
            .insert(egui::TextStyle::Small, fonts::regular(12.0));
        s.animation_time = 0.18 * SPEED * fade();
        s.interaction.selectable_labels = false;
        s.visuals = visuals();
    });
}

fn visuals() -> Visuals {
    let p = preset::active();
    let mut v = if light() {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.panel_fill = bg();
    v.window_fill = surface_fill();
    v.extreme_bg_color = glass(0.08);
    v.override_text_color = Some(text());
    v.selection.bg_fill = with_alpha(SPOTIFY_GREEN, if light() { 0.3 } else { 0.45 });
    v.hyperlink_color = text();
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    let pr = CornerRadius::same(p.app.panel_radius.clamp(0.0, 32.0) as u8);
    v.window_corner_radius = pr;
    v.menu_corner_radius = CornerRadius::same(menu_radius());
    v.window_stroke = Stroke::new(
        1.0,
        if p.app.menu_border > 0.0 {
            with_alpha(
                if light() {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                },
                p.app.menu_border,
            )
        } else {
            glass(0.08)
        },
    );
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: shade(if light() { 0.16 } else { 0.5 }),
    };
    if let Some([y, blur, a]) = p.app.menu_look.shadow {
        v.popup_shadow = egui::epaint::Shadow {
            offset: [0, y as i8],
            blur: blur.min(255.0) as u8,
            spread: 0,
            color: shade(a),
        };
    }
    let r = CornerRadius::same(p.chrome.radius.clamp(2.0, 28.0) as u8);
    for (w, fill) in [
        (&mut v.widgets.inactive, glass(0.08)),
        (&mut v.widgets.hovered, glass(0.14)),
        (&mut v.widgets.active, glass(0.20)),
        (&mut v.widgets.open, glass(0.14)),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.corner_radius = r;
        w.fg_stroke.color = text();
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, glass(0.08));
    if let Some(c) = preset::hex(&p.app.scrollbar_color).filter(|_| !light()) {
        v.widgets.inactive.fg_stroke.color = c;
        v.widgets.hovered.fg_stroke.color = c;
        v.widgets.active.fg_stroke.color = c;
    }
    if let Some(i) = p.app.input {
        v.extreme_bg_color = glass(i.fill);
        v.text_edit_bg_color = Some(glass(i.fill));
        v.widgets.inactive.corner_radius = CornerRadius::same(i.radius.clamp(0.0, 28.0) as u8);
        if i.focus_px > 0.0 {
            v.selection.stroke = Stroke::new(
                i.focus_px,
                i.focus_white
                    .filter(|_| !light())
                    .map_or(p.accent(SPOTIFY_GREEN), |a| with_alpha(Color32::WHITE, a)),
            );
        }
    }
    v
}

// ------------------------------------------------------------------ Shared helpers

pub fn format_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn accent_fg(accent: Color32) -> Color32 {
    if light() {
        deepen(accent, bg(), 3.2)
    } else {
        accent
    }
}

pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) -> egui::Response {
    let fg = if light() {
        deepen(color, bg(), 4.5)
    } else {
        color
    };
    let fill = with_alpha(fg, 0.12);
    let border = with_alpha(fg, 0.45);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::semibold(11.0), fg);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 18.0, 26.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(13);
        ui.painter().rect_filled(rect, radius, fill);
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        fonts::paint_centered(ui.painter(), rect.center(), galley, fg);
    }
    response
}

/// Official vector Spotify green emblem for required Spotify content attribution.
pub fn draw_spotify_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center = rect.center();
    let r = size * 0.5;
    painter.circle_filled(center, r, SPOTIFY_GREEN);

    let dark = Color32::from_rgb(13, 13, 15);
    let stroke_w = (size * 0.11).max(1.2);
    for (y_off, half_w, arc) in [
        (-r * 0.24, r * 0.54, r * 0.12),
        (r * 0.04, r * 0.45, r * 0.10),
        (r * 0.30, r * 0.35, r * 0.08),
    ] {
        let mut pts = Vec::with_capacity(9);
        for step in 0..=8 {
            let t = (step as f32 / 8.0) * 2.0 - 1.0;
            let x = center.x + t * half_w;
            let y = center.y + y_off - (1.0 - t * t) * arc + t * (r * 0.05);
            pts.push(egui::pos2(x, y));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, dark)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_files_parse_and_fill() {
        let rgb = |v: u32| Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
        let t = FileTheme::parse(
            "# wallust\naccent = #e0af68\nbackground: \"#1a1b26\"\nforeground = c0caf5\naux_foreground = #a9b1d6\n",
        );
        assert_eq!(
            (t.accent, t.background, t.text, t.text_dim),
            (rgb(0xe0af68), rgb(0x1a1b26), rgb(0xc0caf5), rgb(0xa9b1d6))
        );
        let filled = t.filled();
        assert!(filled.surface.is_some() && filled.menu.is_some() && filled.text_faint.is_some());
        let l = FileTheme::parse("background = #fafafa").filled();
        assert_eq!((l.light(), l.text), (Some(true), Some(TEXT_LIGHT)));
    }

    #[test]
    fn react_to_cover_and_fallback_work() {
        let sp = preset::get("spitefy");
        let cover_col = Color32::from_rgb(220, 80, 120);
        let cover = Some(cover_col);
        // When React to Cover is on and art has an accent, cover wins.
        assert_eq!(
            resolve_accent(true, AccentSource::Theme, sp, cover, None),
            cover_col
        );
        // When React to Cover is on and nothing is playing, fall back cleanly to preset accent.
        assert_eq!(
            resolve_accent(true, AccentSource::Theme, sp, None, None),
            SPOTIFY_GREEN
        );
        // When React to Cover is off, cover is ignored and preset accent wins.
        assert_eq!(
            resolve_accent(false, AccentSource::Theme, sp, cover, None),
            SPOTIFY_GREEN
        );
        // File source overrides preset accent when React to Cover is off.
        let file_col = Color32::from_rgb(120, 180, 255);
        assert_eq!(
            resolve_accent(false, AccentSource::File, sp, cover, Some(file_col)),
            file_col
        );
    }

    #[test]
    fn deepening_and_contrast_pick_legible_colors() {
        let dark = Color32::from_gray(15);
        assert_eq!(on_fill(SPOTIFY_GREEN), dark);
        assert_eq!(on_fill(Color32::from_rgb(0x20, 0x20, 0x60)), Color32::WHITE);
        let cyan = Color32::from_rgb(0x67, 0xd9, 0xff);
        let deep = deepen(cyan, BG_LIGHT, 3.0);
        assert!(contrast(deep, BG_LIGHT) >= 3.0);
    }
}
