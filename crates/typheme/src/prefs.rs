//! Session preferences (Edit › Preferences…). Defaults match Design handoff.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EditorFont {
    #[default]
    SegoeUi,
    CascadiaMono,
    Consolas,
    SystemMono,
}

impl EditorFont {
    pub fn family_name(self) -> &'static str {
        match self {
            Self::SegoeUi => "Segoe UI",
            Self::CascadiaMono => "Cascadia Mono",
            Self::Consolas => "Consolas",
            Self::SystemMono => "monospace",
        }
    }

    pub const ALL: [Self; 4] = [
        Self::SegoeUi,
        Self::CascadiaMono,
        Self::Consolas,
        Self::SystemMono,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PrefsSection {
    #[default]
    Editor,
    Preview,
    Appearance,
    Typst,
    Files,
}

impl PrefsSection {
    pub const ALL: [Self; 5] = [
        Self::Editor,
        Self::Preview,
        Self::Appearance,
        Self::Typst,
        Self::Files,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    pub editor_font: EditorFont,
    pub editor_font_size: f32,
    pub line_height: f32,
    pub tab_width: u8,
    pub word_wrap: bool,
    pub show_line_numbers: bool,
    pub spellcheck: bool,
    pub spell_he: bool,
    pub spell_en: bool,
    pub theme: ThemePreference,
    pub preview_fit_width: bool,
    pub follow_caret: bool,
    pub typst_path_override: String,
    pub typst_install_updates: bool,
    pub autosave: bool,
    pub recent_count: usize,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            editor_font: EditorFont::SegoeUi,
            editor_font_size: 15.0,
            line_height: 1.45,
            tab_width: 4,
            word_wrap: true,
            show_line_numbers: true,
            spellcheck: false,
            spell_he: true,
            spell_en: true,
            theme: ThemePreference::System,
            preview_fit_width: true,
            follow_caret: true,
            typst_path_override: String::new(),
            typst_install_updates: false,
            autosave: true,
            recent_count: 12,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_handoff() {
        let prefs = Preferences::default();
        assert_eq!(prefs.editor_font, EditorFont::SegoeUi);
        assert!((prefs.editor_font_size - 15.0).abs() < f32::EPSILON);
        assert!(!prefs.spellcheck);
        assert!(prefs.show_line_numbers);
        assert_eq!(prefs.theme, ThemePreference::System);
        assert_eq!(prefs.recent_count, 12);
    }
}
