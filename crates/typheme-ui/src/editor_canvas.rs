use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::time::{Duration, Instant};

use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry, Path, Stroke};
use iced::widget::{Action, Canvas};
use iced::{Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme};

use typheme_editor::{Caret, Diagnostic, LayoutEngine, Selection, VisualDirection};

use crate::Message as AppMessage;
use crate::tokens::FONT_SIZE_EDITOR;

#[derive(Debug, Clone)]
pub enum Message {
    MoveTo {
        caret: Caret,
        extend: bool,
    },
    MoveVisual {
        direction: VisualDirection,
        extend: bool,
    },
    MoveVertical {
        lines: i32,
        extend: bool,
    },
    Select {
        anchor: usize,
        caret: Caret,
    },
    MoveWord {
        direction: i32,
        extend: bool,
    },
    MoveLineBoundary {
        end: bool,
        extend: bool,
    },
    MoveDocumentBoundary {
        end: bool,
        extend: bool,
    },
    Insert(String),
    Backspace,
    Delete,
    Undo,
    Redo,
    SelectAll,
    Copy,
    Cut,
    Paste,
    OpenFind,
}

#[derive(Debug, Default)]
pub struct State {
    focused: bool,
    dragging: bool,
    last_click_at: Option<Instant>,
    last_click_position: Option<Point>,
    click_count: u8,
}

pub struct EditorCanvas {
    text: String,
    selection: Selection,
    diagnostics: Vec<Diagnostic>,
    find_matches: Vec<Range<usize>>,
    color: Color,
    font_size: f32,
    engine: RefCell<LayoutEngine>,
    cache: Cache,
    last_width: Cell<f32>,
    last_height: Cell<f32>,
}

impl EditorCanvas {
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            selection: Selection::caret(0),
            diagnostics: Vec::new(),
            find_matches: Vec::new(),
            color,
            font_size: FONT_SIZE_EDITOR,
            engine: RefCell::new(LayoutEngine::new()),
            cache: Cache::new(),
            last_width: Cell::new(1.0),
            last_height: Cell::new(1.0),
        }
    }

    pub fn set_document(
        &mut self,
        text: impl Into<String>,
        selection: Selection,
        diagnostics: &[Diagnostic],
        find_matches: &[Range<usize>],
    ) {
        let text = text.into();
        if self.text != text {
            self.text = text;
            self.cache.clear();
        }
        self.selection = selection;
        self.diagnostics.clone_from_slice(diagnostics);
        self.find_matches.clone_from_slice(find_matches);
    }

    pub fn set_color(&mut self, color: Color) {
        if self.color != color {
            self.color = color;
            self.cache.clear();
        }
    }

    pub fn view(&self) -> Element<'_, AppMessage> {
        Canvas::new(self).width(Fill).height(Fill).into()
    }

    pub fn move_visual(&self, caret: Caret, direction: VisualDirection) -> Caret {
        let width = self.last_width.get().max(1.0);
        self.engine
            .borrow_mut()
            .shape(&self.text, width, self.font_size)
            .move_visual(caret, direction)
    }

    pub fn move_vertical(&self, caret: Caret, lines: i32) -> Caret {
        let width = self.last_width.get().max(1.0);
        self.engine
            .borrow_mut()
            .shape(&self.text, width, self.font_size)
            .move_vertical(caret, lines)
    }

    fn page_lines(&self) -> i32 {
        (self.last_height.get() / (self.font_size * 1.4))
            .floor()
            .max(1.0) as i32
    }

    fn hit_test(&self, point: Point, width: f32) -> Caret {
        self.engine
            .borrow_mut()
            .shape(&self.text, width.max(1.0), self.font_size)
            .hit_test(point.x, point.y)
    }

    fn paint_document(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        self.cache.draw(renderer, bounds.size(), |frame| {
            // Paint the cosmic-text swash pixmap. iced fill_text + Font::MONOSPACE
            // has no Hebrew fallback, so Hebrew clusters were invisible.
            let color = [
                (self.color.r * 255.0).round() as u8,
                (self.color.g * 255.0).round() as u8,
                (self.color.b * 255.0).round() as u8,
                (self.color.a * 255.0).round() as u8,
            ];
            let pixmap = self.engine.borrow_mut().rasterize(
                &self.text,
                bounds.width,
                bounds.height,
                self.font_size,
                color,
            );
            if pixmap.width == 0 || pixmap.height == 0 {
                return;
            }
            let size = Size::new(pixmap.width as f32, pixmap.height as f32);
            let handle = Handle::from_rgba(pixmap.width, pixmap.height, pixmap.pixels);
            frame.draw_image(
                Rectangle::new(Point::ORIGIN, size),
                Image::new(handle)
                    .filter_method(FilterMethod::Nearest)
                    .snap(true),
            );
        })
    }

    fn paint_selection(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let doc = self
            .engine
            .borrow_mut()
            .shape(&self.text, bounds.width.max(1.0), self.font_size);
        let rects = doc.selection_rects(self.selection);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for rect in rects {
            frame.fill_rectangle(
                Point::new(rect.x, rect.y),
                Size::new(rect.width, rect.height),
                Color::from_rgba(0.05, 0.55, 0.57, 0.24),
            );
        }
        frame.into_geometry()
    }

    fn paint_find_matches(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let doc = self
            .engine
            .borrow_mut()
            .shape(&self.text, bounds.width.max(1.0), self.font_size);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for range in &self.find_matches {
            for rect in doc.selection_rects(Selection::new(range.start, range.end)) {
                frame.fill_rectangle(
                    Point::new(rect.x, rect.y),
                    Size::new(rect.width, rect.height),
                    Color::from_rgba(0.95, 0.70, 0.18, 0.20),
                );
            }
        }
        frame.into_geometry()
    }

    fn paint_caret(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let doc = self
            .engine
            .borrow_mut()
            .shape(&self.text, bounds.width.max(1.0), self.font_size);
        let rect = doc.caret_rect(self.selection.head_caret());
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let path = Path::rectangle(
            Point::new(rect.x, rect.y),
            Size::new(rect.width, rect.height),
        );
        frame.fill(&path, self.color);
        frame.into_geometry()
    }

    fn paint_diagnostics(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let doc = self
            .engine
            .borrow_mut()
            .shape(&self.text, bounds.width.max(1.0), self.font_size);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for diagnostic in &self.diagnostics {
            let selection = Selection::new(diagnostic.range.start, diagnostic.range.end);
            for rect in doc.selection_rects(selection) {
                let y = rect.y + rect.height - 1.0;
                let mut x = rect.x;
                while x < rect.x + rect.width {
                    let path = Path::new(|builder| {
                        builder.move_to(Point::new(x, y));
                        builder.line_to(Point::new((x + 2.0).min(rect.x + rect.width), y - 1.5));
                        builder.line_to(Point::new((x + 4.0).min(rect.x + rect.width), y));
                    });
                    frame.stroke(
                        &path,
                        Stroke::default()
                            .with_width(1.0)
                            .with_color(Color::from_rgb(0.82, 0.22, 0.20)),
                    );
                    x += 4.0;
                }
            }
        }
        frame.into_geometry()
    }
}

impl canvas::Program<AppMessage> for &EditorCanvas {
    type State = State;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<AppMessage>> {
        let publish = |message| Some(Action::publish(AppMessage::Editor(message)).and_capture());

        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(point) = cursor.position_in(bounds) else {
                    state.focused = false;
                    state.dragging = false;
                    return None;
                };
                state.focused = true;
                state.dragging = true;
                let now = Instant::now();
                let repeated = state
                    .last_click_at
                    .zip(state.last_click_position)
                    .is_some_and(|(at, previous)| {
                        now.duration_since(at) <= Duration::from_millis(500)
                            && (point.x - previous.x).powi(2) + (point.y - previous.y).powi(2)
                                <= 25.0
                    });
                state.click_count = if repeated {
                    state.click_count % 3 + 1
                } else {
                    1
                };
                state.last_click_at = Some(now);
                state.last_click_position = Some(point);

                let caret = self.hit_test(point, bounds.width);
                match state.click_count {
                    2 => {
                        let range = word_range_at(&self.text, caret.offset);
                        publish(Message::Select {
                            anchor: range.start,
                            caret: Caret::new(range.end, caret.affinity),
                        })
                    }
                    3 => {
                        let range = line_range_at(&self.text, caret.offset);
                        publish(Message::Select {
                            anchor: range.start,
                            caret: Caret::new(range.end, caret.affinity),
                        })
                    }
                    _ => publish(Message::MoveTo {
                        caret,
                        extend: false,
                    }),
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
                Some(Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let Some(point) = cursor.position_from(bounds.position()) else {
                    state.dragging = false;
                    return None;
                };
                publish(Message::MoveTo {
                    caret: self.hit_test(point, bounds.width),
                    extend: true,
                })
            }
            canvas::Event::Mouse(mouse::Event::CursorLeft) => {
                state.dragging = false;
                None
            }
            canvas::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if state.focused => {
                let extend = modifiers.shift();
                let command = modifiers.command();
                match key.as_ref() {
                    Key::Named(Named::ArrowLeft) if command => publish(Message::MoveWord {
                        direction: -1,
                        extend,
                    }),
                    Key::Named(Named::ArrowRight) if command => publish(Message::MoveWord {
                        direction: 1,
                        extend,
                    }),
                    Key::Named(Named::ArrowLeft) => publish(Message::MoveVisual {
                        direction: VisualDirection::Left,
                        extend,
                    }),
                    Key::Named(Named::ArrowRight) => publish(Message::MoveVisual {
                        direction: VisualDirection::Right,
                        extend,
                    }),
                    Key::Named(Named::ArrowUp) => {
                        publish(Message::MoveVertical { lines: -1, extend })
                    }
                    Key::Named(Named::ArrowDown) => {
                        publish(Message::MoveVertical { lines: 1, extend })
                    }
                    Key::Named(Named::Home) if command => {
                        publish(Message::MoveDocumentBoundary { end: false, extend })
                    }
                    Key::Named(Named::End) if command => {
                        publish(Message::MoveDocumentBoundary { end: true, extend })
                    }
                    Key::Named(Named::Home) => {
                        publish(Message::MoveLineBoundary { end: false, extend })
                    }
                    Key::Named(Named::End) => {
                        publish(Message::MoveLineBoundary { end: true, extend })
                    }
                    Key::Named(Named::PageUp) => publish(Message::MoveVertical {
                        lines: -self.page_lines(),
                        extend,
                    }),
                    Key::Named(Named::PageDown) => publish(Message::MoveVertical {
                        lines: self.page_lines(),
                        extend,
                    }),
                    Key::Named(Named::Backspace) => publish(Message::Backspace),
                    Key::Named(Named::Delete) => publish(Message::Delete),
                    Key::Named(Named::Enter) => publish(Message::Insert("\n".into())),
                    Key::Named(Named::Tab) => publish(Message::Insert("\t".into())),
                    Key::Character(value) if command && value.eq_ignore_ascii_case("a") => {
                        publish(Message::SelectAll)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("c") => {
                        publish(Message::Copy)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("x") => {
                        publish(Message::Cut)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("v") => {
                        publish(Message::Paste)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("f") => {
                        publish(Message::OpenFind)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("s") => Some(
                        Action::publish(AppMessage::Chrome(crate::ChromeMessage::SaveDocument))
                            .and_capture(),
                    ),
                    Key::Character(value)
                        if command && extend && value.eq_ignore_ascii_case("z") =>
                    {
                        publish(Message::Redo)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("z") => {
                        publish(Message::Undo)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("y") => {
                        publish(Message::Redo)
                    }
                    Key::Character("=" | "+") if command => Some(
                        Action::publish(AppMessage::Chrome(crate::ChromeMessage::ZoomIn))
                            .and_capture(),
                    ),
                    Key::Character("-") if command => Some(
                        Action::publish(AppMessage::Chrome(crate::ChromeMessage::ZoomOut))
                            .and_capture(),
                    ),
                    Key::Character("0") if command => Some(
                        Action::publish(AppMessage::Chrome(crate::ChromeMessage::ZoomReset))
                            .and_capture(),
                    ),
                    _ if !command && !modifiers.alt() => text
                        .as_ref()
                        .filter(|value| !value.chars().any(char::is_control))
                        .map(|value| {
                            Action::publish(AppMessage::Editor(Message::Insert(value.to_string())))
                                .and_capture()
                        }),
                    _ => None,
                }
            }
            canvas::Event::InputMethod(iced::advanced::input_method::Event::Commit(text))
                if state.focused =>
            {
                publish(Message::Insert(text.clone()))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        self.last_width.set(bounds.width);
        self.last_height.set(bounds.height);
        let mut layers = Vec::with_capacity(3);
        if !self.find_matches.is_empty() {
            layers.push(self.paint_find_matches(renderer, bounds));
        }
        if self.selection.has_range() {
            layers.push(self.paint_selection(renderer, bounds));
        }
        layers.push(self.paint_document(renderer, bounds));
        if !self.diagnostics.is_empty() {
            layers.push(self.paint_diagnostics(renderer, bounds));
        }
        if state.focused && !self.selection.has_range() {
            layers.push(self.paint_caret(renderer, bounds));
        }
        layers
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let index = offset.min(chars.len().saturating_sub(1));
    let class = char_class(chars[index]);
    let mut start = index;
    let mut end = index + 1;
    while start > 0 && char_class(chars[start - 1]) == class {
        start -= 1;
    }
    while end < chars.len() && char_class(chars[end]) == class {
        end += 1;
    }
    start..end
}

fn char_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

fn line_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let offset = offset.min(chars.len());
    let start = chars[..offset]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map_or(0, |index| index + 1);
    let end = chars[offset..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |index| offset + index);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_click_ranges_use_character_offsets() {
        let text = "שלום hello\nnext";
        assert_eq!(word_range_at(text, 5), 5..10);
        assert_eq!(line_range_at(text, 7), 0..10);
        assert_eq!(line_range_at(text, 12), 11..15);
    }
}
