//! Rune presentation for Typheme.
//!
//! The editor engine (ropey + cosmic-text BiDi) stays in `typheme-editor`. This
//! crate turns that raster, and the preview page model, into something a Rune
//! view can paint.

pub mod commands;
pub mod editor_surface;
pub mod preview_model;
pub mod tokens;

pub use commands::{Command, first_command, matching_commands};
pub use editor_surface::{
    EditorSurface, gutter_width_for_lines, line_range_at, scroll_offset_for_rect, word_range_at,
};
pub use preview_model::PreviewModel;
pub use tokens::{Mode, PANE_MIN, Palette, SPACE_WINDOW_INSET};
