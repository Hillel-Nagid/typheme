//! Page layout for the Katvan-class pixmap preview.
//!
//! Frozen keeps the last scroll offset and ignores later viewport updates. SVG pages
//! rasterize through resvg so zoom stays sharp; PNG pages decode once.

use std::cell::RefCell;
use std::sync::Arc;

use typheme_preview::{FollowMode, SourceRegion};

#[derive(Clone)]
struct PageSurface {
    size: (f32, f32),
    svg: Option<Arc<[u8]>>,
    png: Arc<[u8]>,
    raster: RefCell<Option<(u32, u32, Vec<u8>)>>,
}

type PageBytes = (u32, u32, Arc<[u8]>, Option<Arc<[u8]>>);

fn same_pages(have: &[PageSurface], next: &[PageBytes]) -> bool {
    have.len() == next.len()
        && have.iter().zip(next).all(|(page, (w, h, png, svg))| {
            page.size == (*w as f32, *h as f32)
                && Arc::ptr_eq(&page.png, png)
                && page.svg.as_ref().map(Arc::as_ptr) == svg.as_ref().map(Arc::as_ptr)
        })
}

pub struct PreviewModel {
    generation: u64,
    pages: Vec<PageSurface>,
    source_regions: Vec<SourceRegion>,
    highlight: Option<SourceRegion>,
    zoom: f32,
    follow: FollowMode,
    scroll_y: f32,
    viewport: (f32, f32),
    device_scale: f32,
}

impl PreviewModel {
    pub fn new() -> Self {
        Self {
            generation: 0,
            pages: Vec::new(),
            source_regions: Vec::new(),
            highlight: None,
            zoom: 1.0,
            follow: FollowMode::Live,
            scroll_y: 0.0,
            viewport: (500.0, 700.0),
            device_scale: 1.0,
        }
    }

    pub fn set_pages(
        &mut self,
        generation: u64,
        pages: &[PageBytes],
        regions: &[SourceRegion],
        highlight: Option<SourceRegion>,
        follow: FollowMode,
    ) {
        // A progressive compile publishes page 1, then the full set, under one
        // generation. Replacing only when the generation changes kept the preview
        // on that first page (`1 / 2` in the header, one sheet on screen).
        if self.generation != generation || !same_pages(&self.pages, pages) {
            self.generation = generation;
            self.pages = pages
                .iter()
                .map(|(w, h, png, svg)| PageSurface {
                    size: (*w as f32, *h as f32),
                    svg: svg.clone(),
                    png: Arc::clone(png),
                    raster: RefCell::new(None),
                })
                .collect();
            self.source_regions = regions.to_vec();
        }
        self.highlight = highlight;
        self.follow = follow;
    }

    pub fn set_viewport(&mut self, offset_y: f32, viewport_w: f32, viewport_h: f32) {
        if !self.follow.is_frozen() {
            self.scroll_y = offset_y.max(0.0);
        }
        if viewport_w > 1.0 {
            self.viewport.0 = viewport_w;
        }
        if viewport_h > 1.0 {
            self.viewport.1 = viewport_h;
        }
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    pub fn zoom_percent(&self) -> u16 {
        (self.zoom * 100.0).round() as u16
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

    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.set_zoom(self.zoom * factor);
        }
    }

    pub fn device_scale_bits(&self) -> u64 {
        self.device_scale.to_bits() as u64
    }

    pub fn zoom_actual(&mut self) {
        let fit = self.fit_scale();
        if fit > 0.01 {
            self.set_zoom(1.0 / fit);
        }
    }

    pub fn follow(&self) -> FollowMode {
        self.follow
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn pages_use_svg(&self) -> bool {
        !self.pages.is_empty() && self.pages.iter().all(|page| page.svg.is_some())
    }

    pub fn content_size(&self) -> (f32, f32) {
        self.layout_metrics().0
    }

    pub fn scroll_for_highlight(&self) -> Option<f32> {
        if self.follow.is_frozen() {
            return None;
        }
        let region = self.highlight?;
        let vh = self.viewport.1;
        if vh <= 1.0 {
            return None;
        }
        let (_, scale, origins) = self.layout_metrics();
        let origin = *origins.get(region.page)?;
        let rect = typheme_editor::TextRect {
            x: origin.0 + region.x * scale,
            y: origin.1 + region.y * scale,
            width: region.width * scale,
            height: region.height * scale,
        };
        crate::editor_surface::scroll_offset_for_rect(rect, self.scroll_y, vh)
    }

    pub fn scroll_for_page(&self, page: u32) -> Option<f32> {
        let (_, _, origins) = self.layout_metrics();
        origins
            .get(page.saturating_sub(1) as usize)
            .map(|origin| origin.1)
    }

    pub fn active_page_for_offset(&self, offset_y: f32) -> u32 {
        let (_, scale, origins) = self.layout_metrics();
        let center = offset_y + self.viewport.1 / 2.0;
        origins
            .iter()
            .enumerate()
            .min_by(|(a_i, a), (b_i, b)| {
                let a_height = self.pages[*a_i].size.1 * scale;
                let b_height = self.pages[*b_i].size.1 * scale;
                (a.1 + a_height / 2.0 - center)
                    .abs()
                    .partial_cmp(&(b.1 + b_height / 2.0 - center).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(1, |(index, _)| index as u32 + 1)
    }

    /// Page rectangles in content coordinates: `(x, y, w, h)` and the page index.
    pub fn page_pixel_size(&self, index: usize) -> Option<(f32, f32)> {
        self.pages.get(index).map(|page| page.size)
    }

    pub fn page_frames(&self) -> Vec<(f32, f32, f32, f32)> {
        let (_, scale, origins) = self.layout_metrics();
        self.pages
            .iter()
            .zip(origins)
            .map(|(page, origin)| (origin.0, origin.1, page.size.0 * scale, page.size.1 * scale))
            .collect()
    }

    /// Device pixels per point. The page image is rasterized at this scale.
    pub fn set_device_scale(&mut self, scale: f32) {
        let scale = if scale.is_finite() {
            scale.max(1.0)
        } else {
            1.0
        };
        if (self.device_scale - scale).abs() > 0.01 {
            self.device_scale = scale;
            for page in &self.pages {
                *page.raster.borrow_mut() = None;
            }
        }
    }

    pub fn page_rgba(&self, index: usize) -> Option<(u32, u32, Vec<u8>)> {
        let page = self.pages.get(index)?;
        let (_, scale, _) = self.layout_metrics();
        let pixel = self.device_scale.max(1.0);
        let width = (page.size.0 * scale * pixel).round().max(1.0) as u32;
        let height = (page.size.1 * scale * pixel).round().max(1.0) as u32;
        if let Some((cached_w, cached_h, rgba)) = page.raster.borrow().as_ref()
            && *cached_w == width
            && *cached_h == height
        {
            return Some((width, height, rgba.clone()));
        }
        let rgba = if let Some(svg) = &page.svg {
            rasterize_svg(svg, width, height).map(|(_, _, rgba)| rgba)
        } else if page.png.is_empty() {
            None
        } else {
            decode_png(&page.png).map(|(_, _, rgba)| rgba)
        }?;
        *page.raster.borrow_mut() = Some((width, height, rgba.clone()));
        Some((width, height, rgba))
    }

    pub fn source_offset_at(&self, x: f32, mut y: f32) -> Option<usize> {
        if self.follow.is_frozen() {
            y += self.scroll_y;
        }
        let (_, scale, origins) = self.layout_metrics();
        self.source_regions
            .iter()
            .filter_map(|region| {
                let origin = origins.get(region.page)?;
                let left = origin.0 + region.x * scale;
                let top = origin.1 + region.y * scale;
                let right = left + region.width * scale;
                let bottom = top + region.height * scale;
                let dx = if x < left {
                    left - x
                } else if x > right {
                    x - right
                } else {
                    0.0
                };
                let dy = if y < top {
                    top - y
                } else if y > bottom {
                    y - bottom
                } else {
                    0.0
                };
                Some((dx * dx + dy * dy, region.start_char))
            })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, offset)| offset)
    }

    fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(0.25, 4.0);
    }

    fn fit_scale(&self) -> f32 {
        let vw = self.viewport.0.max(1.0);
        if self.pages.is_empty() {
            return 1.0;
        }
        let max_width = self
            .pages
            .iter()
            .map(|page| page.size.0)
            .fold(1.0, f32::max);
        ((vw - 32.0).max(1.0) / max_width).max(0.01)
    }

    fn layout_metrics(&self) -> ((f32, f32), f32, Vec<(f32, f32)>) {
        let padding = 16.0;
        let gap = 24.0;
        let vw = self.viewport.0.max(1.0);
        let vh = self.viewport.1.max(1.0);
        if self.pages.is_empty() {
            return ((vw, vh), 1.0, Vec::new());
        }
        let scale = self.fit_scale() * self.zoom;
        let max_width = self
            .pages
            .iter()
            .map(|page| page.size.0)
            .fold(1.0, f32::max);
        let frame_w = (max_width * scale + padding * 2.0).max(vw);
        let mut y = padding;
        let origins = self
            .pages
            .iter()
            .map(|page| {
                let origin = ((frame_w - page.size.0 * scale) / 2.0, y);
                y += page.size.1 * scale + gap;
                origin
            })
            .collect();
        let frame_h = (y - gap + padding).max(vh);
        ((frame_w, frame_h), scale, origins)
    }
}

impl Default for PreviewModel {
    fn default() -> Self {
        Self::new()
    }
}

pub fn rasterize_svg(svg: &[u8], width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    let width = width.max(1);
    let height = height.max(1);
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width().max(1.0),
        height as f32 / size.height().max(1.0),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some((width, height, pixmap.take()))
}

pub fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf).ok()?;
    let size = info.buffer_size();
    buf.truncate(size);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|px| [*px, *px, *px, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[0], px[0], px[1]])
            .collect(),
        _ => return None,
    };
    Some((info.width, info.height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(w: f32, h: f32, svg: Option<&[u8]>, png: &[u8]) -> PageBytes {
        (
            w as u32,
            h as u32,
            Arc::from(png),
            svg.map(Arc::<[u8]>::from),
        )
    }

    #[test]
    fn a_later_page_set_with_the_same_generation_replaces_the_first() {
        let mut preview = PreviewModel::new();
        let first = page(100.0, 140.0, None, b"one");
        preview.set_pages(4, std::slice::from_ref(&first), &[], None, FollowMode::Live);
        assert_eq!(preview.page_count(), 1);
        let second = page(100.0, 140.0, None, b"two");
        preview.set_pages(4, &[first.clone(), second], &[], None, FollowMode::Live);
        assert_eq!(preview.page_count(), 2);
        let (_, _, origins) = preview.layout_metrics();
        assert!(origins[1].1 > origins[0].1);
    }

    #[test]
    fn zoom_controls_adjust_and_reset_fit_scale() {
        let mut preview = PreviewModel::new();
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
        let mut preview = PreviewModel::new();
        for _ in 0..100 {
            preview.zoom_out();
        }
        assert!(preview.zoom_percent() >= 25);
        for _ in 0..100 {
            preview.zoom_in();
        }
        assert!(preview.zoom_percent() <= 400);
    }

    #[test]
    fn click_maps_to_the_nearest_source_offset() {
        let mut preview = PreviewModel::new();
        preview.set_pages(
            1,
            &[page(100.0, 200.0, None, &[1])],
            &[
                SourceRegion {
                    start_char: 4,
                    end_char: 8,
                    page: 0,
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 12.0,
                },
                SourceRegion {
                    start_char: 40,
                    end_char: 50,
                    page: 0,
                    x: 10.0,
                    y: 80.0,
                    width: 30.0,
                    height: 12.0,
                },
            ],
            None,
            FollowMode::Live,
        );
        preview.viewport = (132.0, 180.0);
        assert_eq!(preview.source_offset_at(20.0, 24.0), Some(4));
        assert_eq!(preview.source_offset_at(20.0, 84.0), Some(40));
    }

    #[test]
    fn frozen_ignores_viewport_scroll_updates() {
        let mut preview = PreviewModel::new();
        preview.follow = FollowMode::Frozen;
        preview.scroll_y = 10.0;
        preview.set_viewport(250.0, 300.0, 400.0);
        assert_eq!(preview.scroll_y(), 10.0);
    }

    #[test]
    fn multipage_surface_tracks_active_page() {
        let mut preview = PreviewModel::new();
        preview.set_pages(
            1,
            &[
                page(100.0, 200.0, None, &[1]),
                page(100.0, 200.0, None, &[2]),
            ],
            &[],
            None,
            FollowMode::Live,
        );
        preview.viewport = (132.0, 180.0);
        let (_, scale, origins) = preview.layout_metrics();
        assert_eq!(scale, 1.0);
        assert!(origins[1].1 > origins[0].1 + 200.0);
        assert_eq!(preview.active_page_for_offset(origins[1].1), 2);
    }

    #[test]
    fn svg_pages_drive_preview_model() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="60"><rect width="40" height="60" fill="black"/></svg>"#;
        let mut preview = PreviewModel::new();
        preview.set_pages(
            1,
            &[
                page(40.0, 60.0, Some(svg), &[]),
                page(40.0, 60.0, Some(svg), &[]),
            ],
            &[],
            None,
            FollowMode::Live,
        );
        assert_eq!(preview.page_count(), 2);
        assert!(preview.pages_use_svg());
        let (w, h, rgba) = rasterize_svg(svg, 80, 120).expect("rasterize");
        assert_eq!((w, h), (80, 120));
        assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
    }

    #[test]
    fn zoom_rerasters_an_svg_page_instead_of_stretching_it() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="black"/></svg>"#;
        let mut preview = PreviewModel::new();
        preview.set_device_scale(2.0);
        preview.set_viewport(0.0, 400.0, 400.0);
        preview.set_pages(
            1,
            &[(80, 40, Arc::from([]), Some(Arc::from(&svg[..])))],
            &[],
            None,
            FollowMode::Live,
        );
        let (width, _, _) = preview.page_rgba(0).expect("fit raster");
        preview.zoom_by(2.0);
        let (zoomed, _, pixels) = preview.page_rgba(0).expect("zoomed raster");
        assert!(
            zoomed > width,
            "zooming must rasterize more pixels ({width} -> {zoomed}), not stretch the old buffer"
        );
        assert_eq!(
            pixels.len(),
            zoomed as usize * (pixels.len() / zoomed as usize)
        );
    }
}
