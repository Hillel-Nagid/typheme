use iced::theme::Palette as IcedPalette;
use iced::{Color, Theme};

use crate::tokens::{Mode, Palette};

pub fn iced_theme(mode: Mode) -> Theme {
    let palette = Palette::for_mode(mode);
    let name = match mode {
        Mode::Light => "Typheme Light",
        Mode::Dark => "Typheme Dark",
    };

    Theme::custom(
        name,
        IcedPalette {
            background: palette.desk,
            text: palette.text_primary,
            primary: palette.accent,
            success: palette.accent,
            warning: palette.warning,
            danger: palette.danger,
        },
    )
}

pub fn prefers_dark(theme: &Theme) -> bool {
    matches!(
        theme,
        Theme::Dark | Theme::Dracula | Theme::Nord | Theme::TokyoNight
    ) || is_custom_dark(theme)
}

fn is_custom_dark(theme: &Theme) -> bool {
    let bg = theme.palette().background;
    relative_luminance(bg) < 0.45
}

fn relative_luminance(color: Color) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
}
