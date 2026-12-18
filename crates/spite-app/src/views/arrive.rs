//! Smooth staggered entrance offsets & fades for shelves and list items,
//! ported from `grapedjuice/ytm-rs` (GPL-3.0).

use egui::{Id, Ui};

use crate::theme;

const SHIFT_MAX: f32 = 10.0;
const STAGGER_SECS: f32 = 0.032;
const FADE_SECS: f32 = 0.24;

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Arrive {
    pub alpha: f32,
    pub y_offset: f32,
}

impl Default for Arrive {
    fn default() -> Self {
        Self {
            alpha: 1.0,
            y_offset: 0.0,
        }
    }
}

/// Computes `(alpha, y_offset)` for an item at `index` inside a page that opened at `page_changed_secs`.
pub fn step(ui: &Ui, page_changed_secs: f64, now_secs: f64, index: usize) -> Arrive {
    if page_changed_secs <= 0.0 {
        return Arrive::default();
    }
    let delay = (index.min(10) as f32) * STAGGER_SECS;
    let elapsed = (now_secs - page_changed_secs) as f32 - delay;
    if elapsed >= FADE_SECS {
        return Arrive::default();
    }
    if elapsed <= 0.0 {
        ui.ctx().request_repaint();
        return Arrive {
            alpha: 0.0,
            y_offset: SHIFT_MAX,
        };
    }
    ui.ctx().request_repaint();
    let t = theme::ease_out((elapsed / FADE_SECS).clamp(0.0, 1.0));
    Arrive {
        alpha: t,
        y_offset: SHIFT_MAX * (1.0 - t),
    }
}

/// Smooth animated boolean fade/slide helper scoped to an egui `Id`.
#[allow(dead_code)]
pub fn reveal(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, shown: bool, secs: f32) -> f32 {
    theme::anim_bool(ui.ctx(), Id::unique(id), shown, secs)
}
