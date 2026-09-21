use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::mouse;
use iced::widget::Canvas;
use iced::widget::canvas::{self, Cache, Geometry};
use iced::{Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme};

use typheme_preview::{PreviewState, SourceRegion};

use crate::Message;

pub struct PreviewCanvas {
    generation: u64,
    page: u32,
    handle: Option<Handle>,
    page_size: Size,
    highlight: Option<SourceRegion>,
    zoom: f32,
    cache: Cache,
}

impl PreviewCanvas {
    pub fn new() -> Self {
        Self {
            generation: 0,
            page: 0,
            handle: None,
            page_size: Size::ZERO,
            highlight: None,
            zoom: 1.0,
            cache: Cache::new(),
        }
    }

    pub fn set_preview(&mut self, state: &PreviewState) {
        let changed = self.generation != state.generation.0 || self.page != state.page;
        if changed {
            self.generation = state.generation.0;
            self.page = state.page;
            if let Some(page) = state.current_page() {
                self.handle = Some(Handle::from_bytes(page.png.to_vec()));
                self.page_size = Size::new(page.width as f32, page.height as f32);
            } else {
                self.handle = None;
                self.page_size = Size::ZERO;
            }
            self.cache.clear();
        }
        if self.highlight != state.highlight {
            self.highlight = state.highlight;
            self.cache.clear();
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        Canvas::new(self).width(Fill).height(Fill).into()
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom * 1.1);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom / 1.1);
    }

    pub fn reset_zoom(&mut self) {
        self.set_zoom(1.0);
    }

    pub fn zoom_percent(&self) -> u16 {
        (self.zoom * 100.0).round() as u16
    }

    fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(0.25, 4.0);
        if (self.zoom - zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
            self.cache.clear();
        }
    }
}

impl Default for PreviewCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl canvas::Program<Message> for &PreviewCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![self.cache.draw(renderer, bounds.size(), |frame| {
            let Some(handle) = self.handle.clone() else {
                return;
            };
            if self.page_size.width <= 0.0 || self.page_size.height <= 0.0 {
                return;
            }
            let padding = 16.0;
            let available = Size::new(
                (bounds.width - padding * 2.0).max(1.0),
                (bounds.height - padding * 2.0).max(1.0),
            );
            let scale = (available.width / self.page_size.width)
                .min(available.height / self.page_size.height)
                .max(0.01)
                * self.zoom;
            let size = Size::new(self.page_size.width * scale, self.page_size.height * scale);
            let origin = Point::new(
                (bounds.width - size.width) / 2.0,
                (bounds.height - size.height) / 2.0,
            );
            frame.draw_image(
                Rectangle::new(origin, size),
                Image::new(handle)
                    .filter_method(FilterMethod::Linear)
                    .snap(true),
            );

            if let Some(region) = self.highlight
                && region.page as u32 + 1 == self.page
            {
                frame.fill_rectangle(
                    Point::new(origin.x + region.x * scale, origin.y + region.y * scale),
                    Size::new(region.width * scale, region.height * scale),
                    Color::from_rgba(0.05, 0.55, 0.57, 0.16),
                );
            }
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_controls_adjust_and_reset_fit_scale() {
        let mut preview = PreviewCanvas::new();
        assert_eq!(preview.zoom_percent(), 100);
        preview.zoom_in();
        assert_eq!(preview.zoom_percent(), 110);
        preview.zoom_out();
        assert_eq!(preview.zoom_percent(), 100);
        preview.zoom_in();
        preview.reset_zoom();
        assert_eq!(preview.zoom_percent(), 100);
    }

    #[test]
    fn zoom_is_clamped_to_readable_limits() {
        let mut preview = PreviewCanvas::new();
        for _ in 0..100 {
            preview.zoom_out();
        }
        assert_eq!(preview.zoom_percent(), 25);
        for _ in 0..100 {
            preview.zoom_in();
        }
        assert_eq!(preview.zoom_percent(), 400);
    }
}
