use std::cell::Cell;

use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry};
use iced::widget::scrollable::{Direction, Scrollbar, Viewport};
use iced::widget::{Canvas, Id, scrollable};
use iced::{Color, Element, Fill, Length, Point, Rectangle, Renderer, Size, Theme};

use typheme_preview::{FollowMode, PreviewState, SourceRegion};

use crate::Message as AppMessage;
use crate::editor_canvas::scroll_offset_for_rect;
use typheme_editor::TextRect;

/// Stable id for preview `scrollable` — scroll-into-view + Frozen lock.
pub const PREVIEW_SCROLL_ID: &str = "typheme-preview-scroll";

#[derive(Debug, Clone)]
pub enum Message {
    Scrolled {
        offset_y: f32,
        viewport_w: f32,
        viewport_h: f32,
    },
}

pub struct PreviewCanvas {
    generation: u64,
    page: u32,
    handle: Option<Handle>,
    page_size: Size,
    highlight: Option<SourceRegion>,
    zoom: f32,
    follow: FollowMode,
    cache: Cache,
    scroll_offset_y: Cell<f32>,
    viewport_width: Cell<f32>,
    viewport_height: Cell<f32>,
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
            follow: FollowMode::Live,
            cache: Cache::new(),
            scroll_offset_y: Cell::new(0.0),
            viewport_width: Cell::new(1.0),
            viewport_height: Cell::new(1.0),
        }
    }

    pub fn set_preview(&mut self, state: &PreviewState) {
        let page_changed = self.page != state.page;
        let changed = self.generation != state.generation.0 || page_changed;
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
            if page_changed {
                self.scroll_offset_y.set(0.0);
            }
        }
        if self.highlight != state.highlight {
            self.highlight = state.highlight;
            self.cache.clear();
        }
        self.follow = state.mode;
    }

    pub fn set_viewport(&mut self, offset_y: f32, viewport_w: f32, viewport_h: f32) {
        // Frozen locks scroll: ignore user scroll updates.
        if self.follow.is_frozen() {
            return;
        }
        self.scroll_offset_y.set(offset_y.max(0.0));
        if viewport_w > 1.0 {
            self.viewport_width.set(viewport_w);
        }
        if viewport_h > 1.0 {
            self.viewport_height.set(viewport_h);
        }
    }

    pub fn view(&self) -> Element<'_, AppMessage> {
        let content = self.content_size();
        let canvas = Canvas::new(self)
            .width(Length::Fixed(content.width.max(1.0)))
            .height(Length::Fixed(content.height.max(1.0)));

        if self.follow.is_frozen() {
            // Locked viewport: no wheel / scrollbar interaction while Frozen.
            return iced::widget::container(canvas)
                .width(Fill)
                .height(Fill)
                .into();
        }

        scrollable(canvas)
            .id(Id::new(PREVIEW_SCROLL_ID))
            .width(Fill)
            .height(Fill)
            .direction(Direction::Both {
                vertical: Scrollbar::new(),
                horizontal: Scrollbar::new(),
            })
            .on_scroll(|viewport: Viewport| {
                let offset = viewport.absolute_offset();
                AppMessage::Preview(Message::Scrolled {
                    offset_y: offset.y,
                    viewport_w: viewport.bounds().width,
                    viewport_h: viewport.bounds().height,
                })
            })
            .into()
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

    /// Scroll highlight into view after Live forward-search / caret follow.
    pub fn scroll_offset_for_highlight(&self) -> Option<f32> {
        if self.follow.is_frozen() {
            return None;
        }
        let region = self.highlight?;
        if region.page as u32 + 1 != self.page {
            return None;
        }
        let vh = self.viewport_height.get();
        if vh <= 1.0 {
            return None;
        }
        let (_, scale, origin) = self.layout_metrics();
        let rect = TextRect {
            x: origin.x + region.x * scale,
            y: origin.y + region.y * scale,
            width: region.width * scale,
            height: region.height * scale,
        };
        scroll_offset_for_rect(rect, self.scroll_offset_y.get(), vh)
    }

    fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(0.25, 4.0);
        if (self.zoom - zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
            self.cache.clear();
        }
    }

    fn content_size(&self) -> Size {
        self.layout_metrics().0
    }

    fn layout_metrics(&self) -> (Size, f32, Point) {
        let padding = 16.0;
        let vw = self.viewport_width.get().max(1.0);
        let vh = self.viewport_height.get().max(1.0);
        if self.page_size.width <= 0.0 || self.page_size.height <= 0.0 {
            return (Size::new(vw, vh), 1.0, Point::ORIGIN);
        }
        let available = Size::new(
            (vw - padding * 2.0).max(1.0),
            (vh - padding * 2.0).max(1.0),
        );
        let fit = (available.width / self.page_size.width)
            .min(available.height / self.page_size.height)
            .max(0.01);
        let scale = fit * self.zoom;
        let size = Size::new(self.page_size.width * scale, self.page_size.height * scale);
        // Content canvas is at least viewport-sized; center within the larger of the two.
        let content_w = size.width + padding * 2.0;
        let content_h = size.height + padding * 2.0;
        let frame_w = content_w.max(vw);
        let frame_h = content_h.max(vh);
        let origin = Point::new(
            (frame_w - size.width) / 2.0,
            (frame_h - size.height) / 2.0,
        );
        (Size::new(frame_w, frame_h), scale, origin)
    }
}

impl Default for PreviewCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl canvas::Program<AppMessage> for &PreviewCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        // Frozen Fill canvas: bounds are the viewport.
        if self.follow.is_frozen() && bounds.width > 1.0 && bounds.height > 1.0 {
            self.viewport_width.set(bounds.width);
            self.viewport_height.set(bounds.height);
        }

        vec![self.cache.draw(renderer, bounds.size(), |frame| {
            let Some(handle) = self.handle.clone() else {
                return;
            };
            if self.page_size.width <= 0.0 || self.page_size.height <= 0.0 {
                return;
            }
            let (_, scale, origin) = self.layout_metrics();
            let size = Size::new(self.page_size.width * scale, self.page_size.height * scale);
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

    #[test]
    fn frozen_ignores_viewport_scroll_updates() {
        let mut preview = PreviewCanvas::new();
        preview.follow = FollowMode::Frozen;
        preview.scroll_offset_y.set(10.0);
        preview.set_viewport(250.0, 300.0, 400.0);
        assert_eq!(preview.scroll_offset_y.get(), 10.0);
    }
}
