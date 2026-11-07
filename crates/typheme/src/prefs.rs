//! Session preferences (Edit › Preferences…). Defaults match Design handoff.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// `AppsUseLightTheme == 0` is Windows dark mode. Missing or `1` stays light.
pub fn dark_from_light_theme_flag(apps_use_light_theme: Option<u32>) -> bool {
    apps_use_light_theme == Some(0)
}

pub fn resolve_dark(preference: ThemePreference, os_dark: bool) -> bool {
    match preference {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::System => os_dark,
    }
}

/// The OS theme. `TYPHEME_DARK=1` overrides the detector so tests and the
/// screenshot harness can force a dark boot without a Windows session.
pub fn system_prefers_dark() -> bool {
    if let Ok(value) = std::env::var("TYPHEME_DARK") {
        return matches!(value.to_ascii_lowercase().as_str(), "1" | "dark" | "true");
    }
    static CACHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHED.get_or_init(detect_os_theme_dark)
}

fn detect_os_theme_dark() -> bool {
    if let Some(flag) = read_apps_use_light_theme() {
        return dark_from_light_theme_flag(Some(flag));
    }
    fallback_os_dark()
}

fn fallback_os_dark() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_interface_is_dark()
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        linux_color_scheme_is_dark()
    }
    #[cfg(all(windows, not(target_os = "macos")))]
    {
        false
    }
}

fn read_apps_use_light_theme() -> Option<u32> {
    #[cfg(windows)]
    {
        return read_windows_apps_use_light_theme();
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn read_windows_apps_use_light_theme() -> Option<u32> {
    use std::os::windows::ffi::OsStrExt;
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const ERROR_SUCCESS: i32 = 0;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    fn wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain([0])
            .collect()
    }
    unsafe {
        let mut key = 0isize;
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let name = wide("AppsUseLightTheme");
        let mut data = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut u8,
            &mut len,
        );
        let _ = RegCloseKey(key);
        (status == ERROR_SUCCESS).then_some(data)
    }
}

#[cfg(target_os = "macos")]
fn macos_interface_is_dark() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|text| text.to_ascii_lowercase().contains("dark"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn linux_color_scheme_is_dark() -> bool {
    if let Ok(output) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if text.contains("prefer-dark") {
            return true;
        }
        if text.contains("prefer-light") {
            return false;
        }
    }
    if let Ok(output) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if text.contains("dark") {
            return true;
        }
    }
    false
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
        assert!(prefs.follow_caret);
        assert_eq!(prefs.theme, ThemePreference::System);
        assert_eq!(prefs.recent_count, 12);
    }

    #[test]
    fn windows_dark_mode_is_not_assumed_light() {
        assert!(dark_from_light_theme_flag(Some(0)));
        assert!(!dark_from_light_theme_flag(Some(1)));
        assert!(!dark_from_light_theme_flag(None));
        assert!(resolve_dark(ThemePreference::System, true));
        assert!(!resolve_dark(ThemePreference::System, false));
        assert!(resolve_dark(ThemePreference::Dark, false));
        assert!(!resolve_dark(ThemePreference::Light, true));
    }
}
