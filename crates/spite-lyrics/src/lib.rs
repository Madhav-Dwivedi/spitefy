//! Lyrics IR, TTML/LRC parsers, atomic disk cache, and Unison/LRCLib provider cascade.

pub mod cache;
pub mod lrc;
pub mod providers;
pub mod transliterate;
pub mod ttml;

use serde::{Deserialize, Serialize};

/// Granularity of timing available for a lyrics source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncKind {
    Syllable,
    Word,
    Line,
    Unsynced,
}

impl SyncKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Syllable => "Syllable",
            Self::Word => "Word",
            Self::Line => "Synced",
            Self::Unsynced => "Plain",
        }
    }
}

/// Origin provider for a fetched lyrics payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsProvider {
    Local,
    Unison,
    Lrclib,
}

impl LyricsProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Unison => "Unison",
            Self::Lrclib => "LRCLib",
        }
    }
}

/// Single timed word or syllable within a line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricWord {
    pub text: String,
    pub start_ms: u32,
    pub end_ms: u32,
    #[serde(default)]
    pub is_background: bool,
}

/// Single lyric line, optionally subdivided into timed words or syllables.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
    #[serde(default)]
    pub words: Vec<LyricWord>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub romanized: Option<String>,
    #[serde(default)]
    pub translation: Option<String>,
}

/// Normalized lyrics document ready for display or disk caching.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
    pub provider: LyricsProvider,
    pub sync_kind: SyncKind,
    pub lines: Vec<LyricLine>,
    #[serde(default)]
    pub offset_ms: i32,
}

impl Lyrics {
    /// Returns the index of the active line at `playhead_ms` (accounting for `offset_ms`).
    pub fn active_line_at(&self, playhead_ms: u32) -> Option<usize> {
        if self.sync_kind == SyncKind::Unsynced || self.lines.is_empty() {
            return None;
        }
        let adjusted = (playhead_ms as i64 + i64::from(self.offset_ms)).max(0) as u32;
        let mut active = None;
        for (idx, line) in self.lines.iter().enumerate() {
            if adjusted >= line.start_ms {
                active = Some(idx);
            } else {
                break;
            }
        }
        active
    }
}
