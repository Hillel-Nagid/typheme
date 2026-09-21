use std::path::Path;

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache};

use crate::selection::{Affinity, Caret, Selection};
use crate::typst_isolate::{self, IsolateKind, is_bidi_isolate};

/// Owns the cosmic-text font db, a reusable shaping buffer, and a glyph cache.
pub struct LayoutEngine {
    font_system: FontSystem,
    buffer: Buffer,
    swash: SwashCache,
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
        let metrics = Metrics::relative(14.0, 1.4);
        let buffer = Buffer::new(&mut font_system, metrics);
        Self {
            font_system,
            buffer,
            swash: SwashCache::new(),
        }
    }

    /// Shape `text` the same way [`Self::rasterize`] paints it, so scroll height
    /// and hit testing use the lines that are actually on screen.
    fn relayout(&mut self, text: &str, width: f32, font_size: f32, color: Color) {
        let metrics = Metrics::relative(font_size.max(1.0), 1.4);
        self.buffer.set_metrics(metrics);
        self.buffer.set_size(Some(width.max(1.0)), None);
        let shaped = typst_isolate::with_ltr_isolates(text);
        let default_attrs = Attrs::new().family(Family::Monospace).color(color);
        let spans = syntax_spans(&shaped, &default_attrs);
        self.buffer
            .set_rich_text(spans, &default_attrs, Shaping::Advanced, None);
        self.buffer.shape_until_scroll(&mut self.font_system, false);
    }

    pub fn shape(&mut self, text: &str, width: f32, font_size: f32) -> ShapedDoc {
        let metrics = Metrics::relative(font_size.max(1.0), 1.4);
        self.relayout(text, width, font_size, Color::rgb(0, 0, 0));

        let mut source_line_starts = vec![0usize];
        for (char_i, ch) in text.chars().enumerate() {
            if ch == '\n' {
                source_line_starts.push(char_i + 1);
            }
        }

        let mut lines = Vec::new();
        for run in self.buffer.layout_runs() {
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for glyph in run.glyphs {
                let cluster = run
                    .text
                    .get(glyph.start..glyph.end)
                    .unwrap_or("")
                    .chars()
                    .filter(|ch| !is_bidi_isolate(*ch))
                    .collect::<String>();
                if cluster.is_empty() {
                    continue;
                }
                let line_start = source_line_starts.get(run.line_i).copied().unwrap_or(0);
                let start_char = line_start
                    + run.text[..glyph.start.min(run.text.len())]
                        .chars()
                        .filter(|ch| !is_bidi_isolate(*ch))
                        .count();
                let end_char = start_char + cluster.chars().count();
                glyphs.push(ShapedGlyph {
                    x: glyph.x,
                    y: run.line_top,
                    w: glyph.w,
                    level: glyph.level.number(),
                    start_char,
                    end_char,
                    cluster,
                });
            }
            lines.push(ShapedLine {
                source_line: run.line_i,
                start_char: source_line_starts.get(run.line_i).copied().unwrap_or(0),
                top: run.line_top,
                height: run.line_height,
                rtl: run.rtl,
                glyphs,
            });
        }

        ShapedDoc {
            width,
            font_size,
            line_height: metrics.line_height,
            lines,
        }
    }

    /// Shape `text` once with rich attrs and rasterize every glyph, including Hebrew fallbacks.
    ///
    /// Previously this shaped plain text (for height) then reshaped rich text for draw — two
    /// full cosmic-text passes per pixmap. One rich pass is enough.
    pub fn rasterize(
        &mut self,
        text: &str,
        width: f32,
        height: f32,
        font_size: f32,
        color: [u8; 4],
    ) -> RasterPixmap {
        let metrics = Metrics::relative(font_size.max(1.0), 1.4);
        let color = Color::rgba(color[0], color[1], color[2], color[3]);
        self.relayout(text, width, font_size, color);

        let content_h = self
            .buffer
            .layout_runs()
            .last()
            .map(|run| run.line_top + run.line_height)
            .unwrap_or(metrics.line_height);
        let w = width.max(1.0).ceil() as u32;
        let h = height.max(content_h).max(1.0).ceil() as u32;
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        self.buffer.draw(
            &mut self.font_system,
            &mut self.swash,
            color,
            |x, y, gw, gh, pixel| {
                blit_rect(&mut pixels, [w, h], [x, y, gw as i32, gh as i32], pixel);
            },
        );
        RasterPixmap {
            width: w,
            height: h,
            pixels,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyntaxKind {
    Plain,
    Math,
    Raw,
    Code,
    Comment,
    Link,
}

fn syntax_spans<'a>(
    text: &'a str,
    default_attrs: &Attrs<'static>,
) -> Vec<(&'a str, Attrs<'static>)> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut kinds = vec![SyntaxKind::Plain; text.len()];
    for span in typst_isolate::ltr_spans(text) {
        let kind = match span.kind {
            IsolateKind::Math => SyntaxKind::Math,
            IsolateKind::Raw => SyntaxKind::Raw,
            IsolateKind::Comment => SyntaxKind::Comment,
            IsolateKind::Url | IsolateKind::Label | IsolateKind::Ref => SyntaxKind::Link,
            IsolateKind::Hash => SyntaxKind::Code,
        };
        for slot in &mut kinds[span.range] {
            *slot = kind;
        }
    }

    let attrs_for = |kind| {
        default_attrs.clone().color(match kind {
            SyntaxKind::Plain => default_attrs.color_opt.unwrap_or(Color::rgb(32, 32, 32)),
            SyntaxKind::Math => Color::rgb(151, 88, 196),
            SyntaxKind::Raw => Color::rgb(204, 112, 45),
            SyntaxKind::Code => Color::rgb(30, 132, 138),
            SyntaxKind::Comment => Color::rgb(116, 126, 132),
            SyntaxKind::Link => Color::rgb(53, 115, 184),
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

fn blit_rect(pixels: &mut [u8], canvas: [u32; 2], rect: [i32; 4], color: Color) {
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
            .chunks_exact(4)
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
        for px in self.pixels.chunks_exact(4) {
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

    /// Distance from the top of the first line to the bottom of the last one.
    pub fn content_height(&self) -> f32 {
        let top = self
            .lines
            .first()
            .map(|line| line.top.min(0.0))
            .unwrap_or(0.0);
        let bottom = self
            .lines
            .last()
            .map(|line| line.top + line.height)
            .unwrap_or(self.line_height);
        (bottom - top).max(self.line_height)
    }

    pub fn paint_glyphs(&self) -> impl Iterator<Item = &ShapedGlyph> {
        self.lines.iter().flat_map(|line| line.glyphs.iter())
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Caret {
        let Some(line) = self.closest_line(y) else {
            return Caret::default();
        };
        let stops = line.caret_stops();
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
            for stop in line.caret_stops() {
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
        if let Some(rect) = fallback {
            return rect;
        }
        // Document end sits one past the last glyph when the source ends in a
        // newline that cosmic-text does not turn into its own caret stop.
        // Leaving that caret at y=0 kept Ctrl+End and select-all from scrolling.
        let line = self
            .lines
            .iter()
            .rev()
            .find(|line| line.start_char <= caret.offset)
            .or_else(|| self.lines.last());
        if let Some(line) = line {
            let stops = line.caret_stops();
            if let Some(stop) = stops
                .iter()
                .min_by_key(|stop| (stop.caret.offset.abs_diff(caret.offset), stop.x.to_bits()))
            {
                return TextRect {
                    x: stop.x,
                    y: line.top,
                    width: 1.5,
                    height: line.height,
                };
            }
        }
        TextRect {
            x: 0.0,
            y: 0.0,
            width: 1.5,
            height: self.line_height,
        }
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

    /// Underlines for a diagnostic range. Blank and whitespace-only lines get a
    /// short mark; adjacent glyphs merge, but a gap between BiDi runs does not
    /// become one bar across the line.
    pub fn underline_rects(&self, range: std::ops::Range<usize>) -> Vec<TextRect> {
        if range.is_empty() {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let line_end = self
                .lines
                .get(index + 1)
                .map(|next| next.start_char)
                .unwrap_or(usize::MAX);
            if line_end <= range.start || line.start_char >= range.end {
                continue;
            }
            let mut glyphs: Vec<&ShapedGlyph> = line
                .glyphs
                .iter()
                .filter(|glyph| {
                    glyph.w > 0.0 && glyph.end_char > range.start && glyph.start_char < range.end
                })
                .collect();
            if glyphs.is_empty() {
                let mark_w = 14.0_f32.min(self.width.max(14.0));
                let x = if line.rtl {
                    (self.width - mark_w).max(0.0)
                } else {
                    0.0
                };
                rects.push(TextRect {
                    x,
                    y: line.top,
                    width: mark_w,
                    height: line.height,
                });
                continue;
            }
            glyphs.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            for glyph in glyphs {
                if let Some(last) = rects.last_mut()
                    && (last.y - line.top).abs() < 0.1
                    && glyph.x <= last.x + last.width + 3.0
                    && glyph.x + 0.5 >= last.x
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
                let mut stops = line.caret_stops();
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
        let x = self.caret_rect(caret).x;
        self.move_vertical_at(caret, lines, x)
    }

    /// Move `lines` visual rows and hit-test at `x`, so a blank line does not
    /// forget the column the caret came from.
    pub fn move_vertical_at(&self, caret: Caret, lines: i32, x: f32) -> Caret {
        if self.lines.is_empty() {
            return Caret::default();
        }
        let current = self.caret_rect(caret);
        let index = self
            .line_index_at(current.y + current.height * 0.5)
            .unwrap_or(0);
        let next = if lines > 0 {
            index
                .saturating_add(lines as usize)
                .min(self.lines.len() - 1)
        } else {
            index.saturating_sub(lines.unsigned_abs() as usize)
        };
        let line = &self.lines[next];
        self.hit_test(x, line.top + line.height * 0.5)
    }

    fn line_index_at(&self, y: f32) -> Option<usize> {
        self.lines
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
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
            .map(|(index, _)| index)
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
    fn caret_stops(&self) -> Vec<CaretStop> {
        if self.glyphs.is_empty() {
            return vec![CaretStop {
                x: 0.0,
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
        let spans = syntax_spans(text, &attrs);
        let colors: std::collections::HashSet<_> = spans
            .iter()
            .filter_map(|(_, attrs)| attrs.color_opt)
            .collect();
        assert!(colors.len() >= 4, "syntax palette collapsed: {spans:?}");
    }

    #[test]
    fn raster_height_matches_shaped_content() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape(SAMPLE, 360.0, 14.0);
        let pixmap = engine.rasterize(SAMPLE, 360.0, doc.content_height(), 14.0, [20, 20, 20, 255]);
        let shaped = doc.content_height().ceil() as i32;
        assert!(
            (pixmap.height as i32 - shaped).abs() <= 2,
            "shaped {shaped}px pixmap {}px\n{}",
            pixmap.height,
            doc.debug_dump()
        );
        assert!(
            doc.lines.first().is_none_or(|line| line.top >= -0.5),
            "first line starts above the canvas: {line:?}",
            line = doc.lines.first()
        );
    }

    #[test]
    fn document_end_caret_sits_on_the_last_line() {
        let mut engine = LayoutEngine::new();
        let text = format!("{SAMPLE}\n");
        let doc = engine.shape(&text, 280.0, 14.0);
        let end = text.chars().count();
        let rect = doc.caret_rect(Caret::new(end, Affinity::After));
        let last = doc.lines.last().expect("lines");
        assert!(
            (rect.y - last.top).abs() < 0.5,
            "end caret y {:.1} last line {:.1} content {:.1}",
            rect.y,
            last.top,
            doc.content_height()
        );
        assert!(
            rect.y > doc.lines[0].top + last.height,
            "end caret stayed on the first line: y {:.1}",
            rect.y
        );
    }

    #[test]
    fn narrower_width_grows_content_height() {
        let mut engine = LayoutEngine::new();
        let wide = engine.shape(SAMPLE, 640.0, 14.0).content_height();
        let narrow = engine.shape(SAMPLE, 220.0, 14.0).content_height();
        assert!(
            narrow > wide + 10.0,
            "wrapping should make the scroll range taller: wide={wide} narrow={narrow}"
        );
    }

    #[test]
    fn sticky_x_survives_blank_line_into_hebrew() {
        let mut engine = LayoutEngine::new();
        let text = format!("{}\n\n{}", "a".repeat(40), "ש".repeat(30));
        let doc = engine.shape(&text, 500.0, 14.0);
        assert!(doc.lines.len() >= 3, "{}", doc.debug_dump());
        let y0 = doc.lines[0].top + doc.lines[0].height / 2.0;
        let start = doc.hit_test(300.0, y0);
        let x = doc.caret_rect(start).x;
        let mid = doc.move_vertical_at(start, 1, x);
        assert_eq!(
            mid.offset,
            doc.lines[1].start_char,
            "blank line should keep its own offset; mid={mid:?}\n{}",
            doc.debug_dump()
        );
        let end = doc.move_vertical_at(mid, 1, x);
        let from_left = doc.hit_test(0.0, doc.lines[2].top + doc.lines[2].height / 2.0);
        assert_ne!(
            end.offset,
            from_left.offset,
            "Down from a blank line collapsed to x=0; end={end:?} left={from_left:?}\n{}",
            doc.debug_dump()
        );
        let landed = doc.caret_rect(end).x;
        assert!(
            (landed - x).abs() < 24.0,
            "column lost across the blank line: from {x} to {landed} end={end:?}\n{}",
            doc.debug_dump()
        );
    }

    #[test]
    fn underline_on_blank_line_is_a_short_mark() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape("ab\n\ncd", 400.0, 14.0);
        let start = doc.lines[1].start_char;
        let end = doc.lines[2].start_char;
        let rects = doc.underline_rects(start..end);
        assert_eq!(rects.len(), 1, "rects={rects:?}\n{}", doc.debug_dump());
        assert!(rects[0].width < 40.0 && rects[0].width > 4.0, "{rects:?}");
    }

    #[test]
    fn underline_on_latin_island_does_not_span_the_line() {
        let mut engine = LayoutEngine::new();
        let text = "אבג hello דהו";
        let doc = engine.shape(text, 400.0, 14.0);
        let rects = doc.underline_rects(4..9);
        assert!(!rects.is_empty(), "{}", doc.debug_dump());
        let max_w = rects.iter().map(|rect| rect.width).fold(0.0, f32::max);
        let line_w: f32 = doc.lines[0].glyphs.iter().map(|glyph| glyph.w).sum();
        assert!(
            max_w < line_w * 0.75,
            "latin island underline became a full-width bar: max={max_w} line={line_w} rects={rects:?}\n{}",
            doc.debug_dump()
        );
    }
}
