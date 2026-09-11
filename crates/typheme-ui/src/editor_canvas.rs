use std::cell::RefCell;

use iced::alignment;
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry, Text};
use iced::widget::text::Shaping;
use iced::widget::Canvas;
use iced::{Color, Element, Fill, Font, Point, Rectangle, Renderer, Theme};

use typheme_editor::LayoutEngine;

use crate::chrome::Message;
use crate::tokens::FONT_SIZE_EDITOR;

pub struct EditorCanvas {
    text: String,
    color: Color,
    font_size: f32,
    engine: RefCell<LayoutEngine>,
    cache: Cache,
}

impl EditorCanvas {
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            color,
            font_size: FONT_SIZE_EDITOR,
            engine: RefCell::new(LayoutEngine::new()),
            cache: Cache::new(),
        }
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cache.clear();
    }

    pub fn set_color(&mut self, color: Color) {
        if self.color != color {
            self.color = color;
            self.cache.clear();
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        Canvas::new(self).width(Fill).height(Fill).into()
    }

    fn paint(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        self.cache.draw(renderer, bounds.size(), |frame| {
            let doc = self
                .engine
                .borrow_mut()
                .shape(&self.text, bounds.width, self.font_size);
            // Paint each cosmic-text glyph at its own x. Do not fill_text a
            // concatenated run: iced Advanced would BiDi-shape it a second time
            // and reverse Latin / clip RTL off the canvas.
            for glyph in doc.paint_glyphs() {
                if glyph.cluster.is_empty() {
                    continue;
                }
                frame.fill_text(Text {
                    content: glyph.cluster.clone(),
                    position: Point::new(glyph.x, glyph.y),
                    color: self.color,
                    size: self.font_size.into(),
                    font: Font::MONOSPACE,
                    shaping: Shaping::Basic,
                    align_y: alignment::Vertical::Top,
                    max_width: f32::INFINITY,
                    ..Text::default()
                });
            }
        })
    }
}

impl canvas::Program<Message> for &EditorCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![self.paint(renderer, bounds)]
    }
}
