use serde::{Deserialize, Serialize};

/// Pure RGBA byte color so every UI client (Rune, GPUI, WebGPU, TUI) maps the same brand tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_f32_rgba(self) -> [f32; 4] {
        [
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            f32::from(self.a) / 255.0,
        ]
    }
}

/// AnchorGenius Inkwake visual tokens shared by every native client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InkwakePalette {
    pub paper: Rgba8,
    pub panel: Rgba8,
    pub sunk: Rgba8,
    pub ink: Rgba8,
    pub ink2: Rgba8,
    pub muted: Rgba8,
    pub line: Rgba8,
    pub line_soft: Rgba8,
    pub gold: Rgba8,
    pub gold_soft: Rgba8,
    pub sea: Rgba8,
    pub sea_soft: Rgba8,
    pub good: Rgba8,
    pub good_soft: Rgba8,
    pub warn: Rgba8,
    pub warn_soft: Rgba8,
    pub coral: Rgba8,
    pub coral_soft: Rgba8,
    pub primary_bg: Rgba8,
    pub primary_fg: Rgba8,
}

impl InkwakePalette {
    pub const fn light() -> Self {
        Self {
            paper: Rgba8::rgb(0xF7, 0xF4, 0xEC),
            panel: Rgba8::rgb(0xFF, 0xFD, 0xF7),
            sunk: Rgba8::rgb(0xEF, 0xEA, 0xDC),
            ink: Rgba8::rgb(0x0B, 0x1F, 0x3A),
            ink2: Rgba8::rgb(0x2B, 0x3D, 0x57),
            muted: Rgba8::rgb(0x4E, 0x5B, 0x70),
            line: Rgba8::rgb(0x0B, 0x1F, 0x3A),
            line_soft: Rgba8::rgba(0x0B, 0x1F, 0x3A, 38),
            gold: Rgba8::rgb(0xE8, 0xB0, 0x4B),
            gold_soft: Rgba8::rgb(0xFB, 0xEB, 0xC6),
            sea: Rgba8::rgb(0x1F, 0x5A, 0x87),
            sea_soft: Rgba8::rgb(0xDD, 0xE9, 0xF2),
            good: Rgba8::rgb(0x1E, 0x6B, 0x45),
            good_soft: Rgba8::rgb(0xDA, 0xEF, 0xE2),
            warn: Rgba8::rgb(0x8A, 0x4B, 0x14),
            warn_soft: Rgba8::rgb(0xF9, 0xE6, 0xC4),
            coral: Rgba8::rgb(0xB3, 0x26, 0x1E),
            coral_soft: Rgba8::rgb(0xFF, 0xE3, 0xDC),
            primary_bg: Rgba8::rgb(0x0B, 0x1F, 0x3A),
            primary_fg: Rgba8::rgb(0xF7, 0xF4, 0xEC),
        }
    }

    pub const fn dark() -> Self {
        Self {
            paper: Rgba8::rgb(0x06, 0x14, 0x23),
            panel: Rgba8::rgb(0x0C, 0x22, 0x38),
            sunk: Rgba8::rgb(0x0A, 0x1B, 0x2E),
            ink: Rgba8::rgb(0xF3, 0xEF, 0xE4),
            ink2: Rgba8::rgb(0xD5, 0xDD, 0xE7),
            muted: Rgba8::rgb(0xA3, 0xB4, 0xC7),
            line: Rgba8::rgb(0x4F, 0xA9, 0xCF),
            line_soft: Rgba8::rgba(0x62, 0xC7, 0xEA, 56),
            gold: Rgba8::rgb(0xF4, 0xC2, 0x5B),
            gold_soft: Rgba8::rgba(0xF4, 0xC2, 0x5B, 42),
            sea: Rgba8::rgb(0x62, 0xC7, 0xEA),
            sea_soft: Rgba8::rgba(0x62, 0xC7, 0xEA, 38),
            good: Rgba8::rgb(0x7F, 0xDC, 0xA8),
            good_soft: Rgba8::rgba(0x7F, 0xDC, 0xA8, 36),
            warn: Rgba8::rgb(0xF4, 0xC2, 0x5B),
            warn_soft: Rgba8::rgba(0xF4, 0xC2, 0x5B, 38),
            coral: Rgba8::rgb(0xFF, 0x8E, 0x7A),
            coral_soft: Rgba8::rgba(0xFF, 0x8E, 0x7A, 38),
            primary_bg: Rgba8::rgb(0xF4, 0xC2, 0x5B),
            primary_fg: Rgba8::rgb(0x0B, 0x1F, 0x3A),
        }
    }

    pub const fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }
}
