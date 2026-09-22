//! Locked M0–M1 design tokens. Source: Notion Design → Tokens.

use iced::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn from_prefers_dark(dark: bool) -> Self {
        if dark { Self::Dark } else { Self::Light }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub desk: Color,
    pub desk_elevated: Color,
    pub paper_editor: Color,
    pub paper_preview: Color,
    pub hairline: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_mute: Color,
    pub text_faint: Color,
    pub accent: Color,
    pub accent_on: Color,
    pub frozen: Color,
    pub frozen_bg: Color,
    pub danger: Color,
    /// Warning / amber (diagnostic underlines, drawer chips).
    pub warning: Color,
}

impl Palette {
    pub const LIGHT: Self = Self {
        desk: hex(0xE8, 0xE4, 0xDE),
        desk_elevated: hex(0xED, 0xE9, 0xE3),
        paper_editor: hex(0xF7, 0xF4, 0xEE),
        paper_preview: hex(0xFF, 0xFE, 0xFA),
        hairline: hex(0xC9, 0xC4, 0xBB),
        text_primary: hex(0x1C, 0x19, 0x17),
        text_secondary: hex(0x57, 0x53, 0x4E),
        text_mute: hex(0x78, 0x71, 0x6C),
        text_faint: hex(0xA8, 0xA2, 0x9E),
        accent: hex(0x0F, 0x5C, 0x61),
        accent_on: hex(0xF7, 0xF4, 0xEE),
        frozen: hex(0xA1, 0x62, 0x07),
        frozen_bg: hex(0xFE, 0xF3, 0xC7),
        danger: hex(0xB4, 0x23, 0x18),
        warning: hex(0xB4, 0x53, 0x09),
    };

    pub const DARK: Self = Self {
        desk: hex(0x1A, 0x1B, 0x1E),
        desk_elevated: hex(0x14, 0x15, 0x16),
        paper_editor: hex(0x23, 0x24, 0x28),
        paper_preview: hex(0x2A, 0x2B, 0x30),
        hairline: hex(0x3A, 0x3B, 0x40),
        text_primary: hex(0xE8, 0xE6, 0xE3),
        text_secondary: hex(0xA8, 0xA2, 0x9E),
        text_mute: hex(0x78, 0x71, 0x6C),
        text_faint: hex(0x57, 0x53, 0x4E),
        accent: hex(0x5B, 0xB8, 0xBE),
        accent_on: hex(0x1A, 0x1B, 0x1E),
        frozen: hex(0xFB, 0xBF, 0x24),
        frozen_bg: hex(0x42, 0x20, 0x06),
        danger: hex(0xF9, 0x70, 0x66),
        warning: hex(0xFB, 0xBF, 0x24),
    };

    pub fn for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Light => Self::LIGHT,
            Mode::Dark => Self::DARK,
        }
    }
}

pub const SPLIT_EDITOR: u16 = 55;
pub const SPLIT_PREVIEW: u16 = 45;
pub const PANE_MIN: f32 = 280.0;

pub const SIZE_TOPBAR: f32 = 44.0;
pub const SIZE_TABSTRIP: f32 = 32.0;
pub const SIZE_STATUS: f32 = 32.0;
pub const SIZE_PREVIEW_HEADER: f32 = 30.0;
pub const SPACE_WINDOW_INSET: f32 = 12.0;
pub const SPACE_EDITOR_PADDING: f32 = 28.0;
pub const RADIUS_CONTROL: f32 = 8.0;
pub const RADIUS_PAGE: f32 = 2.0;
pub const FONT_SIZE_UI: f32 = 13.0;
pub const FONT_SIZE_EDITOR: f32 = 15.0;

const fn hex(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}
