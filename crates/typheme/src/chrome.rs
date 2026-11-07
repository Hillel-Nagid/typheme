//! Calm chrome built from rune-kit, tinted with Typheme's paper palette.

use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use typheme_ui::tokens::Palette;

pub fn shell_kit(dark: bool, palette: &Palette) -> Kit {
    let mut kit = Kit::neutral(dark);
    let colors = &mut kit.c;
    colors.page = palette.desk;
    colors.bg_deep = palette.desk;
    colors.layer_01 = palette.desk_elevated;
    colors.layer_02 = palette.desk;
    colors.bg_base = palette.paper_editor;
    colors.bg_button_neutral = palette.desk_elevated;
    colors.surface_base = palette.desk;
    colors.surface_raised = palette.paper_editor;
    colors.surface_raised_base = palette.paper_editor;
    colors.text_base = palette.text_primary;
    colors.text_strong = palette.text_primary;
    colors.std_text = palette.text_primary;
    colors.text_muted = palette.text_secondary;
    colors.text_weak = palette.text_secondary;
    colors.text_faint = palette.text_mute;
    colors.icon_base = palette.text_secondary;
    colors.icon_muted = palette.text_mute;
    colors.icon_faint = palette.text_mute;
    colors.border_muted = palette.hairline;
    colors.border_base = palette.hairline;
    colors.border_weak = palette.hairline;
    colors.std_border = palette.hairline;
    colors.bg_accent = palette.accent;
    colors.text_accent = palette.accent;
    colors.text_contrast = palette.accent_on;
    colors.submit_fg = palette.accent_on;
    colors.bg_icon_button_contrast = palette.accent;
    colors.border_focus = palette.accent;
    // Hover and press are a light accent wash, so a control shows color only while it is hot.
    colors.hover = palette.accent.alpha(0.10);
    colors.pressed = palette.accent.alpha(0.18);
    colors.danger.fg = palette.danger;
    colors.warning.fg = palette.warning;
    colors.warning.bg = palette.frozen_bg;
    colors.warning.icon = palette.frozen;
    kit
}

pub fn ghost(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
}

pub fn quiet(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
}

/// The accent fill at the same size as a ghost control, for the active choice.
pub fn marked(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
}

pub fn primary(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
}

/// Warm ink for a compact control. Preview uses [`bar_warm`] at the larger size.
#[allow(dead_code)]
pub fn warm(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Warning)
        .control_size(ControlSize::Small)
}

/// Preview-bar controls. Regular size so zoom, fit, and page nav are clickable.
pub fn bar_ghost(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
}

pub fn bar_marked(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
}

pub fn bar_warm(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Warning)
        .control_size(ControlSize::Regular)
}
