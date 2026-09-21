use std::cell::{Cell, RefCell};
use std::sync::Arc;

use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry};
use iced::widget::scrollable::{Direction, Scrollbar, Viewport};
use iced::widget::{Action, Canvas, Id, scrollable};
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
    JumpToSource(usize),
}

struct PageSurface {
    size: Size,
    svg: Option<Arc<[u8]>>,
    png: Arc<[u8]>,
    raster: RefCell<Option<RasterSlot>>,
}

struct RasterSlot {
    width: u32,
    height: u32,
    handle: Handle,
}

pub struct PreviewCanvas {
    generation: u64,
    page: u32,
    pages: Vec<PageSurface>,
    source_regions: Vec<SourceRegion>,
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
            pages: Vec::new(),
            source_regions: Vec::new(),
            highlight: None,
            zoom: 1.0,
            follow: FollowMode::Live,
            cache: Cache::new(),
            scroll_offset_y: Cell::new(0.0),
            viewport_width: Cell::new(500.0),
            viewport_height: Cell::new(700.0),
        }
    }

    pub fn set_preview(&mut self, state: &PreviewState) {
        let changed = self.generation != state.generation.0;
        if changed {
            self.generation = state.generation.0;
            self.pages = state
                .pages
                .iter()
                .map(|page| PageSurface {
                    size: Size::new(page.width as f32, page.height as f32),
                    svg: page.svg.clone(),
                    png: Arc::clone(&page.png),
                    raster: RefCell::new(None),
                })
                .collect();
            self.source_regions = state.source_regions().to_vec();
            self.cache.clear();
        }
        self.page = state.page;
        if self.highlight != state.highlight {
            self.highlight = state.highlight;
            self.cache.clear();
        }
        if self.follow != state.mode {
            self.cache.clear();
        }
        self.follow = state.mode;
    }

    pub fn set_viewport(&mut self, offset_y: f32, viewport_w: f32, viewport_h: f32) {
        // Frozen locks scroll: ignore user scroll updates.
        if self.follow.is_frozen() {
            return;
        }
        let size_changed = (self.viewport_width.get() - viewport_w).abs() > 1.0
            || (self.viewport_height.get() - viewport_h).abs() > 1.0;
        let scroll_changed = (self.scroll_offset_y.get() - offset_y).abs() > 0.5;
        self.scroll_offset_y.set(offset_y.max(0.0));
        if viewport_w > 1.0 {
            self.viewport_width.set(viewport_w);
        }
        if viewport_h > 1.0 {
            self.viewport_height.set(viewport_h);
        }
        if size_changed || scroll_changed {
            self.cache.clear();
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

    pub fn zoom_actual_size(&mut self) {
        let fit = self.fit_scale();
        if fit > 0.01 {
            self.set_zoom(1.0 / fit);
        }
    }

    fn fit_scale(&self) -> f32 {
        let padding = 16.0;
        let vw = self.viewport_width.get().max(1.0);
        if self.pages.is_empty() {
            return 1.0;
        }
        let max_width = self
            .pages
            .iter()
            .map(|page| page.size.width)
            .fold(1.0, f32::max);
        ((vw - padding * 2.0).max(1.0) / max_width).max(0.01)
    }

    /// Scroll highlight into view after Live forward-search / caret follow.
    pub fn scroll_offset_for_highlight(&self) -> Option<f32> {
        if self.follow.is_frozen() {
            return None;
        }
        let region = self.highlight?;
        let vh = self.viewport_height.get();
        if vh <= 1.0 {
            return None;
        }
        let (_, scale, origins) = self.layout_metrics();
        let origin = *origins.get(region.page)?;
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
        if (self.zoom - zoom).abs() < f32::EPSILON {
            return;
        }
        self.zoom = zoom;
        for page in &self.pages {
            *page.raster.borrow_mut() = None;
        }
        self.cache.clear();
    }

    pub fn invalidate_layout(&mut self) {
        for page in &self.pages {
            *page.raster.borrow_mut() = None;
        }
        self.cache.clear();
    }

    fn content_size(&self) -> Size {
        self.layout_metrics().0
    }

    pub fn active_page_for_offset(&self, offset_y: f32) -> u32 {
        let (_, scale, origins) = self.layout_metrics();
        let center = offset_y + self.viewport_height.get() / 2.0;
        origins
            .iter()
            .enumerate()
            .min_by(|(a_i, a), (b_i, b)| {
                let a_height = self.pages[*a_i].size.height * scale;
                let b_height = self.pages[*b_i].size.height * scale;
                (a.y + a_height / 2.0 - center)
                    .abs()
                    .partial_cmp(&(b.y + b_height / 2.0 - center).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(1, |(index, _)| index as u32 + 1)
    }

    pub fn scroll_offset_for_page(&self, page: u32) -> Option<f32> {
        let (_, _, origins) = self.layout_metrics();
        origins
            .get(page.saturating_sub(1) as usize)
            .map(|origin| origin.y)
    }

    fn layout_metrics(&self) -> (Size, f32, Vec<Point>) {
        let padding = 16.0;
        let gap = 24.0;
        let vw = self.viewport_width.get().max(1.0);
        let vh = self.viewport_height.get().max(1.0);
        if self.pages.is_empty() {
            return (Size::new(vw, vh), 1.0, Vec::new());
        }
        let max_width = self
            .pages
            .iter()
            .map(|page| page.size.width)
            .fold(1.0, f32::max);
        let fit = ((vw - padding * 2.0).max(1.0) / max_width).max(0.01);
        let scale = fit * self.zoom;
        let frame_w = (max_width * scale + padding * 2.0).max(vw);
        let mut y = padding;
        let origins = self
            .pages
            .iter()
            .map(|page| {
                let origin = Point::new((frame_w - page.size.width * scale) / 2.0, y);
                y += page.size.height * scale + gap;
                origin
            })
            .collect();
        let frame_h = (y - gap + padding).max(vh);
        (Size::new(frame_w, frame_h), scale, origins)
    }

    fn source_offset_at(&self, mut point: Point) -> Option<usize> {
        if self.follow.is_frozen() {
            point.y += self.scroll_offset_y.get();
        }
        let (_, scale, origins) = self.layout_metrics();
        self.source_regions
            .iter()
            .filter_map(|region| {
                let origin = origins.get(region.page)?;
                let left = origin.x + region.x * scale;
                let top = origin.y + region.y * scale;
                let right = left + region.width * scale;
                let bottom = top + region.height * scale;
                let dx = if point.x < left {
                    left - point.x
                } else if point.x > right {
                    point.x - right
                } else {
                    0.0
                };
                let dy = if point.y < top {
                    top - point.y
                } else if point.y > bottom {
                    point.y - bottom
                } else {
                    0.0
                };
                Some((dx * dx + dy * dy, region.start_char))
            })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, offset)| offset)
    }

    fn page_handle(&self, page: &PageSurface, width: u32, height: u32) -> Option<Handle> {
        if let Some(slot) = page.raster.borrow().as_ref()
            && slot.width == width
            && slot.height == height
        {
            return Some(slot.handle.clone());
        }
        let handle = if let Some(svg) = page.svg.as_ref() {
            rasterize_svg(svg, width, height).map(|(w, h, rgba)| Handle::from_rgba(w, h, rgba))
        } else if !page.png.is_empty() {
            Some(Handle::from_bytes(page.png.to_vec()))
        } else {
            None
        }?;
        *page.raster.borrow_mut() = Some(RasterSlot {
            width,
            height,
            handle: handle.clone(),
        });
        Some(handle)
    }

    /// True when the preview model is driven by SVG page payloads.
    pub fn pages_use_svg(&self) -> bool {
        !self.pages.is_empty() && self.pages.iter().all(|page| page.svg.is_some())
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

impl Default for PreviewCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl canvas::Program<AppMessage> for &PreviewCanvas {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<AppMessage>> {
        if matches!(
            event,
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) && let Some(point) = cursor.position_in(bounds)
            && let Some(offset) = self.source_offset_at(point)
        {
            return Some(
                Action::publish(AppMessage::Preview(Message::JumpToSource(offset))).and_capture(),
            );
        }
        None
    }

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
            let (_, scale, origins) = self.layout_metrics();
            let frozen = self.follow.is_frozen();
            let scroll = self.scroll_offset_y.get();
            let view_top = scroll;
            let view_bottom = view_top + self.viewport_height.get().max(1.0);
            let frozen_offset = if frozen { scroll } else { 0.0 };

            for (page, origin) in self.pages.iter().zip(&origins) {
                let origin = Point::new(origin.x, origin.y - frozen_offset);
                let size = Size::new(
                    (page.size.width * scale).round().max(1.0),
                    (page.size.height * scale).round().max(1.0),
                );
                let top = if frozen {
                    origin.y + frozen_offset
                } else {
                    origin.y
                };
                let bottom = top + size.height;
                // Only rasterize / paint pages that intersect the viewport.
                if bottom < view_top - size.height || top > view_bottom + size.height {
                    continue;
                }
                let Some(handle) = self.page_handle(page, size.width as u32, size.height as u32)
                else {
                    continue;
                };
                frame.draw_image(
                    Rectangle::new(
                        Point::new(origin.x.round(), origin.y.round()),
                        size,
                    ),
                    Image::new(handle)
                        .filter_method(FilterMethod::Nearest)
                        .snap(true),
                );
            }

            if let Some(region) = self.highlight
                && let Some(origin) = origins.get(region.page)
            {
                frame.fill_rectangle(
                    Point::new(
                        (origin.x + region.x * scale).round(),
                        (origin.y + region.y * scale - frozen_offset).round(),
                    ),
                    Size::new(
                        (region.width * scale).round().max(1.0),
                        (region.height * scale).round().max(1.0),
                    ),
                    Color::from_rgba(0.05, 0.55, 0.57, 0.16),
                );
            }
        })]
    }
}

fn rasterize_svg(svg: &[u8], width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    let width = width.max(1);
    let height = height.max(1);
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let sx = width as f32 / size.width().max(1.0);
    let sy = height as f32 / size.height().max(1.0);
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some((width, height, pixmap.take()))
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
    fn zoom_invalidates_page_rasters() {
        let mut preview = PreviewCanvas::new();
        preview.pages = vec![PageSurface {
            size: Size::new(100.0, 200.0),
            svg: Some(Arc::from(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="200"></svg>"#
                    .as_slice(),
            )),
            png: Arc::from([]),
            raster: RefCell::new(Some(RasterSlot {
                width: 50,
                height: 100,
                handle: Handle::from_rgba(1, 1, vec![0, 0, 0, 0]),
            })),
        }];
        preview.zoom_in();
        assert!(preview.pages[0].raster.borrow().is_none());
        assert!((preview.zoom - 1.1).abs() < 0.001);
    }

    #[test]
    fn frozen_ignores_viewport_scroll_updates() {
        let mut preview = PreviewCanvas::new();
        preview.follow = FollowMode::Frozen;
        preview.scroll_offset_y.set(10.0);
        preview.set_viewport(250.0, 300.0, 400.0);
        assert_eq!(preview.scroll_offset_y.get(), 10.0);
    }

    #[test]
    fn multipage_surface_tracks_active_page() {
        let mut preview = PreviewCanvas::new();
        preview.pages = vec![
            PageSurface {
                size: Size::new(100.0, 200.0),
                svg: None,
                png: Arc::from([1]),
                raster: RefCell::new(None),
            },
            PageSurface {
                size: Size::new(100.0, 200.0),
                svg: None,
                png: Arc::from([2]),
                raster: RefCell::new(None),
            },
        ];
        preview.viewport_width.set(132.0);
        preview.viewport_height.set(180.0);
        let (_, scale, origins) = preview.layout_metrics();
        assert_eq!(scale, 1.0);
        assert!(origins[1].y > origins[0].y + 200.0);
        assert_eq!(preview.active_page_for_offset(origins[1].y), 2);
    }

    #[test]
    fn svg_pages_drive_preview_model() {
        let mut preview = PreviewCanvas::new();
        let svg: Arc<[u8]> = Arc::from(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="60"><rect width="40" height="60" fill="black"/></svg>"#
                .as_slice(),
        );
        preview.pages = vec![
            PageSurface {
                size: Size::new(40.0, 60.0),
                svg: Some(Arc::clone(&svg)),
                png: Arc::from([]),
                raster: RefCell::new(None),
            },
            PageSurface {
                size: Size::new(40.0, 60.0),
                svg: Some(svg),
                png: Arc::from([]),
                raster: RefCell::new(None),
            },
        ];
        assert_eq!(preview.page_count(), 2);
        assert!(preview.pages_use_svg());
        let (w, h, rgba) = rasterize_svg(
            preview.pages[0].svg.as_ref().unwrap(),
            80,
            120,
        )
        .expect("rasterize");
        assert_eq!((w, h), (80, 120));
        assert!(!rgba.is_empty());
        assert!(rgba.chunks_exact(4).any(|px| px[3] > 0));
    }
}
