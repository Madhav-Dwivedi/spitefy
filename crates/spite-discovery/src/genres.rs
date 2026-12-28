//! Curated Genre & Mood browse cards for the empty Search discovery surface.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenreCardDef {
    pub slug: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub tag: &'static str,
    pub accent_rgb: [u8; 3],
}

pub const GENRE_BROWSE_CARDS: &[GenreCardDef] = &[
    GenreCardDef {
        slug: "lofi",
        title: "Lo-Fi & Chill",
        subtitle: "Warm beats for study and focus",
        tag: "lo-fi",
        accent_rgb: [108, 128, 214],
    },
    GenreCardDef {
        slug: "indie-rock",
        title: "Indie Rock",
        subtitle: "Guitars, hooks, and late-night anthems",
        tag: "indie rock",
        accent_rgb: [217, 94, 72],
    },
    GenreCardDef {
        slug: "synthwave",
        title: "Synthwave",
        subtitle: "Neon arpeggios and retro drives",
        tag: "synthwave",
        accent_rgb: [188, 72, 198],
    },
    GenreCardDef {
        slug: "hip-hop",
        title: "Hip-Hop",
        subtitle: "Classic bars and modern production",
        tag: "hip-hop",
        accent_rgb: [219, 146, 52],
    },
    GenreCardDef {
        slug: "electronic",
        title: "Electronic",
        subtitle: "House, UKG, techno, and IDM",
        tag: "electronic",
        accent_rgb: [46, 178, 166],
    },
    GenreCardDef {
        slug: "pop",
        title: "Pop",
        subtitle: "Chart favorites and crisp production",
        tag: "pop",
        accent_rgb: [224, 86, 142],
    },
    GenreCardDef {
        slug: "rnb",
        title: "R&B & Soul",
        subtitle: "Smooth grooves and velvet vocals",
        tag: "rnb",
        accent_rgb: [148, 92, 212],
    },
    GenreCardDef {
        slug: "jazz",
        title: "Jazz",
        subtitle: "Modal classics to modern nu-jazz",
        tag: "jazz",
        accent_rgb: [186, 134, 68],
    },
    GenreCardDef {
        slug: "metal",
        title: "Metal & Hard Rock",
        subtitle: "Heavy riffs and high-energy cuts",
        tag: "metal",
        accent_rgb: [168, 56, 62],
    },
    GenreCardDef {
        slug: "ambient",
        title: "Ambient",
        subtitle: "Spacious textures and deep calm",
        tag: "ambient",
        accent_rgb: [72, 144, 186],
    },
    GenreCardDef {
        slug: "focus",
        title: "Deep Focus",
        subtitle: "Instrumental flow with zero distractions",
        tag: "instrumental",
        accent_rgb: [64, 168, 118],
    },
    GenreCardDef {
        slug: "late-night",
        title: "Late Night",
        subtitle: "Moody after-hours tracks",
        tag: "dream pop",
        accent_rgb: [82, 92, 168],
    },
];

pub fn find_genre_card(slug: &str) -> Option<&'static GenreCardDef> {
    GENRE_BROWSE_CARDS
        .iter()
        .find(|c| c.slug.eq_ignore_ascii_case(slug.trim()))
}
