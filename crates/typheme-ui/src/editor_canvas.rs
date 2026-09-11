use std::cell::RefCell;

use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry};
use iced::widget::Canvas;
use iced::{Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme};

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
