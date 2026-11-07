use std::path::Path;

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache};

use crate::selection::{Affinity, Caret, Selection};
use crate::typst_isolate::{self, Carry, IsolateKind, is_bidi_isolate, isolate_line};
use crate::view::ViewCache;

/// Owns the cosmic-text font db, a reusable shaping buffer, and a glyph cache.
pub struct LayoutEngine {
    pub(crate) font_system: FontSystem,
    pub(crate) buffer: Buffer,
    pub(crate) swash: SwashCache,
    pub(crate) view: ViewCache,
    pub(crate) font_family: String,
    pub(crate) line_height_ratio: f32,
    /// Math (or another open construct) that started on an earlier line.
    /// Set for the duration of one `layout_rows` call.
    pub(crate) syntax_carry: Carry,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedDoc {
    pub width: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub lines: Vec<ShapedLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedLine {
    pub source_line: usize,
    pub start_char: usize,
    pub top: f32,
    pub height: f32,
    pub rtl: bool,
    pub glyphs: Vec<ShapedGlyph>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedGlyph {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub level: u8,
    pub start_char: usize,
    pub end_char: usize,
    pub cluster: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One logical source line (soft-wrap rows share this span's top/height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceLineSpan {
    /// 0-based source line index.
    pub index: usize,
    pub top: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualDirection {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutProblem {
    pub line: usize,
    pub kind: ProblemKind,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    OffCanvas,
    Overlap,
    ReversedLatin,
    MissingText,
}

/// Shared inputs for viewport layout. Grouped so paint and hit-testing stay
/// under the argument limit while still carrying the text generation.
#[derive(Clone, Copy)]
pub struct FrameInput<'a> {
    pub text: &'a str,
    pub epoch: u64,
    pub width: f32,
    pub font_size: f32,
}

/// RGBA pixmap produced by cosmic-text + swash. This is what the UI paints so
/// Hebrew fallback fonts selected during shaping are the glyphs on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterPixmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl LayoutEngine {
    pub fn new() -> Self {
        let mut font_system = FontSystem::new();
        let metrics = snapped_metrics(15.0, 1.45);
        let buffer = Buffer::new(&mut font_system, metrics);
        Self {
            font_system,
            buffer,
            swash: SwashCache::new(),
            view: ViewCache::new(),
            font_family: "Segoe UI".into(),
            line_height_ratio: 1.45,
            syntax_carry: Carry::None,
        }
    }

    pub fn set_font_family(&mut self, family: impl Into<String>) {
        let family = family.into();
        if self.font_family != family {
            self.font_family = family;
            self.view = ViewCache::new();
        }
    }

    pub fn set_line_height_ratio(&mut self, ratio: f32) {
        let ratio = ratio.clamp(1.0, 2.5);
        if (self.line_height_ratio - ratio).abs() > 0.001 {
            self.line_height_ratio = ratio;
            self.view = ViewCache::new();
        }
    }

    fn family(&self) -> Family<'static> {
        match self.font_family.as_str() {
            "Segoe UI" => Family::Name("Segoe UI"),
            "Cascadia Mono" => Family::Name("Cascadia Mono"),
            "Consolas" => Family::Name("Consolas"),
            _ => Family::Monospace,
        }
    }

    pub fn shape(&mut self, text: &str, width: f32, font_size: f32) -> ShapedDoc {
        let metrics = snapped_metrics(font_size, self.line_height_ratio);
        let parts: Vec<&str> = text.split('\n').collect();
        let mut lines = Vec::new();
        let mut carry = Carry::None;
        let mut char_base = 0usize;
        let mut top = 0.0f32;
        for (source_line, line) in parts.iter().copied().enumerate() {
            let (isolated, next) = isolate_line(line, carry);
            self.syntax_carry = carry;
            carry = next;
            let rows = self.layout_rows(isolated.as_ref(), width, font_size, char_base, true, None);
            self.syntax_carry = Carry::None;
            if rows.is_empty() {
                lines.push(ShapedLine {
                    source_line,
                    start_char: char_base,
                    top,
                    height: metrics.line_height,
                    rtl: false,
                    glyphs: Vec::new(),
                });
                top += metrics.line_height;
            }
            for row in rows {
                let height = row.height;
                let mut glyphs = row.glyphs;
                for glyph in &mut glyphs {
                    glyph.y = top;
                }
                lines.push(ShapedLine {
                    source_line,
                    start_char: char_base,
                    top,
                    height,
                    rtl: row.rtl,
                    glyphs,
                });
                top += height;
            }
            char_base += line.chars().count();
            if source_line + 1 < parts.len() {
                char_base += 1;
            }
        }

        ShapedDoc {
            width,
            font_size,
            line_height: metrics.line_height,
            lines,
        }
    }

    pub fn rasterize(
        &mut self,
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        color: [u8; 4],
    ) -> RasterPixmap {
        self.sync_view(text, 0, width, font_size);
        self.exact_all_lines(text);
        let content_h = self.view_content_height();
        self.paint_view(text, 0.0, width, height.max(content_h), font_size, color)
    }

    /// Rasterize one viewport. `epoch` is the caller's text generation: when it
    /// matches the previous call, line indexing is reused and only the visible
    /// lines are shaped.
    pub fn rasterize_window(
        &mut self,
        frame: FrameInput<'_>,
        window_y: f32,
        window_height: f32,
        color: [u8; 4],
    ) -> RasterPixmap {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.paint_view(
            frame.text,
            window_y,
            frame.width,
            window_height,
            frame.font_size,
            color,
        )
    }

    pub fn content_height(&mut self, frame: FrameInput<'_>) -> f32 {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.view_content_height()
    }

    pub fn hit_test(&mut self, frame: FrameInput<'_>, x: f32, y: f32) -> Caret {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.hit_test_view(frame.text, x, y)
    }

    pub fn caret_rect(&mut self, frame: FrameInput<'_>, caret: Caret) -> TextRect {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.caret_rect_view(frame.text, caret)
    }

    pub fn move_visual(
        &mut self,
        frame: FrameInput<'_>,
        caret: Caret,
        direction: VisualDirection,
    ) -> Caret {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.move_visual_view(frame.text, caret, direction)
    }

    pub fn move_vertical_at(
        &mut self,
        frame: FrameInput<'_>,
        caret: Caret,
        lines: i32,
        preferred_x: f32,
    ) -> Caret {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.move_vertical_view(frame.text, caret, lines, preferred_x)
    }

    pub fn selection_rects(
        &mut self,
        frame: FrameInput<'_>,
        selection: Selection,
        y0: f32,
        y1: f32,
    ) -> Vec<TextRect> {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.selection_rects_view(frame.text, selection.range(), y0, y1)
    }

    pub fn char_span_for_y(
        &mut self,
        frame: FrameInput<'_>,
        y0: f32,
        y1: f32,
    ) -> std::ops::Range<usize> {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.char_span_view(y0, y1)
    }

    /// Logical source lines intersecting `[y0, y1)` for gutter numbering.
    pub fn source_lines_in_y(
        &mut self,
        frame: FrameInput<'_>,
        y0: f32,
        y1: f32,
    ) -> Vec<SourceLineSpan> {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.source_lines_view(y0, y1)
    }

    pub fn source_line_count(&mut self, frame: FrameInput<'_>) -> usize {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.source_line_count_view()
    }

    pub fn source_line_for_offset(
        &mut self,
        frame: FrameInput<'_>,
        offset: usize,
    ) -> Option<SourceLineSpan> {
        self.sync_view(frame.text, frame.epoch, frame.width, frame.font_size);
        self.source_line_for_offset_view(offset)
    }

    pub fn retained_pixel_capacity(&self) -> usize {
        self.view.pixels_cap()
    }

    pub(crate) fn layout_rows(
        &mut self,
        text: &str,
        width: f32,
        font_size: f32,
        line_start_char: usize,
        with_clusters: bool,
        color: Option<[u8; 4]>,
    ) -> Vec<LineRow> {
        self.layout_text(text, width, font_size, color);
        let metrics_h = snapped_metrics(font_size, self.line_height_ratio).line_height;
        let mut rows = Vec::new();
        for run in self.buffer.layout_runs() {
            let prefix = filtered_prefix(run.text);
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for glyph in run.glyphs {
                let start_b = glyph.start.min(run.text.len());
                let end_b = glyph.end.min(run.text.len());
                let start_local = prefix[start_b] as usize;
                let end_local = prefix[end_b] as usize;
                if start_local == end_local {
                    continue;
                }
                let cluster = if with_clusters {
                    run.text[start_b..end_b]
                        .chars()
                        .filter(|ch| !is_bidi_isolate(*ch))
                        .collect()
                } else {
                    String::new()
                };
                let x = glyph.x.round();
                let right = (glyph.x + glyph.w).round().max(x + 1.0);
                glyphs.push(ShapedGlyph {
                    x,
                    y: 0.0,
                    w: right - x,
                    level: glyph.level.number(),
                    start_char: line_start_char + start_local,
                    end_char: line_start_char + end_local,
                    cluster,
                });
            }
            rows.push(LineRow {
                height: run.line_height.round().max(1.0),
                rtl: run.rtl,
                glyphs,
            });
        }
        if rows.is_empty() {
            rows.push(LineRow {
                height: metrics_h,
                rtl: false,
                glyphs: Vec::new(),
            });
        }
        rows
    }

    pub(crate) fn draw_current(
        &mut self,
        color: [u8; 4],
        pixels: &mut [u8],
        canvas: [u32; 2],
        y_offset: i32,
    ) {
        let color = Color::rgba(color[0], color[1], color[2], color[3]);
        self.buffer.draw(
            &mut self.font_system,
            &mut self.swash,
            color,
            |x, y, gw, gh, pixel| {
                blit_rect(
                    pixels,
                    canvas,
                    [x, y + y_offset, gw as i32, gh as i32],
                    pixel,
                );
            },
        );
    }

    fn layout_text(&mut self, text: &str, width: f32, font_size: f32, color: Option<[u8; 4]>) {
        let metrics = snapped_metrics(font_size, self.line_height_ratio);
        self.buffer.set_metrics(metrics);
        self.buffer.set_size(Some(width.max(1.0)), None);
        let family = self.family();
        if let Some(rgba) = color {
            let color = Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
            let default_attrs = Attrs::new().family(family).color(color);
            if text.is_empty() {
                self.buffer
                    .set_text(text, &default_attrs, Shaping::Advanced, None);
            } else {
                let spans = syntax_spans(text, &default_attrs, self.syntax_carry);
                self.buffer
                    .set_rich_text(spans, &default_attrs, Shaping::Advanced, None);
            }
        } else {
            let attrs = Attrs::new().family(family);
            self.buffer.set_text(text, &attrs, Shaping::Advanced, None);
        }
        self.buffer.shape_until_scroll(&mut self.font_system, false);
    }
}

pub(crate) struct LineRow {
    pub height: f32,
    pub rtl: bool,
    pub glyphs: Vec<ShapedGlyph>,
}

pub(crate) fn snapped_metrics(font_size: f32, line_height_ratio: f32) -> Metrics {
    let font_size = font_size.max(1.0).round().max(1.0);
    let line_height = (font_size * line_height_ratio)
        .round()
        .max((font_size * 1.2).round())
        .max(font_size);
    Metrics::new(font_size, line_height)
}

fn filtered_prefix(text: &str) -> Vec<u32> {
    let mut prefix = vec![0u32; text.len() + 1];
    let mut count = 0u32;
    let mut index = 0usize;
    while index < text.len() {
        prefix[index] = count;
        let ch = text[index..].chars().next().unwrap_or('\0');
        let len = ch.len_utf8().max(1);
        for byte in index + 1..index + len {
            if byte < prefix.len() {
                prefix[byte] = count;
            }
        }
        if !is_bidi_isolate(ch) {
            count += 1;
        }
        index += len;
    }
    if let Some(last) = prefix.last_mut() {
        *last = count;
    }
    prefix
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyntaxKind {
    Plain,
    Math,
    Raw,
    Code,
    Comment,
    Link,
    Heading,
    Keyword,
}

/// Color an already-open math region through the closing `$`.
fn paint_open_math(text: &str, kinds: &mut [SyntaxKind]) -> usize {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let end = (i + 2).min(bytes.len());
            for slot in &mut kinds[i..end] {
                *slot = SyntaxKind::Math;
            }
            i = end;
            continue;
        }
        if bytes[i] == b'$' {
            kinds[i] = SyntaxKind::Math;
            return i + 1;
        }
        let len = match bytes[i] {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        };
        let end = (i + len).min(bytes.len());
        for slot in &mut kinds[i..end] {
            *slot = SyntaxKind::Math;
        }
        i = end;
    }
    text.len()
}

const MATH_KEYWORDS: &[&str] = &[
    "arrow", "attach", "binom", "bold", "cal", "cases", "frac", "integral", "limits", "lr", "mat",
    "op", "product", "root", "scripts", "sqrt", "sum", "upright", "vec",
];

fn mark_math_keywords(text: &str, kinds: &mut [SyntaxKind]) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            if MATH_KEYWORDS.contains(&word)
                && kinds[start..i].iter().all(|kind| *kind == SyntaxKind::Math)
            {
                for slot in &mut kinds[start..i] {
                    *slot = SyntaxKind::Keyword;
                }
            }
            continue;
        }
        i += 1;
    }
}

fn mark_headings(text: &str, kinds: &mut [SyntaxKind]) {
    let mut line_start = true;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if line_start && b == b'=' && kinds[i] == SyntaxKind::Plain {
            while i < bytes.len() && bytes[i] == b'=' && kinds[i] == SyntaxKind::Plain {
                kinds[i] = SyntaxKind::Heading;
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b' ' && kinds[i] == SyntaxKind::Plain {
                kinds[i] = SyntaxKind::Heading;
            }
            line_start = false;
            continue;
        }
        line_start = b == b'\n';
        i += 1;
    }
}

fn syntax_spans<'a>(
    text: &'a str,
    default_attrs: &Attrs<'static>,
    incoming: Carry,
) -> Vec<(&'a str, Attrs<'static>)> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut kinds = vec![SyntaxKind::Plain; text.len()];
    let mut body_start = 0usize;
    if incoming == Carry::Math {
        body_start = paint_open_math(text, &mut kinds);
    }
    if body_start < text.len() {
        for span in typst_isolate::ltr_spans(&text[body_start..]) {
            let kind = match span.kind {
                IsolateKind::Math => SyntaxKind::Math,
                IsolateKind::Raw => SyntaxKind::Raw,
                IsolateKind::Comment => SyntaxKind::Comment,
                IsolateKind::Url | IsolateKind::Label | IsolateKind::Ref => SyntaxKind::Link,
                IsolateKind::Hash => SyntaxKind::Code,
            };
            for slot in span.range {
                kinds[body_start + slot] = kind;
            }
        }
    }
    mark_math_keywords(text, &mut kinds);
    mark_headings(text, &mut kinds);

    let attrs_for = |kind| {
        default_attrs.clone().color(match kind {
            SyntaxKind::Plain => default_attrs.color_opt.unwrap_or(Color::rgb(32, 32, 32)),
            SyntaxKind::Math => Color::rgb(151, 88, 196),
            SyntaxKind::Raw => Color::rgb(204, 112, 45),
            SyntaxKind::Code => Color::rgb(30, 132, 138),
            SyntaxKind::Comment => Color::rgb(116, 126, 132),
            SyntaxKind::Link => Color::rgb(53, 115, 184),
            SyntaxKind::Heading => Color::rgb(176, 96, 48),
            SyntaxKind::Keyword => Color::rgb(30, 132, 138),
        })
    };

    let mut spans = Vec::new();
    let mut start = 0usize;
    let mut current = kinds[0];
    for (byte, _) in text.char_indices().skip(1) {
        if kinds[byte] != current {
            spans.push((&text[start..byte], attrs_for(current)));
            start = byte;
            current = kinds[byte];
        }
    }
    spans.push((&text[start..], attrs_for(current)));
    spans
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn blit_rect(pixels: &mut [u8], canvas: [u32; 2], rect: [i32; 4], color: Color) {
    let [width, height] = canvas;
    let [x, y, gw, gh] = rect;
    let (sr, sg, sb, sa) = color.as_rgba_tuple();
    if sa == 0 {
        return;
    }
    let src_a = f32::from(sa) / 255.0;
    for dy in 0..gh {
        let py = y + dy;
        if py < 0 || py >= height as i32 {
            continue;
        }
        for dx in 0..gw {
            let px = x + dx;
            if px < 0 || px >= width as i32 {
                continue;
            }
            let i = ((py as u32 * width + px as u32) * 4) as usize;
            let dst_a = f32::from(pixels[i + 3]) / 255.0;
            let out_a = src_a + dst_a * (1.0 - src_a);
            if out_a <= 0.0 {
                continue;
            }
            let inv = dst_a * (1.0 - src_a);
            pixels[i] = ((f32::from(sr) * src_a + f32::from(pixels[i]) * inv) / out_a) as u8;
            pixels[i + 1] =
                ((f32::from(sg) * src_a + f32::from(pixels[i + 1]) * inv) / out_a) as u8;
            pixels[i + 2] =
                ((f32::from(sb) * src_a + f32::from(pixels[i + 2]) * inv) / out_a) as u8;
            pixels[i + 3] = (out_a * 255.0) as u8;
        }
    }
}

impl RasterPixmap {
    pub fn ink_count(&self, min_alpha: u8) -> usize {
        self.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] >= min_alpha)
            .count()
    }

    /// Inclusive bounding box of pixels at or above `min_alpha`.
    pub fn ink_bounds(&self, min_alpha: u8) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = self.width;
        let mut min_y = self.height;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut any = false;
        for y in 0..self.height {
            for x in 0..self.width {
                let i = ((y * self.width + x) * 4) as usize;
                if self.pixels[i + 3] >= min_alpha {
                    any = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        any.then_some((min_x, min_y, max_x, max_y))
    }

    pub fn ink_in_columns(&self, x0: u32, x1: u32, min_alpha: u8) -> usize {
        let x1 = x1.min(self.width);
        let x0 = x0.min(x1);
        let mut count = 0;
        for y in 0..self.height {
            for x in x0..x1 {
                let i = ((y * self.width + x) * 4) as usize;
                if self.pixels[i + 3] >= min_alpha {
                    count += 1;
                }
            }
        }
        count
    }

    pub fn write_ppm(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        use std::io::Write;
        let mut out = Vec::with_capacity(self.pixels.len() / 4 * 3 + 64);
        out.extend_from_slice(format!("P6\n{} {}\n255\n", self.width, self.height).as_bytes());
        for px in self.pixels.as_chunks::<4>().0 {
            let a = f32::from(px[3]) / 255.0;
            // Composite onto paper so empty cells stay readable.
            let r = (f32::from(px[0]) * a + 247.0 * (1.0 - a)) as u8;
            let g = (f32::from(px[1]) * a + 244.0 * (1.0 - a)) as u8;
            let b = (f32::from(px[2]) * a + 238.0 * (1.0 - a)) as u8;
            out.extend_from_slice(&[r, g, b]);
        }
        let mut file = std::fs::File::create(path)?;
        file.write_all(&out)
    }
}

impl ShapedDoc {
    pub fn has_rtl_glyph(&self) -> bool {
        self.lines
            .iter()
            .flat_map(|line| &line.glyphs)
            .any(|glyph| glyph.level % 2 == 1)
    }

    pub fn has_ltr_glyph(&self) -> bool {
        self.lines
            .iter()
            .flat_map(|line| &line.glyphs)
            .any(|glyph| glyph.level % 2 == 0 && !glyph.cluster.trim().is_empty())
    }

    pub fn paint_glyphs(&self) -> impl Iterator<Item = &ShapedGlyph> {
        self.lines.iter().flat_map(|line| line.glyphs.iter())
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Caret {
        let Some(line) = self.closest_line(y) else {
            return Caret::default();
        };
        let stops = line.caret_stops(self.width);
        stops
            .into_iter()
            .min_by(|a, b| {
                (a.x - x)
                    .abs()
                    .partial_cmp(&(b.x - x).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|stop| stop.caret)
            .unwrap_or_else(|| Caret::new(0, Affinity::After))
    }

    pub fn caret_rect(&self, caret: Caret) -> TextRect {
        let mut fallback = None;
        for line in &self.lines {
            for stop in line.caret_stops(self.width) {
                if stop.caret.offset != caret.offset {
                    continue;
                }
                let rect = TextRect {
                    x: stop.x,
                    y: line.top,
                    width: 1.5,
                    height: line.height,
                };
                if stop.caret.affinity == caret.affinity {
                    return rect;
                }
                fallback = Some(rect);
            }
        }
        fallback.unwrap_or(TextRect {
            x: 0.0,
            y: 0.0,
            width: 1.5,
            height: self.line_height,
        })
    }

    pub fn selection_rects(&self, selection: Selection) -> Vec<TextRect> {
        let range = selection.range();
        if range.is_empty() {
            return Vec::new();
        }

        let mut rects: Vec<TextRect> = Vec::new();
        for line in &self.lines {
            let mut selected: Vec<&ShapedGlyph> = line
                .glyphs
                .iter()
                .filter(|glyph| {
                    glyph.end_char > range.start && glyph.start_char < range.end && glyph.w > 0.0
                })
                .collect();
            selected.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));

            for glyph in selected {
                if let Some(last) = rects.last_mut()
                    && (last.y - line.top).abs() < 0.1
                    && glyph.x <= last.x + last.width + 1.0
                {
                    last.width = (glyph.x + glyph.w - last.x).max(last.width);
                } else {
                    rects.push(TextRect {
                        x: glyph.x,
                        y: line.top,
                        width: glyph.w.max(1.0),
                        height: line.height,
                    });
                }
            }
        }
        rects
    }

    pub fn move_visual(&self, caret: Caret, direction: VisualDirection) -> Caret {
        let mut lines: Vec<(f32, Vec<CaretStop>)> = self
            .lines
            .iter()
            .map(|line| {
                let mut stops = line.caret_stops(self.width);
                stops.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
                stops.dedup_by(|a, b| (a.x - b.x).abs() < 0.1 && a.caret == b.caret);
                (line.top, stops)
            })
            .collect();
        lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        let current = lines.iter().enumerate().find_map(|(line_i, (_, stops))| {
            stops
                .iter()
                .position(|stop| stop.caret == caret)
                .or_else(|| {
                    stops
                        .iter()
                        .position(|stop| stop.caret.offset == caret.offset)
                })
                .map(|stop_i| (line_i, stop_i))
        });
        let Some((line_i, stop_i)) = current else {
            return caret;
        };

        match direction {
            VisualDirection::Left if stop_i > 0 => lines[line_i].1[stop_i - 1].caret,
            VisualDirection::Right if stop_i + 1 < lines[line_i].1.len() => {
                lines[line_i].1[stop_i + 1].caret
            }
            VisualDirection::Left if line_i > 0 => {
                lines[line_i - 1].1.last().map_or(caret, |stop| stop.caret)
            }
            VisualDirection::Right if line_i + 1 < lines.len() => {
                lines[line_i + 1].1.first().map_or(caret, |stop| stop.caret)
            }
            _ => caret,
        }
    }

    pub fn move_vertical(&self, caret: Caret, lines: i32) -> Caret {
        let current = self.caret_rect(caret);
        self.move_vertical_at(caret, lines, current.x)
    }

    pub fn move_vertical_at(&self, caret: Caret, lines: i32, preferred_x: f32) -> Caret {
        let current = self.caret_rect(caret);
        let current_line = self
            .lines
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.top - current.y)
                    .abs()
                    .partial_cmp(&(b.top - current.y).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(0, |(index, _)| index);
        let target_line = (current_line as i32 + lines)
            .clamp(0, self.lines.len().saturating_sub(1) as i32) as usize;
        let Some(line) = self.lines.get(target_line) else {
            return caret;
        };
        line.caret_stops(self.width)
            .into_iter()
            .min_by(|a, b| {
                (a.x - preferred_x)
                    .abs()
                    .partial_cmp(&(b.x - preferred_x).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(caret, |stop| stop.caret)
    }

    fn closest_line(&self, y: f32) -> Option<&ShapedLine> {
        self.lines.iter().min_by(|a, b| {
            let distance = |line: &ShapedLine| {
                if y < line.top {
                    line.top - y
                } else if y > line.top + line.height {
                    y - (line.top + line.height)
                } else {
                    0.0
                }
            };
            distance(a)
                .partial_cmp(&distance(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    }

    pub fn debug_dump(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "ShapedDoc width={:.1} font={:.1} lines={}\n",
            self.width,
            self.font_size,
            self.lines.len()
        ));
        for (i, line) in self.lines.iter().enumerate() {
            out.push_str(&format!(
                "line {i} rtl={} top={:.1} h={:.1} visual={:?}\n",
                line.rtl,
                line.top,
                line.height,
                line.visual_plaintext()
            ));
            for (gi, glyph) in line.glyphs.iter().enumerate() {
                out.push_str(&format!(
                    "  [{gi:02}] x={:7.1} w={:6.1} lvl={} {:?} chars={}..{}\n",
                    glyph.x, glyph.w, glyph.level, glyph.cluster, glyph.start_char, glyph.end_char
                ));
            }
        }
        out
    }

    pub fn problems(&self) -> Vec<LayoutProblem> {
        let mut problems = Vec::new();
        for (line_i, line) in self.lines.iter().enumerate() {
            for glyph in &line.glyphs {
                if glyph.cluster.trim().is_empty() {
                    continue;
                }
                if glyph.x < -1.0 || glyph.x + glyph.w > self.width + 1.0 {
                    problems.push(LayoutProblem {
                        line: line_i,
                        kind: ProblemKind::OffCanvas,
                        detail: format!(
                            "cluster {:?} x={:.1} w={:.1} width={:.1}",
                            glyph.cluster, glyph.x, glyph.w, self.width
                        ),
                    });
                }
            }
            let mut by_x: Vec<&ShapedGlyph> = line
                .glyphs
                .iter()
                .filter(|g| !g.cluster.trim().is_empty() && g.w >= 0.5)
                .collect();
            by_x.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            for pair in by_x.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let overlap = (a.x + a.w) - b.x;
                if overlap > a.w.min(b.w) * 0.5 {
                    problems.push(LayoutProblem {
                        line: line_i,
                        kind: ProblemKind::Overlap,
                        detail: format!(
                            "{:?}@[{:.1}..{:.1}] overlaps {:?}@[{:.1}..{:.1}]",
                            a.cluster,
                            a.x,
                            a.x + a.w,
                            b.cluster,
                            b.x,
                            b.x + b.w
                        ),
                    });
                }
            }
            let visual = line.visual_plaintext();
            if visual.contains("relipmoc") && !visual.contains("compiler") {
                problems.push(LayoutProblem {
                    line: line_i,
                    kind: ProblemKind::ReversedLatin,
                    detail: format!("visual={visual:?}"),
                });
            }
            if visual.contains("x<2$$") || visual.contains("$$x<2") {
                problems.push(LayoutProblem {
                    line: line_i,
                    kind: ProblemKind::MissingText,
                    detail: format!("math dollars collapsed: visual={visual:?}"),
                });
            }
        }
        problems
    }
}

impl ShapedLine {
    fn caret_stops(&self, doc_width: f32) -> Vec<CaretStop> {
        if self.glyphs.is_empty() {
            return vec![CaretStop {
                x: if self.rtl { doc_width } else { 0.0 },
                caret: Caret::new(self.start_char, Affinity::After),
            }];
        }
        let mut stops = Vec::with_capacity(self.glyphs.len() * 2);
        for glyph in &self.glyphs {
            let rtl = glyph.level % 2 == 1;
            stops.push(CaretStop {
                x: if rtl { glyph.x + glyph.w } else { glyph.x },
                caret: Caret::new(glyph.start_char, Affinity::After),
            });
            stops.push(CaretStop {
                x: if rtl { glyph.x } else { glyph.x + glyph.w },
                caret: Caret::new(glyph.end_char, Affinity::Before),
            });
        }
        stops
    }

    pub fn visual_plaintext(&self) -> String {
        let mut glyphs: Vec<&ShapedGlyph> = self.glyphs.iter().collect();
        glyphs.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        glyphs.into_iter().map(|g| g.cluster.as_str()).collect()
    }

    pub fn contains_cluster_char(&self, ch: char) -> bool {
        self.glyphs.iter().any(|g| g.cluster.contains(ch))
    }

    pub fn xs_spelling(&self, target: &str) -> Option<Vec<f32>> {
        let mut glyphs: Vec<&ShapedGlyph> = self
            .glyphs
            .iter()
            .filter(|g| !g.cluster.is_empty())
            .collect();
        glyphs.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        for start in 0..glyphs.len() {
            let mut built = String::new();
            let mut xs = Vec::new();
            for glyph in &glyphs[start..] {
                built.push_str(&glyph.cluster);
                xs.push(glyph.x);
                if built == target {
                    return Some(xs);
                }
                if !target.starts_with(&built) {
                    break;
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct CaretStop {
    x: f32,
    caret: Caret,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../samples/bilingual-article.typ");
    const WIDTH: f32 = 640.0;

    fn shape_sample() -> ShapedDoc {
        let mut engine = LayoutEngine::new();
        engine.shape(SAMPLE, WIDTH, 14.0)
    }

    #[test]
    fn mixed_hebrew_english_produces_both_directions() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape("שלום hello $x$", WIDTH, 14.0);
        assert!(doc.has_rtl_glyph(), "Hebrew should produce odd BiDi levels");
        assert!(
            doc.has_ltr_glyph(),
            "Latin/math should produce even BiDi levels"
        );
    }

    #[test]
    fn bilingual_sample_keeps_hebrew_and_latin_on_canvas() {
        let doc = shape_sample();
        let dump = doc.debug_dump();
        let problems = doc.problems();
        assert!(problems.is_empty(), "layout problems: {problems:?}\n{dump}");

        let joined: String = doc.lines.iter().map(ShapedLine::visual_plaintext).collect();
        assert!(
            doc.paint_glyphs().any(|g| g.cluster.contains('ש')),
            "title Hebrew missing\n{dump}"
        );
        assert!(
            doc.paint_glyphs().any(|g| g.cluster.contains('ה')),
            "body Hebrew missing\n{dump}"
        );
        assert!(
            joined.contains("compiler"),
            "English must read LTR on screen, not reversed\n{dump}"
        );
        assert!(!joined.contains("relipmoc"), "English was reversed\n{dump}");
    }

    #[test]
    fn math_inside_hebrew_does_not_overlap_letters() {
        let doc = shape_sample();
        let dump = doc.debug_dump();
        let line = doc
            .lines
            .iter()
            .find(|line| line.visual_plaintext().contains("a") && line.contains_cluster_char('ה'))
            .expect("hebrew+math line");
        let math = line
            .glyphs
            .iter()
            .filter(|g| g.level % 2 == 0 && g.cluster.chars().any(|c| c.is_ascii_graphic()));
        let hebrew = line.glyphs.iter().filter(|g| g.level % 2 == 1);
        for latin in math {
            for he in hebrew.clone() {
                let overlap = (latin.x + latin.w).min(he.x + he.w) - latin.x.max(he.x);
                assert!(
                    overlap < 1.0,
                    "math {:?} overlaps Hebrew {:?}\n{dump}",
                    latin.cluster,
                    he.cluster
                );
            }
        }
    }

    fn raster(text: &str, width: f32, height: f32) -> RasterPixmap {
        let mut engine = LayoutEngine::new();
        engine.rasterize(text, width, height, 14.0, [28, 25, 23, 255])
    }

    #[test]
    fn hebrew_glyphs_produce_ink() {
        let pixmap = raster("שלום", 400.0, 40.0);
        let ink = pixmap.ink_count(24);
        assert!(
            ink > 80,
            "Hebrew should rasterize real glyphs, got {ink} ink pixels"
        );
        let (min_x, _, max_x, _) = pixmap.ink_bounds(24).expect("Hebrew ink bounds");
        let center = (min_x + max_x) / 2;
        assert!(
            center > pixmap.width / 2,
            "RTL Hebrew should sit on the right, center={center} width={}",
            pixmap.width
        );
    }

    #[test]
    fn latin_glyphs_produce_ink_on_the_left() {
        let pixmap = raster("Hello", 400.0, 40.0);
        let ink = pixmap.ink_count(24);
        assert!(ink > 80, "Latin should rasterize, got {ink} ink pixels");
        let (min_x, _, max_x, _) = pixmap.ink_bounds(24).expect("Latin ink bounds");
        let center = (min_x + max_x) / 2;
        assert!(
            center < pixmap.width / 2,
            "LTR Latin should sit on the left, center={center} width={}",
            pixmap.width
        );
    }

    #[test]
    fn bilingual_sample_has_hebrew_and_latin_ink() {
        let pixmap = raster(SAMPLE, 640.0, 280.0);
        let ink = pixmap.ink_count(24);
        assert!(ink > 400, "sample should paint, got {ink} ink pixels");
        let left = pixmap.ink_in_columns(0, 200, 24);
        let right = pixmap.ink_in_columns(440, 640, 24);
        assert!(
            right > 40,
            "RTL Hebrew should leave ink on the right, right={right} left={left}"
        );
        assert!(
            left > 20,
            "Latin / markup should leave ink on the left, left={left} right={right}"
        );
        if let Ok(dir) = std::env::var("TYPHEME_DUMP_RASTER") {
            let path = std::path::Path::new(&dir).join("bilingual-article.ppm");
            pixmap.write_ppm(&path).expect("dump raster");
        }
        if std::env::var("TYPHEME_DUMP_LAYOUT").is_ok() {
            eprintln!("{}", shape_sample().debug_dump());
        }
    }

    fn visual_of(text: &str) -> (String, String) {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape(text, WIDTH, 14.0);
        let visual: String = doc.lines.iter().map(ShapedLine::visual_plaintext).collect();
        (visual, doc.debug_dump())
    }

    #[test]
    fn typst_math_dollars_stay_paired_in_hebrew() {
        let (visual, dump) = visual_of("התנאי $x<2$ נשאר.");
        assert!(
            visual.contains("$x<2$"),
            "expected isolated $x<2$, got {visual:?}\n{dump}"
        );
        assert!(
            !visual.contains("x<2$$") && !visual.contains("$$x<2"),
            "dollars collapsed: {visual:?}\n{dump}"
        );
    }

    #[test]
    fn typst_raw_and_hash_stay_ltr_in_hebrew() {
        let (visual, dump) = visual_of("קוד `let x = 1` וגם #count(3).");
        assert!(
            visual.contains("`let x = 1`"),
            "raw ticks split: {visual:?}\n{dump}"
        );
        assert!(
            visual.contains("#count(3)"),
            "hash call split: {visual:?}\n{dump}"
        );
    }

    #[test]
    fn bilingual_sample_keeps_math_dollar_pairs() {
        let doc = shape_sample();
        let dump = doc.debug_dump();
        let joined: String = doc.lines.iter().map(ShapedLine::visual_plaintext).collect();
        assert!(
            joined.contains("$a^2 + b^2 = c^2$") || joined.contains("$a^2+b^2=c^2$"),
            "sample math dollars split\n{dump}"
        );
        assert!(joined.contains("$x<2$"), "sample $x<2$ collapsed\n{dump}");
        assert!(!joined.contains("x<2$$"), "sample still has x<2$$\n{dump}");
    }

    #[test]
    fn hit_test_round_trips_mixed_script_caret() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape("עברית hello עברית", WIDTH, 14.0);
        let target = doc
            .paint_glyphs()
            .find(|glyph| glyph.cluster == "h")
            .expect("latin glyph");
        let expected = Caret::new(target.start_char, Affinity::After);
        let rect = doc.caret_rect(expected);
        assert_eq!(
            doc.hit_test(rect.x, rect.y + rect.height / 2.0).offset,
            expected.offset
        );
    }

    #[test]
    fn second_line_offsets_are_document_relative() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape("first\nשלום", WIDTH, 14.0);
        let shin = doc
            .paint_glyphs()
            .find(|glyph| glyph.cluster.contains('ש'))
            .expect("second-line Hebrew glyph");
        assert_eq!(shin.start_char, 6);
    }

    #[test]
    fn mixed_selection_produces_visual_rectangles() {
        let mut engine = LayoutEngine::new();
        let text = "אבג hello דהו";
        let doc = engine.shape(text, WIDTH, 14.0);
        let multi = (0..text.chars().count()).find_map(|start| {
            (start + 1..=text.chars().count()).find_map(|end| {
                let rects = doc.selection_rects(Selection::new(start, end));
                (rects.len() >= 2).then_some(rects)
            })
        });
        let rects = multi.expect("mixed BiDi line should have a disjoint visual selection");
        assert!(
            rects
                .iter()
                .all(|rect| rect.width > 0.0 && rect.height > 0.0),
            "{rects:?}"
        );
    }

    #[test]
    fn visual_caret_walk_is_monotonic_across_bidi_and_math() {
        let text = "עברית hello $x<2$ ועוד";
        let mut engine = LayoutEngine::new();
        let doc = engine.shape(text, WIDTH, 14.0);
        let line = doc.lines.first().expect("layout line");
        let mut caret = doc.hit_test(-100.0, line.top + line.height / 2.0);
        let mut previous_x = doc.caret_rect(caret).x;
        let mut visited = vec![caret];

        for _ in 0..doc.paint_glyphs().count() * 3 {
            let next = doc.move_visual(caret, VisualDirection::Right);
            if next == caret {
                break;
            }
            let x = doc.caret_rect(next).x;
            assert!(
                x + 0.1 >= previous_x,
                "visual Right moved backwards: {previous_x} -> {x}\n{}",
                doc.debug_dump()
            );
            assert!(
                next.offset <= text.chars().count(),
                "caret escaped source text"
            );
            assert!(!visited.contains(&next), "visual caret entered a cycle");
            visited.push(next);
            previous_x = x;
            caret = next;
        }

        assert!(
            visited.len() > text.chars().count() / 2,
            "caret walk skipped most visual stops: {visited:?}"
        );
    }

    #[test]
    fn production_bidi_corpus_passes_ninety_percent() {
        let cases = [
            "שלום hello עולם",
            "שלום, hello!",
            "(שלום) hello",
            "\"שלום\" hello",
            "שלום — hello — עולם",
            "שלום 123 hello",
            "שלום hello@example.com",
            "שלום https://example.com/path",
            "שלום $x + 1$ סוף",
            "שלום $a^2 + b^2 = c^2$ סוף",
            "שלום `code()` סוף",
            "שלום ```let x = 1``` סוף",
            "שלום #strong[hello] סוף",
            "שלום @reference סוף",
            "שלום <label-name> סוף",
            "שלום // comment in English",
            "שלום /* block comment */ סוף",
            "אבג hello (world) דהו",
            "שורה ארוכה עם English words that should wrap without reversing anything at all",
            "שלום LTR_Identifier_42 סוף",
            "שלום [hello?] כן!",
            "עברית + English + $x<2$",
        ];
        let mut engine = LayoutEngine::new();
        let passed = cases
            .iter()
            .filter(|text| {
                let doc = engine.shape(text, 360.0, 14.0);
                let visual: String = doc.lines.iter().map(ShapedLine::visual_plaintext).collect();
                let ascii_words = text
                    .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .filter(|word| word.len() >= 2);
                doc.problems().is_empty()
                    && ascii_words.into_iter().all(|word| visual.contains(word))
            })
            .count();
        assert!(
            passed * 10 >= cases.len() * 9,
            "BiDi corpus pass rate was {passed}/{}",
            cases.len()
        );
    }

    #[test]
    fn typst_syntax_spans_receive_distinct_colors() {
        let text = "שלום $x + 1$ `raw` #strong[hello] // comment";
        let attrs = Attrs::new()
            .family(Family::Monospace)
            .color(Color::rgb(20, 20, 20));
        let spans = syntax_spans(text, &attrs, Carry::None);
        let colors: std::collections::HashSet<_> = spans
            .iter()
            .filter_map(|(_, attrs)| attrs.color_opt)
            .collect();
        assert!(colors.len() >= 4, "syntax palette collapsed: {spans:?}");
    }

    #[test]
    fn pagebreak_and_multiline_cases_are_syntax_colored() {
        let attrs = Attrs::new()
            .family(Family::Monospace)
            .color(Color::rgb(20, 20, 20));
        let code = Color::rgb(30, 132, 138);
        let page = syntax_spans("#pagebreak()", &attrs, Carry::None);
        assert!(
            page.iter()
                .any(|(text, attrs)| text.contains("pagebreak") && attrs.color_opt == Some(code)),
            "pagebreak should be code-colored, got {page:?}"
        );
        let cases = syntax_spans("cases(", &attrs, Carry::Math);
        assert!(
            cases.iter().any(|(text, attrs)| {
                text.contains("cases")
                    && attrs
                        .color_opt
                        .is_some_and(|color| color != Color::rgb(20, 20, 20))
            }),
            "cases inside continued math should be colored, got {cases:?}"
        );
        let prose = syntax_spans("cases(", &attrs, Carry::None);
        assert!(
            prose.iter().all(|(_, attrs)| {
                attrs.color_opt == Some(Color::rgb(20, 20, 20)) || attrs.color_opt.is_none()
            }),
            "the word cases outside math stays body text, got {prose:?}"
        );
    }

    #[test]
    fn selection_highlight_stays_on_glyphs_after_font_change() {
        let text = "Hello font change";
        let mut engine = LayoutEngine::new();
        engine.set_font_family("Segoe UI");
        let segoe = engine.selection_rects(
            FrameInput {
                text,
                epoch: 1,
                width: 480.8,
                font_size: 15.0,
            },
            Selection::new(0, 5),
            0.0,
            120.0,
        );
        engine.set_font_family("Cascadia Mono");
        let mono = engine.selection_rects(
            FrameInput {
                text,
                epoch: 1,
                width: 480.0,
                font_size: 15.0,
            },
            Selection::new(0, 5),
            0.0,
            120.0,
        );
        assert!(!segoe.is_empty() && !mono.is_empty());
        for rect in segoe.iter().chain(&mono) {
            assert_eq!(rect.x.fract(), 0.0, "highlight x {rect:?}");
            assert_eq!(rect.width.fract(), 0.0, "highlight width {rect:?}");
            assert!(rect.width >= 1.0);
        }
    }

    #[test]
    fn summary_interaction_layout_stays_under_50ms() {
        if cfg!(debug_assertions) {
            return;
        }
        let path = r"C:\Users\hnweb\Documents\university\linear2\summary.typ";
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| {
            (0..2200)
                .map(|index| format!("line {index} שלום English words"))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let mut engine = LayoutEngine::new();
        let warm = FrameInput {
            text: "warm",
            epoch: 1,
            width: 720.0,
            font_size: 15.0,
        };
        let _ = engine.caret_rect(warm, Caret::default());
        let frame = FrameInput {
            text: &text,
            epoch: 2,
            width: 720.0,
            font_size: 15.0,
        };
        let started = std::time::Instant::now();
        let _ = engine.caret_rect(frame, Caret::new(400, crate::selection::Affinity::After));
        let _ = engine.rasterize_window(frame, 0.0, 800.0, [28, 25, 23, 255]);
        let elapsed = started.elapsed();
        assert!(elapsed.as_millis() < 50, "nav+paint took {elapsed:?}");
    }
}
