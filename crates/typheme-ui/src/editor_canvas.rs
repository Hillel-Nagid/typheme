use std::cell::{Cell, RefCell};
use std::ops::Range;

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
    Insert(String),
    Backspace,
    Delete,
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
                publish(Message::MoveTo {
                    caret: self.hit_test(point, bounds.width),
                    extend: false,
                })
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.dragging =>
            {
                state.dragging = false;
                Some(Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let point = cursor.position_from(bounds.position())?;
                publish(Message::MoveTo {
                    caret: self.hit_test(point, bounds.width),
                    extend: true,
                })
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
                    Key::Named(Named::Backspace) => publish(Message::Backspace),
                    Key::Named(Named::Delete) => publish(Message::Delete),
                    Key::Named(Named::Enter) => publish(Message::Insert("\n".into())),
                    Key::Named(Named::Tab) => publish(Message::Insert("\t".into())),
                    Key::Character("a") if command => publish(Message::SelectAll),
                    Key::Character("c") if command => publish(Message::Copy),
                    Key::Character("x") if command => publish(Message::Cut),
                    Key::Character("v") if command => publish(Message::Paste),
                    Key::Character("f") if command => publish(Message::OpenFind),
                    _ if !command && !modifiers.alt() => text
                        .as_ref()
                        .filter(|value| !value.chars().any(char::is_control))
                        .map(|value| {
                            Action::publish(AppMessage::Editor(Message::Insert(value.to_string())))
                                .and_capture()
                        }),
                    _ => Some(Action::capture()),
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
