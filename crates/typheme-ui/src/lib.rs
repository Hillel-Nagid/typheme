pub mod chrome;
pub mod editor_canvas;
pub mod preview_canvas;
pub mod theme;
pub mod tokens;

#[derive(Debug, Clone)]
pub enum Message {
    Chrome(chrome::Message),
    Editor(editor_canvas::Message),
    Preview(preview_canvas::Message),
}

pub use chrome::{
    Action as ChromeAction, Chrome, DiagRow, DrawerMode, MenuId, Message as ChromeMessage,
    TypstUpdateUi, find_bar, first_command, preferences_window, view as chrome_view,
};
pub use editor_canvas::{
    EDITOR_SCROLL_ID, EditorCanvas, Message as EditorMessage, scroll_offset_for_rect,
};
pub use preview_canvas::{Message as PreviewMessage, PREVIEW_SCROLL_ID, PreviewCanvas};
pub use theme::iced_theme;
pub use tokens::{Mode, PANE_MIN, Palette, SPACE_WINDOW_INSET};
