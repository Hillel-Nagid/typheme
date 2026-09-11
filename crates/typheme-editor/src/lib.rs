//! Toolkit-agnostic editor controller. Canvas host lands in M0.1.

use ropey::Rope;

/// Logical document buffer. Caret, isolates, and draw-list come in M0.1.
#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
}

impl Buffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
        }
    }

    pub fn from_text(text: impl AsRef<str>) -> Self {
        Self {
            rope: Rope::from_str(text.as_ref()),
        }
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    pub fn as_text(&self) -> String {
        self.rope.to_string()
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

/// cosmic-text layout handle. Wired to the iced canvas in M0.1.
pub type LayoutFontSystem = cosmic_text::FontSystem;
