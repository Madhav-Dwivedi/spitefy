//! Data-driven theme presets embedded from `assets/themes/presets/<id>.json`,
//! ported from `grapedjuice/ytm-rs` (GPL-3.0).

use std::sync::OnceLock;

use egui::Color32;
use serde::Deserialize;

/// Id of spitefy's own default look, used when a saved theme is unset or missing.
pub const DEFAULT_ID: &str = "spitefy";

// ------------------------------------------------------------------ background

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgMode {
    Kawarp,
    #[default]
    CoverStatic,
    AccentGradient,
    Solid,
    CoverFullbleed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CoverLayer {
    pub opacity: f32,
    pub pulse_secs: f32,
    pub pulse: f32,
    pub rotate_secs: f32,
    pub brightness: Option<f32>,
    pub saturate: Option<f32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Overlay {
    pub color: String,
    pub alpha: f32,
    pub x: f32,
    pub y: f32,
    pub rx: f32,
    pub ry: f32,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            color: "white".into(),
            alpha: 0.1,
            x: 0.5,
            y: 0.5,
            rx: 0.5,
            ry: 0.5,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Background {
    pub mode: BgMode,
    pub solid: String,
    pub solid_light: String,
    pub intensity: f32,
    pub saturation: f32,
    pub speed: f32,
    pub scale: f32,
    pub np_dim: f32,
    pub page_dim: f32,
    pub reactive: f32,
    pub audio_speed: f32,
    pub scrim: f32,
    pub layer: Option<CoverLayer>,
    pub scrim_gradient: Option<[f32; 2]>,
    pub scrim_across: bool,
    pub overlays: Vec<Overlay>,
    pub crossfade_secs: f32,
    pub crossfade_delay: f32,
    pub beat_threshold: f32,
    pub auto_dim: f32,
    pub auto_dim_from: f32,
    pub dither: f32,
    pub blur_passes: u32,
    pub video_backdrop: bool,
    pub fade: [f32; 2],
    pub np_contrast: f32,
    pub fullbleed_fade: bool,
    pub video: VideoBackdrop,
    pub fullscreen_fullbleed: Option<f32>,
}

impl Background {
    #[allow(dead_code)]
    pub fn fullbleed(&self, fullscreen: bool) -> bool {
        self.mode == BgMode::CoverFullbleed || (fullscreen && self.fullscreen_fullbleed.is_some())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VideoBackdrop {
    pub saturation: Option<f32>,
    pub dither: Option<f32>,
    pub auto_dim: Option<f32>,
    pub blur_passes: Option<u32>,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            mode: BgMode::CoverStatic,
            solid: "#030303".into(),
            solid_light: String::new(),
            intensity: 1.0,
            saturation: 1.5,
            speed: 1.0,
            scale: 1.2,
            np_dim: 0.25,
            page_dim: 0.5,
            reactive: 1.0,
            audio_speed: 0.0,
            scrim: 0.0,
            layer: None,
            scrim_gradient: None,
            scrim_across: false,
            overlays: Vec::new(),
            crossfade_secs: 1.4,
            crossfade_delay: 0.0,
            beat_threshold: 0.0,
            auto_dim: 0.0,
            auto_dim_from: 0.0,
            dither: 0.006,
            blur_passes: 6,
            video_backdrop: false,
            fade: [0.4, 1.0],
            np_contrast: 1.0,
            fullbleed_fade: false,
            video: VideoBackdrop::default(),
            fullscreen_fullbleed: None,
        }
    }
}

// ------------------------------------------------------------------ lyrics

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAlign {
    #[default]
    Stock,
    Same,
    OnlyV1Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    Regular,
    Semibold,
    #[default]
    Bold,
    Medium,
    Light,
    ExtraBold,
}

#[allow(dead_code)]
impl Weight {
    pub const ALL: [Weight; 6] = [
        Weight::Light,
        Weight::Regular,
        Weight::Medium,
        Weight::Semibold,
        Weight::Bold,
        Weight::ExtraBold,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Weight::Light => "light",
            Weight::Regular => "regular",
            Weight::Medium => "medium",
            Weight::Semibold => "semibold",
            Weight::Bold => "bold",
            Weight::ExtraBold => "extra_bold",
        }
    }

    pub fn from_key(key: &str) -> Option<Weight> {
        Weight::ALL.into_iter().find(|w| w.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    #[default]
    Sweep,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Instrumental {
    #[default]
    Note,
    Dots,
    Ring,
    Glyph,
    Hidden,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Timing {
    pub frac: f32,
    pub secs: f32,
    pub delay: f32,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            frac: 0.0,
            secs: 0.2,
            delay: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WordBounce {
    pub lift: f32,
    pub scale: f32,
    pub secs: f32,
    pub settle: f32,
    pub spring: bool,
    pub dur_ratio: f32,
    pub side_em: f32,
    pub from_alpha: f32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LetterWave {
    pub on: bool,
    pub crest: f32,
    pub settle: f32,
    pub secs: f32,
    pub emphasis: f32,
    pub long_secs: f32,
    pub min_secs: f32,
    pub max_letters: usize,
    pub rest_scale: f32,
    pub glow_rem: f32,
}

impl Default for LetterWave {
    fn default() -> Self {
        Self {
            on: true,
            crest: 0.05,
            settle: 0.02,
            secs: 0.9,
            emphasis: 1.11,
            long_secs: 1.5,
            min_secs: 0.0,
            max_letters: 0,
            rest_scale: 1.0,
            glow_rem: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LyricStyle {
    pub agent_align: AgentAlign,
    pub weight: Weight,
    pub font: String,
    pub rem: f32,
    pub font_rem: Vec<[f32; 2]>,
    pub font_vw: Option<[f32; 3]>,
    pub fullscreen_scale: f32,
    pub line_height: f32,
    pub letter_spacing_em: f32,
    pub line_padding_rem: f32,
    pub padding_inline: [f32; 2],
    pub anchor: f32,
    pub fill: Fill,
    pub dim_alpha: f32,
    pub sung_color: String,
    pub agent_colors: Vec<String>,
    pub dim_from_agent: bool,
    pub past: Vec<[f32; 2]>,
    pub upcoming: Vec<[f32; 2]>,
    pub past_line_synced: Vec<[f32; 2]>,
    pub upcoming_line_synced: Vec<[f32; 2]>,
    pub past_dim_alpha: Option<f32>,
    pub past_color: String,
    pub opacity_transition: Timing,
    pub blur_transition: Timing,
    pub line_ease: Option<[f32; 4]>,
    pub past_opacity_transition: Option<Timing>,
    pub past_blur_transition: Option<Timing>,
    pub active_opacity_transition: Option<Timing>,
    pub active_blur_transition: Option<Timing>,
    pub pre_sharp_secs: f32,
    pub active_opacity_line_synced: Option<f32>,
    pub scroll_opacity: f32,
    pub scroll_scale: Option<f32>,
    pub hover_opacity: Option<f32>,
    pub hover_box: Option<[f32; 2]>,
    pub reveal_dim_alpha: Option<f32>,
    pub line_fade_secs: f32,
    pub hover_reveal: bool,
    pub hover_scale: Option<f32>,
    pub rest_scale: f32,
    pub active_scale: f32,
    pub scale_secs: f32,
    pub scale_ease: Option<[f32; 4]>,
    pub scale_exit_ease: Option<[f32; 4]>,
    pub line_enter: Option<[f32; 2]>,
    pub letter_wave: LetterWave,
    pub wobble: bool,
    pub wobble_secs: f32,
    pub word_bounce: Option<WordBounce>,
    pub word_rise_px: f32,
    pub word_rise_secs: f32,
    pub word_rest_scale: f32,
    pub word_gap_em: f32,
    pub word_shadow: Option<[f32; 2]>,
    pub active_alpha: f32,
    pub sweep_lead: f32,
    pub sweep_ratio: f32,
    pub glow_ratio: f32,
    pub glow_min_secs: f32,
    pub sung_fade: Option<[f32; 2]>,
    pub glow_color: String,
    pub glow_alpha: f32,
    pub long_glow_alpha: f32,
    pub glow_rem: f32,
    pub sweep_band: Vec<String>,
    pub sweep_band_width: f32,
    pub stroke_em: f32,
    pub stroke_color: String,
    pub background_em: f32,
    pub background_alpha: f32,
    pub background_weight: Weight,
    pub instrumental: Instrumental,
    pub instrumental_rem: Option<f32>,
    pub instrumental_breathe: Option<[f32; 3]>,
    pub instrumental_chip: Option<f32>,
    pub credits_alpha: [f32; 2],
    pub edge_fade: [f32; 2],
    pub balance: bool,
    pub font_vw_steps: Vec<[f32; 4]>,
    pub fullscreen_padding_rem: Option<f32>,
    pub aura: Option<[f32; 2]>,
    pub marker_px: Option<[f32; 4]>,
    pub line_exit: Option<[f32; 2]>,
    pub exit_fade: Option<[f32; 2]>,
    pub agent_glow: Vec<String>,
    pub aura_colors: Vec<String>,
    pub marker_colors: Vec<String>,
    pub active_glow: Option<[f32; 2]>,
    pub active_glow_colors: Vec<String>,
    pub hover_glow: Option<[f32; 2]>,
    pub column_overlays: Vec<Overlay>,
    pub rest_saturate: f32,
    pub scroll_curve: Option<[f32; 5]>,
    pub line_stagger: f32,
    pub hide_instrumental_only: bool,
    pub sweep_soft: Option<f32>,
    pub sweep_end: Option<[f32; 2]>,
    pub hover_dim_alpha: Option<f32>,
    pub hover_box_line: f32,
    pub hover_box_pop: Option<[f32; 2]>,
    pub marker_hover: f32,
    pub glow_ease: Option<[f32; 4]>,
    pub glow_fade_secs: f32,
    pub background_gap_em: f32,
    pub background_sung_alpha: Option<f32>,
    pub word_shadow_blur: f32,
    pub word_shadow_unsung: bool,
    pub padding_vw: Option<[f32; 3]>,
    pub line_padding_vh: Option<[f32; 3]>,
    pub padding_top: f32,
    pub fullscreen_inline: Option<[f32; 2]>,
    pub font_vw_full: Option<[f32; 3]>,
    pub credits_center: bool,
    pub credits_weight: Weight,
    pub credits_margin_rem: f32,
    pub instrumental_glow: f32,
    pub dot_em: Option<[f32; 2]>,
    pub ring_wave: bool,
    pub resume_look: [f32; 3],
    pub scroll_transition: Option<Timing>,
    pub scroll_opacity_transition: Option<Timing>,
    pub word_rise_ratio: f32,
    pub word_rest_em: f32,
    pub hover_unsung_alpha: Option<f32>,
    pub hover_glow_sung_only: bool,
    pub panel_reveal: bool,
    pub background_lit_alpha: Option<f32>,
    pub line_exit_by_side: bool,
    pub active_blur_from: Option<f32>,
    pub marker_colors_alt: Vec<String>,
    pub rest_saturate_far: Option<f32>,
    pub resume_height: Option<f32>,
    pub resume_text_px: Option<f32>,
    pub resume_black: bool,
    pub resume_shadow: Option<[f32; 3]>,
    pub resume_fullscreen: Option<[f32; 2]>,
    pub scroll_secs: f32,
    pub scroll_ease: [f32; 4],
    pub scroll_offset: f32,
    pub early_scroll: f32,
}

impl Default for LyricStyle {
    fn default() -> Self {
        Self {
            agent_align: AgentAlign::Stock,
            weight: Weight::Bold,
            font: "inter".into(),
            rem: 10.0,
            font_rem: vec![[0.0, 3.0]],
            font_vw: None,
            fullscreen_scale: 1.0,
            line_height: 1.333,
            letter_spacing_em: 0.0,
            line_padding_rem: 2.0,
            padding_inline: [0.0, 0.0],
            anchor: 0.37,
            fill: Fill::Sweep,
            dim_alpha: 0.3,
            sung_color: "white".into(),
            agent_colors: Vec::new(),
            dim_from_agent: false,
            past: Vec::new(),
            upcoming: Vec::new(),
            past_line_synced: Vec::new(),
            upcoming_line_synced: Vec::new(),
            past_dim_alpha: None,
            past_color: String::new(),
            opacity_transition: Timing::default(),
            blur_transition: Timing::default(),
            line_ease: None,
            past_opacity_transition: None,
            past_blur_transition: None,
            active_opacity_transition: None,
            active_blur_transition: None,
            pre_sharp_secs: 0.0,
            active_opacity_line_synced: None,
            scroll_opacity: 1.0,
            scroll_scale: None,
            hover_opacity: None,
            hover_box: None,
            reveal_dim_alpha: None,
            line_fade_secs: 0.33,
            hover_reveal: false,
            hover_scale: None,
            rest_scale: 0.95,
            active_scale: 1.0,
            scale_secs: 0.166,
            scale_ease: None,
            scale_exit_ease: None,
            line_enter: None,
            letter_wave: LetterWave::default(),
            wobble: true,
            wobble_secs: 1.0,
            word_bounce: None,
            word_rise_px: 0.0,
            word_rise_secs: 0.4,
            word_rest_scale: 1.0,
            word_gap_em: 0.0,
            word_shadow: None,
            active_alpha: 1.0,
            sweep_lead: 0.1,
            sweep_ratio: 1.6,
            glow_ratio: 1.2,
            glow_min_secs: 1.2,
            sung_fade: None,
            glow_color: "white".into(),
            glow_alpha: 0.5,
            long_glow_alpha: 0.5,
            glow_rem: 0.8,
            sweep_band: Vec::new(),
            sweep_band_width: 0.6,
            stroke_em: 0.0,
            stroke_color: String::new(),
            background_em: 0.75,
            background_alpha: 0.78,
            background_weight: Weight::Semibold,
            instrumental: Instrumental::Note,
            instrumental_rem: None,
            instrumental_breathe: None,
            instrumental_chip: None,
            credits_alpha: [0.2, 0.85],
            edge_fade: [0.0, 0.0],
            balance: false,
            font_vw_steps: Vec::new(),
            fullscreen_padding_rem: None,
            aura: None,
            marker_px: None,
            line_exit: None,
            exit_fade: None,
            agent_glow: Vec::new(),
            aura_colors: Vec::new(),
            marker_colors: Vec::new(),
            active_glow: None,
            active_glow_colors: Vec::new(),
            hover_glow: None,
            column_overlays: Vec::new(),
            rest_saturate: 1.0,
            scroll_curve: None,
            line_stagger: 0.05,
            hide_instrumental_only: false,
            sweep_soft: None,
            sweep_end: None,
            hover_dim_alpha: None,
            hover_box_line: 0.0,
            hover_box_pop: None,
            marker_hover: 0.0,
            glow_ease: None,
            glow_fade_secs: 0.0,
            background_gap_em: 0.1,
            background_sung_alpha: None,
            word_shadow_blur: 1.0,
            word_shadow_unsung: false,
            padding_vw: None,
            line_padding_vh: None,
            padding_top: 0.0,
            fullscreen_inline: None,
            font_vw_full: None,
            credits_center: false,
            credits_weight: Weight::Regular,
            credits_margin_rem: 0.0,
            instrumental_glow: 0.0,
            dot_em: None,
            ring_wave: false,
            resume_look: [10.0, 0.10, 0.2],
            scroll_transition: None,
            scroll_opacity_transition: None,
            word_rise_ratio: 0.0,
            word_rest_em: 0.0,
            hover_unsung_alpha: None,
            hover_glow_sung_only: false,
            panel_reveal: false,
            background_lit_alpha: None,
            line_exit_by_side: false,
            active_blur_from: None,
            marker_colors_alt: Vec::new(),
            rest_saturate_far: None,
            resume_height: None,
            resume_text_px: None,
            resume_black: false,
            resume_shadow: None,
            resume_fullscreen: None,
            scroll_secs: 0.75,
            scroll_ease: [0.86, 0.0, 0.2, 1.0],
            scroll_offset: 0.5,
            early_scroll: 0.54,
        }
    }
}

impl LyricStyle {
    pub fn font_px(&self, width: f32) -> f32 {
        if let Some([min_rem, vw, max_rem]) = self.font_vw {
            let scaled = (width * vw / 100.0).clamp(min_rem * self.rem, max_rem * self.rem);
            return scaled;
        }
        let mut chosen = self.font_rem.first().map_or(3.0, |s| s[1]);
        for &[min_w, rem] in &self.font_rem {
            if width >= min_w {
                chosen = rem;
            }
        }
        chosen * self.rem
    }

    #[allow(dead_code)]
    pub fn plain_size(&self) -> f32 {
        self.font_rem.first().map_or(3.0, |s| s[1]) * self.rem * 0.66
    }
}

// ------------------------------------------------------------------ cover and now playing

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Split,
    LyricsOnly,
    CoverHero,
    Corner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Rounded,
    Circle,
    Record,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CoverStyle {
    pub layout: Layout,
    pub side: Side,
    pub shape: Shape,
    pub radius: f32,
    pub radius_pct: Option<f32>,
    pub spin_secs: f32,
    pub spin_when_paused: bool,
    pub record_details: bool,
    pub brightness: f32,
    pub size: f32,
    pub size_vh: Option<f32>,
    pub max_px: Option<f32>,
    pub offset_vh: [f32; 2],
    pub shadow: f32,
    pub shadow_blur: f32,
    pub shadow_offset: f32,
    pub outline: [f32; 2],
    pub opacity: f32,
    pub max_frac: Option<f32>,
    pub shadow2: Option<[f32; 3]>,
    pub shadow3: Option<[f32; 3]>,
    pub shadow4: Option<[f32; 3]>,
    pub shadow5: Option<[f32; 3]>,
    pub open_slide: f32,
    pub open_fade: bool,
    pub overlay_gradient: Option<[f32; 2]>,
    pub fullscreen: Option<CoverFullscreen>,
    pub open_scale: f32,
    pub open_secs: f32,
    pub size_steps: Vec<[f32; 2]>,
    pub top_only: bool,
    pub padding: [f32; 2],
    pub disc_slide_secs: f32,
    pub hover_dim: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CoverFullscreen {
    pub radius: Option<f32>,
    pub size_vh: Option<f32>,
    pub max_px: Option<f32>,
    pub no_outline: bool,
    pub width_frac: Option<f32>,
    pub plain_shape: bool,
    pub padding: Option<[f32; 2]>,
    pub enter: Option<[f32; 2]>,
    pub leave: Option<[f32; 2]>,
    pub enter_shift_vh: f32,
    pub leave_shift_vh: f32,
    pub settle_fade: f32,
    pub shadow: Option<f32>,
    pub brightness: Option<f32>,
    pub corner_layout: bool,
    pub side: Option<Side>,
    pub layout: Option<Layout>,
    pub radius_pct: Option<f32>,
    pub top_only: bool,
}

impl CoverStyle {
    pub fn layout_in(&self, fullscreen: bool) -> Layout {
        self.fullscreen
            .filter(|_| fullscreen)
            .and_then(|f| f.layout)
            .unwrap_or(self.layout)
    }
}

impl Default for CoverStyle {
    fn default() -> Self {
        Self {
            layout: Layout::Split,
            side: Side::Left,
            shape: Shape::Rounded,
            radius: 3.0,
            radius_pct: None,
            spin_secs: 60.0,
            spin_when_paused: false,
            record_details: false,
            brightness: 1.0,
            size: 1.0,
            size_vh: None,
            max_px: None,
            offset_vh: [0.0, 0.0],
            shadow: 0.0,
            shadow_blur: 60.0,
            shadow_offset: 0.0,
            outline: [0.0, 0.0],
            opacity: 1.0,
            max_frac: None,
            shadow2: None,
            shadow3: None,
            shadow4: None,
            shadow5: None,
            open_slide: 0.0,
            open_fade: false,
            overlay_gradient: None,
            fullscreen: None,
            open_scale: 1.0,
            open_secs: 0.6,
            size_steps: Vec::new(),
            top_only: false,
            padding: [0.0, 0.0],
            disc_slide_secs: 0.0,
            hover_dim: 0.28,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NowPlayingStyle {
    pub title_align: Align,
    pub title_px: f32,
    pub artist_px: f32,
    pub title_lyric_font: bool,
    pub show_title: bool,
    pub info_card: bool,
    pub info_card_text_only: bool,
    pub show_video_switch: bool,
    pub video_radius: Option<f32>,
    pub switch: SwitchLook,
    pub title_alpha: f32,
    pub artist_alpha: f32,
    pub title_weight: Weight,
    pub artist_weight: Weight,
    pub title_card: Option<TitleCard>,
    pub info_card_look: [f32; 2],
    pub panel_frac: Option<[f32; 2]>,
    pub cover_controls: bool,
    pub video_lyrics: bool,
    pub video_max_frac: Option<f32>,
    pub no_lyrics_text: String,
    pub no_lyrics: NoLyrics,
    pub video_panel_frac: Option<[f32; 2]>,
    pub video_pill: bool,
    pub title_max_px: Option<f32>,
    pub title_shadow: Option<[f32; 2]>,
    pub cover_buttons: [f32; 3],
    pub fullscreen_cover_buttons: Option<[f32; 3]>,
    pub fullscreen_panel_frac: Option<f32>,
    pub fullscreen_padding: Option<[f32; 2]>,
    pub header_autohide: bool,
    pub cover_play_px: f32,
    pub cover_play_bare: bool,
    pub cover_progress: bool,
    pub fullscreen_progress_px: f32,
    pub title_edge_fade: f32,
    pub info_card_top: bool,
    pub info_card_margin: f32,
    pub info_card_weights: Option<[Weight; 2]>,
    pub fullscreen_title_weight: Option<Weight>,
    pub fullscreen_panel_inset: Option<[f32; 2]>,
    pub fullscreen_progress_radius: f32,
    pub cover_play_hover: f32,
    pub info_card_fullscreen_only: bool,
    pub fullscreen_show_title: Option<bool>,
    pub fullscreen_text_px: Option<[f32; 2]>,
    pub fullscreen_title_card: Option<TitleCard>,
}

#[allow(dead_code)]
impl NowPlayingStyle {
    pub fn shows_title(&self, fullscreen: bool) -> bool {
        self.fullscreen_show_title
            .filter(|_| fullscreen)
            .unwrap_or(self.show_title)
    }

    pub fn shows_info_card(&self, fullscreen: bool) -> bool {
        self.info_card && (fullscreen || !self.info_card_fullscreen_only)
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoLyrics {
    pub rem: f32,
    pub icon: bool,
    pub center_after: f32,
    pub stays: bool,
}

impl Default for NoLyrics {
    fn default() -> Self {
        Self {
            rem: 1.4,
            icon: false,
            center_after: -1.0,
            stays: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SwitchLook {
    pub back: Option<f32>,
    pub selected: Option<f32>,
    pub radius: Option<f32>,
    pub stroke: f32,
    pub back_black: bool,
    pub shadow: Option<[f32; 3]>,
    pub at_corner: bool,
    pub at_right: bool,
    pub plain: bool,
    pub y_offset_full: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TitleCard {
    pub fill: f32,
    pub stroke: f32,
    pub radius: f32,
    pub dashed: bool,
    pub shadow: Option<[f32; 3]>,
    pub attached: bool,
    pub pad: f32,
}

impl Default for NowPlayingStyle {
    fn default() -> Self {
        Self {
            title_align: Align::Center,
            title_px: 24.0,
            artist_px: 16.0,
            title_lyric_font: false,
            show_title: true,
            info_card: false,
            info_card_text_only: false,
            show_video_switch: true,
            video_radius: None,
            switch: SwitchLook::default(),
            title_alpha: 1.0,
            artist_alpha: 1.0,
            title_weight: Weight::Bold,
            artist_weight: Weight::Regular,
            title_card: None,
            info_card_look: [0.45, 14.0],
            panel_frac: None,
            cover_controls: false,
            video_lyrics: false,
            video_max_frac: None,
            no_lyrics_text: String::new(),
            no_lyrics: NoLyrics::default(),
            video_panel_frac: None,
            video_pill: false,
            title_max_px: None,
            title_shadow: None,
            cover_buttons: [44.0, 0.5, 1.0],
            fullscreen_cover_buttons: None,
            fullscreen_panel_frac: None,
            fullscreen_padding: None,
            header_autohide: false,
            cover_play_px: 76.0,
            cover_play_bare: false,
            cover_progress: false,
            fullscreen_progress_px: 0.0,
            title_edge_fade: 0.0,
            info_card_top: false,
            info_card_margin: 0.0,
            info_card_weights: None,
            fullscreen_title_weight: None,
            fullscreen_panel_inset: None,
            fullscreen_progress_radius: 0.0,
            cover_play_hover: 1.0,
            info_card_fullscreen_only: false,
            fullscreen_show_title: None,
            fullscreen_text_px: None,
            fullscreen_title_card: None,
        }
    }
}

// ------------------------------------------------------------------ player bar

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerBar {
    #[default]
    Docked,
    Floating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressAt {
    #[default]
    Top,
    Bottom,
    AboveTransport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayButton {
    #[default]
    Disc,
    Bare,
    Ghost,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeAt {
    #[default]
    Right,
    UnderTransport,
    AboveProgress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarLayout {
    #[default]
    SongLeft,
    SongMiddle,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Chrome {
    pub glass: f32,
    pub radius: f32,
    pub player_bar: PlayerBar,
    pub bar_height: f32,
    pub bar_radius: f32,
    pub bar_color: String,
    pub bar_margin: [f32; 2],
    pub bar_max_px: Option<f32>,
    pub progress_at: ProgressAt,
    pub progress_px: f32,
    pub progress_color: String,
    pub progress_radius: f32,
    pub progress_thumb: bool,
    pub play_button: PlayButton,
    pub hide_volume: bool,
    pub disc_secs: Option<f32>,
    pub thumb_disc_secs: Option<f32>,
    pub thumb_px: Option<f32>,
    pub thumb_radius: Option<f32>,
    pub bar_title_px: f32,
    pub bar_title_weight: Weight,
    pub bar_byline_px: f32,
    pub bar_byline_alpha: f32,
    pub bar_shadow: Option<[f32; 3]>,
    pub bar_border_alpha: Option<f32>,
    pub icon_scale: f32,
    pub icon_alpha: f32,
    pub progress_alpha: f32,
    pub progress_track: f32,
    pub progress_gradient: Vec<String>,
    pub time_weight: Weight,
    pub time_alpha: f32,
    pub bar_layout: BarLayout,
    pub bar_np_alpha: Option<f32>,
    pub bar_cover_alpha: f32,
    pub volume_on_hover: bool,
    pub byline_marquee: bool,
    pub marquee_fade: f32,
    pub bar_pad: Option<[f32; 2]>,
    pub transport_gap: f32,
    pub transport_scale: f32,
    pub play_scale: f32,
    pub side_alpha: f32,
    pub transport_shift: f32,
    pub track_block: Option<[f32; 2]>,
    pub time_at: TimeAt,
    pub like_on_hover: bool,
    pub like_hover_scale: f32,
    pub progress_inset: f32,
    pub progress_thumb_px: f32,
    pub progress_thumb_dot: bool,
    pub bar_np_border: bool,
    pub bar_np_no_edge: bool,
    pub bar_tint: Vec<String>,
    pub bar_tint_alpha: f32,
    pub bar_edge_color: String,
    pub bar_edge_top: bool,
    pub bar_docked_shadow: Option<[f32; 2]>,
    pub thumb_glow: Option<[f32; 2]>,
    pub thumb_glow_color: String,
    pub tip_fill: String,
    pub tip_text: String,
    pub progress_width_frac: Option<f32>,
    pub progress_thumb_color: String,
    pub progress_thumb_dot_color: String,
    pub progress_thumb_dot_frac: f32,
    pub progress_thumb_pill: Option<[f32; 2]>,
    pub marquee_secs: Option<f32>,
    pub transport_shift_frac: f32,
}

impl Default for Chrome {
    fn default() -> Self {
        Self {
            glass: 1.0,
            radius: 18.0,
            player_bar: PlayerBar::Docked,
            bar_height: 72.0,
            bar_radius: 18.0,
            bar_color: String::new(),
            bar_margin: [14.0, 14.0],
            bar_max_px: None,
            progress_at: ProgressAt::Top,
            progress_px: 3.0,
            progress_color: "accent".into(),
            progress_radius: 0.0,
            progress_thumb: true,
            play_button: PlayButton::Disc,
            hide_volume: false,
            disc_secs: None,
            thumb_disc_secs: None,
            thumb_px: None,
            thumb_radius: None,
            bar_title_px: 15.0,
            bar_title_weight: Weight::Semibold,
            bar_byline_px: 13.5,
            bar_byline_alpha: 1.0,
            bar_shadow: None,
            bar_border_alpha: None,
            icon_scale: 1.0,
            icon_alpha: 1.0,
            progress_alpha: 1.0,
            progress_track: 0.12,
            progress_gradient: Vec::new(),
            time_weight: Weight::Regular,
            time_alpha: 1.0,
            bar_layout: BarLayout::SongLeft,
            bar_np_alpha: None,
            bar_cover_alpha: 0.0,
            volume_on_hover: false,
            byline_marquee: false,
            marquee_fade: 0.0,
            bar_pad: None,
            transport_gap: 1.0,
            transport_scale: 1.0,
            play_scale: 1.0,
            side_alpha: 1.0,
            transport_shift: 0.0,
            track_block: None,
            time_at: TimeAt::Right,
            like_on_hover: false,
            like_hover_scale: 1.0,
            progress_inset: 0.0,
            progress_thumb_px: 7.0,
            progress_thumb_dot: false,
            bar_np_border: true,
            bar_np_no_edge: false,
            bar_tint: Vec::new(),
            bar_tint_alpha: 0.0,
            bar_edge_color: String::new(),
            bar_edge_top: false,
            bar_docked_shadow: None,
            thumb_glow: None,
            thumb_glow_color: String::new(),
            tip_fill: String::new(),
            tip_text: String::new(),
            progress_width_frac: None,
            progress_thumb_color: String::new(),
            progress_thumb_dot_color: String::new(),
            progress_thumb_dot_frac: 0.4,
            progress_thumb_pill: None,
            marquee_secs: None,
            transport_shift_frac: 0.0,
        }
    }
}

// ------------------------------------------------------------------ the rest of the app

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageBg {
    Same,
    Static,
    Accent,
    #[default]
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarStyle {
    Glass,
    #[default]
    Transparent,
    Solid,
    Floating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavStyle {
    #[default]
    Pill,
    Accent,
    Bar,
    Text,
    Inverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChipStyle {
    #[default]
    Pill,
    Outline,
    Accent,
    Tonal,
    Ghost,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppStyle {
    pub font: String,
    pub page_bg: PageBg,
    pub page_dim: Option<f32>,
    pub sidebar: SidebarStyle,
    pub sidebar_alpha: f32,
    pub sidebar_border: f32,
    pub bar_alpha: f32,
    pub bar_border: bool,
    pub nav: NavStyle,
    pub chip: ChipStyle,
    pub chip_radius: Option<f32>,
    pub card_radius: f32,
    pub card_fill: f32,
    pub card_stroke: f32,
    pub thumb_radius: f32,
    pub panel_radius: f32,
    pub menu_radius: Option<f32>,
    pub menu_border: f32,
    pub menu_color: String,
    pub hover: f32,
    pub text_dim: String,
    pub search_radius: f32,
    pub search_alpha: f32,
    pub search_border: f32,
    pub hide_scrollbars: bool,
    pub accent_controls: bool,
    pub sheet: Option<[f32; 2]>,
    pub all_bold: bool,
    pub controls: Controls,
    pub nav_item: NavItem,
    pub chip_look: ChipLook,
    pub card_look: CardLook,
    pub row_look: RowLook,
    pub menu_look: MenuLook,
    pub search_look: SearchLook,
    pub top_bar: TopBarLook,
    pub toast_look: ToastLook,
    pub toggle_look: ToggleLook,
    pub scrollbar: Option<[f32; 2]>,
    pub heading_px: f32,
    pub heading_weight: Weight,
    pub strap_alpha: f32,
    pub page_wash: Option<[f32; 2]>,
    pub page_wash_color: String,
    pub page_rise_px: f32,
    pub immersive_header: Option<f32>,
    pub header_title_px: f32,
    pub glass: GlassLook,
    pub morph_loader: bool,
    pub squircle: bool,
    pub scrollbar_color: String,
    pub scrollbar_home_hidden: bool,
    pub heading_tracking_em: f32,
    pub header_title_weight: Weight,
    pub header_image_alpha: Option<f32>,
    pub header_gradient: Option<[f32; 2]>,
    pub input: Option<InputLook>,
    pub dialog_bottom_line: bool,
    pub queue_upper: bool,
    pub queue_card: bool,
    pub np_solid: String,
    pub tabular_digits: bool,
    pub page_saturation: Option<f32>,
    pub page_contrast: f32,
    pub page_scale: Option<f32>,
    pub np_open_secs: f32,
    pub text_color: String,
    pub ui_fade_secs: Option<f32>,
    pub header_art_shadow: Option<[f32; 3]>,
    pub header_art_hover: f32,
    pub header_play_shadow: Option<[f32; 3]>,
    pub queue_look: QueueLook,
    pub top_songs_cols: u32,
    pub icons: std::collections::HashMap<String, VectorIcon>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputLook {
    pub fill: f32,
    pub radius: f32,
    pub focus_px: f32,
    pub focus_white: Option<f32>,
}

impl Default for InputLook {
    fn default() -> Self {
        Self {
            fill: 0.08,
            radius: 8.0,
            focus_px: 0.0,
            focus_white: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FocusRing {
    pub color: String,
    pub px: f32,
    pub inner_px: f32,
}

impl Default for FocusRing {
    fn default() -> Self {
        Self {
            color: "white".into(),
            px: 2.0,
            inner_px: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlassLook {
    pub top_bar: Option<[f32; 3]>,
    pub bar: Option<[f32; 3]>,
    pub menu: Option<[f32; 3]>,
    pub search_drop: Option<[f32; 3]>,
    pub toast: Option<[f32; 3]>,
    pub dialog: Option<[f32; 3]>,
    pub card_play: Option<[f32; 3]>,
    pub title_card: Option<[f32; 3]>,
    pub tabs: Option<[f32; 3]>,
    pub switch: Option<[f32; 3]>,
    pub resume: Option<[f32; 3]>,
    pub instrumental: Option<[f32; 3]>,
    pub search: Option<[f32; 3]>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Controls {
    pub idle_alpha: f32,
    pub ghost_outline: f32,
    pub press_scale: f32,
    pub hover_scale: f32,
    pub arrow_hover: Option<[f32; 2]>,
    pub button_fill: f32,
    pub button_hover: f32,
    pub accent_primary: bool,
    pub hover_border: f32,
    pub press_fill: f32,
    pub shadow: Option<[f32; 3]>,
    pub press_cards: f32,
    pub press_chips: f32,
    pub press_rows: f32,
    pub play_hover_scale: f32,
    pub focus: Option<FocusRing>,
    pub spring: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            idle_alpha: 1.0,
            ghost_outline: 0.0,
            press_scale: 0.9,
            hover_scale: 1.0,
            arrow_hover: None,
            button_fill: 0.10,
            button_hover: 0.08,
            accent_primary: false,
            hover_border: 0.0,
            press_fill: 0.0,
            shadow: None,
            press_cards: 1.0,
            press_chips: 1.0,
            press_rows: 1.0,
            play_hover_scale: 1.05,
            focus: None,
            spring: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NavItem {
    pub radius: Option<f32>,
    pub height: f32,
    pub hover: f32,
    pub selected: f32,
    pub slide: f32,
    pub rail: bool,
    pub rail_px: f32,
    pub rail_labels: bool,
    pub width: Option<f32>,
    pub press: f32,
    pub hide_divider: bool,
    pub scroll_fill: bool,
    pub side_margin: f32,
    pub playlists_label: String,
    pub playlists_plus: bool,
    pub cover_tint: Option<[f32; 2]>,
    pub selected_fill: String,
    pub bar_px: f32,
    pub rail_height: Option<f32>,
    pub hover_zoom: f32,
}

impl Default for NavItem {
    fn default() -> Self {
        Self {
            radius: None,
            height: 42.0,
            hover: 0.05,
            selected: 0.10,
            slide: 0.0,
            rail: false,
            rail_px: 76.0,
            rail_labels: false,
            width: None,
            press: 0.0,
            hide_divider: false,
            scroll_fill: false,
            side_margin: 0.0,
            playlists_label: String::new(),
            playlists_plus: false,
            cover_tint: None,
            selected_fill: String::new(),
            bar_px: 20.0,
            rail_height: None,
            hover_zoom: 1.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChipLook {
    pub height: f32,
    pub fill: Option<f32>,
    pub hover: Option<f32>,
    pub selected_fill: String,
    pub selected_alpha: f32,
    pub selected_text: String,
    pub weight: Weight,
    pub border: f32,
    pub selected_weight: Option<Weight>,
    pub segmented: Option<[f32; 3]>,
    pub hover_lift: f32,
    pub text_color: String,
}

impl Default for ChipLook {
    fn default() -> Self {
        Self {
            height: 34.0,
            fill: None,
            hover: None,
            selected_fill: String::new(),
            selected_alpha: 1.0,
            selected_text: String::new(),
            weight: Weight::Semibold,
            border: 0.0,
            selected_weight: None,
            segmented: None,
            hover_lift: 0.0,
            text_color: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CardLook {
    pub hover_scale: f32,
    pub shadow: Option<[f32; 3]>,
    pub title_px: f32,
    pub title_weight: Weight,
    pub subtitle_alpha: f32,
    pub image_zoom: f32,
    pub image_dim: f32,
    pub image_outline: f32,
    pub play_px: f32,
    pub play_alpha: f32,
    pub play_hover_accent: bool,
    pub shadow_rest: bool,
    pub lift_px: f32,
    pub play_ring: f32,
    pub play_hover_scale: f32,
    pub menu_hover_accent: bool,
    pub play_center: bool,
    pub play_bare: bool,
    pub play_color: String,
    pub play_glyph_color: String,
    pub play_hover_alpha: Option<f32>,
    pub play_glyph_px: f32,
}

impl Default for CardLook {
    fn default() -> Self {
        Self {
            hover_scale: 1.0,
            shadow: None,
            title_px: 14.5,
            title_weight: Weight::Semibold,
            subtitle_alpha: 1.0,
            image_zoom: 0.06,
            image_dim: 0.28,
            image_outline: 0.0,
            play_px: 44.0,
            play_alpha: 0.62,
            play_hover_accent: false,
            shadow_rest: false,
            lift_px: 0.0,
            play_ring: 0.0,
            play_hover_scale: 1.0,
            menu_hover_accent: false,
            play_center: false,
            play_bare: false,
            play_color: String::new(),
            play_glyph_color: String::new(),
            play_hover_alpha: None,
            play_glyph_px: 10.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RowLook {
    pub height: f32,
    pub thumb_px: f32,
    pub radius: f32,
    pub hover: f32,
    pub current: f32,
    pub current_color: String,
    pub current_bar: f32,
    pub separator: f32,
    pub hover_menu: bool,
    pub menu_dots_across: bool,
    pub hover_scale: f32,
    pub hover_border: f32,
    pub thumb_radius: Option<f32>,
    pub image_zoom: f32,
    pub image_dim: f32,
    pub pad: f32,
    pub byline_alpha: f32,
    pub hover_lift: f32,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorIcon {
    pub view: [f32; 2],
    #[serde(default)]
    pub origin: [f32; 2],
    pub d: String,
    #[serde(default)]
    pub flip: bool,
    #[serde(default)]
    pub stroke: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QueueLook {
    pub thumb_radius: Option<f32>,
    pub radius: Option<f32>,
    pub pad: Option<f32>,
    pub hover_border: Option<f32>,
    pub image_zoom: Option<f32>,
    pub image_dim: Option<f32>,
    pub side_pad: f32,
    pub current_gap: f32,
}

impl Default for RowLook {
    fn default() -> Self {
        Self {
            height: 48.0,
            thumb_px: 36.0,
            radius: 8.0,
            hover: 0.07,
            current: 0.07,
            current_color: String::new(),
            current_bar: 0.0,
            separator: 0.0,
            hover_menu: false,
            menu_dots_across: false,
            hover_scale: 1.0,
            hover_border: 0.0,
            thumb_radius: None,
            image_zoom: 0.0,
            image_dim: 0.5,
            pad: 8.0,
            byline_alpha: 1.0,
            hover_lift: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MenuLook {
    pub row_px: f32,
    pub hover: f32,
    pub alpha: f32,
    pub icon_right: bool,
    pub shadow: Option<[f32; 3]>,
    pub row_radius: Option<f32>,
    pub pop: Option<[f32; 2]>,
    pub item_slide: f32,
    pub separator: f32,
    pub min_px: f32,
    pub row_slide: f32,
    pub dialog_alpha: Option<f32>,
}

impl Default for MenuLook {
    fn default() -> Self {
        Self {
            row_px: 36.0,
            hover: 0.12,
            alpha: 1.0,
            icon_right: false,
            shadow: None,
            row_radius: None,
            pop: None,
            item_slide: 0.0,
            separator: 0.0,
            min_px: 260.0,
            row_slide: 0.0,
            dialog_alpha: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchLook {
    pub height: f32,
    pub max_px: f32,
    pub color: String,
    pub focus_color: String,
    pub focus_ring: f32,
    pub drop_radius: Option<f32>,
    pub accent_icon: bool,
    pub open_color: String,
    pub attached: bool,
    pub underline: bool,
    pub drop_ring: f32,
    pub item_radius: f32,
    pub drop_grow: bool,
    pub drop_alpha: Option<f32>,
}

impl Default for SearchLook {
    fn default() -> Self {
        Self {
            height: 42.0,
            max_px: 560.0,
            color: String::new(),
            focus_color: String::new(),
            focus_ring: 0.0,
            drop_radius: None,
            accent_icon: false,
            open_color: String::new(),
            attached: false,
            underline: false,
            drop_ring: 0.0,
            item_radius: 8.0,
            drop_grow: false,
            drop_alpha: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TopBarLook {
    pub capsule_px: Option<f32>,
    pub capsule: [f32; 2],
    pub band: Option<[f32; 2]>,
    pub band_color: String,
    pub band_on_scroll: bool,
    pub logo_color2: String,
    pub logo_in_bar: bool,
    pub logo_text: String,
    pub logo_color: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToastLook {
    pub color: String,
    pub alpha: f32,
    pub border: [f32; 2],
    pub radius: f32,
    pub secs: f32,
    pub text_color: String,
}

impl Default for ToastLook {
    fn default() -> Self {
        Self {
            color: String::new(),
            alpha: 1.0,
            border: [0.0, 0.0],
            radius: 12.0,
            secs: 4.1,
            text_color: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToggleLook {
    pub size: Option<[f32; 2]>,
    pub knob: Option<f32>,
    pub outline: bool,
    pub on_outline: bool,
    pub off_outline: Option<[f32; 2]>,
}

impl Default for AppStyle {
    fn default() -> Self {
        Self {
            font: "inter".into(),
            page_bg: PageBg::Solid,
            page_dim: None,
            sidebar: SidebarStyle::Transparent,
            sidebar_alpha: 0.28,
            sidebar_border: 0.0,
            bar_alpha: 1.0,
            bar_border: false,
            nav: NavStyle::Pill,
            chip: ChipStyle::Pill,
            chip_radius: None,
            card_radius: 3.0,
            card_fill: 0.0,
            card_stroke: 0.0,
            thumb_radius: 2.0,
            panel_radius: 8.0,
            menu_radius: None,
            menu_border: 0.0,
            menu_color: String::new(),
            hover: 1.0,
            text_dim: "#aaaaaa".into(),
            search_radius: 8.0,
            search_alpha: 0.09,
            search_border: 0.0,
            hide_scrollbars: false,
            accent_controls: false,
            sheet: None,
            all_bold: false,
            controls: Controls::default(),
            nav_item: NavItem::default(),
            chip_look: ChipLook::default(),
            card_look: CardLook::default(),
            row_look: RowLook::default(),
            menu_look: MenuLook::default(),
            search_look: SearchLook::default(),
            top_bar: TopBarLook::default(),
            toast_look: ToastLook::default(),
            toggle_look: ToggleLook::default(),
            scrollbar: None,
            heading_px: 24.0,
            heading_weight: Weight::Bold,
            strap_alpha: 1.0,
            page_wash: None,
            page_wash_color: String::new(),
            page_rise_px: 0.0,
            immersive_header: None,
            header_title_px: 40.0,
            glass: GlassLook::default(),
            morph_loader: false,
            squircle: false,
            scrollbar_color: String::new(),
            scrollbar_home_hidden: false,
            heading_tracking_em: 0.0,
            header_title_weight: Weight::Bold,
            header_image_alpha: None,
            header_gradient: None,
            input: None,
            dialog_bottom_line: false,
            queue_upper: false,
            queue_card: false,
            np_solid: String::new(),
            tabular_digits: false,
            page_saturation: None,
            page_contrast: 1.0,
            page_scale: None,
            np_open_secs: 0.42,
            text_color: String::new(),
            ui_fade_secs: None,
            header_art_shadow: None,
            header_art_hover: 1.0,
            header_play_shadow: None,
            queue_look: QueueLook::default(),
            top_songs_cols: 1,
            icons: Default::default(),
        }
    }
}

// ------------------------------------------------------------------ preset

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub creators: Vec<String>,
    pub blurb: String,
    pub source: String,
    pub background: Background,
    pub accent: String,
    pub lyrics: LyricStyle,
    pub cover: CoverStyle,
    pub now_playing: NowPlayingStyle,
    pub chrome: Chrome,
    pub app: AppStyle,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            creators: Vec::new(),
            blurb: String::new(),
            source: String::new(),
            background: Background::default(),
            accent: "#1ed760".into(),
            lyrics: LyricStyle::default(),
            cover: CoverStyle::default(),
            now_playing: NowPlayingStyle::default(),
            chrome: Chrome::default(),
            app: AppStyle::default(),
        }
    }
}

impl Preset {
    pub fn accent(&self, from_cover: Color32) -> Color32 {
        if self.accent == "system" {
            return crate::theme::system_accent().unwrap_or(from_cover);
        }
        hex(&self.accent).unwrap_or(from_cover)
    }

    pub fn solid(&self) -> Color32 {
        let dark = hex(&self.background.solid).unwrap_or_else(crate::theme::bg);
        if !crate::theme::light() {
            return dark;
        }
        hex(&self.background.solid_light).unwrap_or_else(|| derived_light(dark))
    }
}

fn derived_light(dark: Color32) -> Color32 {
    let tint = |c: u8| 243 + (c as u32 * 9 / 255) as u8;
    Color32::from_rgb(tint(dark.r()), tint(dark.g()), tint(dark.b()))
}

pub fn paint(name: &str, accent: Color32) -> Color32 {
    match name {
        "accent" | "cover" => accent,
        "white" | "" => Color32::WHITE,
        s => hex(s).unwrap_or(Color32::WHITE),
    }
}

pub fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/theme_presets.rs"));

pub fn all() -> &'static [Preset] {
    static ALL: OnceLock<Vec<Preset>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<Preset> = FILES
            .iter()
            .filter_map(|(file, json)| match serde_json::from_str::<Preset>(json) {
                Ok(p) => Some(p),
                Err(e) => {
                    log::error!("theme {file}: {e}");
                    None
                }
            })
            .collect();
        let rank = |p: &Preset| match p.id.as_str() {
            DEFAULT_ID => 0,
            "ytm-rs" => 1,
            "classic" => 2,
            _ => 3,
        };
        v.sort_by_key(|p| (rank(p), p.name.to_lowercase()));
        v
    })
}

#[allow(dead_code)]
pub fn get(id: &str) -> &'static Preset {
    let canonical = match id.trim() {
        "" | "default" | "obsidian" | "spite-fy" => DEFAULT_ID,
        other => other,
    };
    all()
        .iter()
        .find(|p| p.id == canonical)
        .unwrap_or(&all()[0])
}

static ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_active(id: &str) {
    let canonical = match id.trim() {
        "" | "default" | "obsidian" | "spite-fy" => DEFAULT_ID,
        other => other,
    };
    let i = all().iter().position(|p| p.id == canonical).unwrap_or(0);
    ACTIVE.store(i, std::sync::atomic::Ordering::Relaxed);
}

pub fn active() -> &'static Preset {
    &all()[ACTIVE
        .load(std::sync::atomic::Ordering::Relaxed)
        .min(all().len().saturating_sub(1))]
}

pub fn cover(id: &str) -> Option<&'static [u8]> {
    const COVERS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/theme_covers.rs"));
    COVERS.iter().find(|(k, _)| *k == id).map(|(_, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_presets_parse_cleanly() {
        let mut ids = std::collections::HashSet::new();
        for (file, json) in FILES {
            let p: Preset = serde_json::from_str(json).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!(p.id, *file, "{file}: id differs from file name");
            assert!(ids.insert(p.id.clone()), "duplicate id {}", p.id);
            assert!(
                !p.name.is_empty() && !p.creators.is_empty() && !p.blurb.is_empty(),
                "{file} lacks metadata"
            );
            assert!(
                matches!(p.accent.as_str(), "cover" | "system") || hex(&p.accent).is_some(),
                "{file} invalid accent {}",
                p.accent
            );
            for c in [&p.background.solid, &p.app.text_dim] {
                assert!(hex(c).is_some(), "{file}: bad color {c}");
            }
        }
        assert_eq!(all().len(), FILES.len());
        assert_eq!(all()[0].id, DEFAULT_ID);
        assert_eq!(get("obsidian").id, DEFAULT_ID);
        assert_eq!(get("").id, DEFAULT_ID);
        assert_eq!(get("nope").id, DEFAULT_ID);
        assert_eq!(get("apple-music").id, "apple-music");
    }

    #[test]
    fn themes_have_covers() {
        for p in all()
            .iter()
            .filter(|p| p.source != "ytm-rs" && p.source != "spitefy")
        {
            assert!(cover(&p.id).is_some(), "{} has no cover", p.id);
        }
    }

    #[test]
    fn weight_keys_round_trip() {
        for w in Weight::ALL {
            assert_eq!(Weight::from_key(w.key()), Some(w));
            assert_eq!(
                serde_json::from_str::<Weight>(&format!("\"{}\"", w.key())).ok(),
                Some(w)
            );
        }
        assert_eq!(Weight::from_key(""), None);
    }
}
