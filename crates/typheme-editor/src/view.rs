//! Viewport layout: a Fenwick height map plus a small cache of shaped lines.
//!
//! Unmeasured lines keep a monospace estimate. A line is shaped only when it
//! enters the viewport (or a caret/hit-test asks for it), so scroll and paint
//! stay proportional to the window rather than the document.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;

use crate::layout::{LayoutEngine, RasterPixmap, TextRect, VisualDirection};
use crate::selection::{Affinity, Caret};
use crate::typst_isolate::{Carry, carry_after, isolate_line};

const LINE_CACHE: usize = 256;
const MILLI: f32 = 64.0;

pub(crate) struct ViewCache {
    epoch: u64,
    width: f32,
    font_size: f32,
    line_height: f32,
    advance: f32,
    advance_font: f32,
    ready: bool,
    line_bytes: Vec<usize>,
    line_chars: Vec<usize>,
    carry: Vec<u8>,
    heights: Vec<u64>,
    exact: Vec<u8>,
    fenwick: Fenwick,
    rows: HashMap<u32, Vec<CompactRow>>,
    order: VecDeque<u32>,
    pixels: Vec<u8>,
    color: [u8; 4],
    stamp: Option<Stamp>,
}

#[derive(Clone)]
struct CompactRow {
    height: f32,
    rtl: bool,
    glyphs: Vec<CompactGlyph>,
}

#[derive(Clone, Copy)]
struct CompactGlyph {
    x: f32,
    w: f32,
    level: u8,
    start_char: usize,
    end_char: usize,
}

struct Stamp {
    epoch: u64,
    width: u32,
    height: u32,
    font_bits: u32,
    color: [u8; 4],
    scroll: i32,
}

struct Fenwick {
    tree: Vec<u64>,
    n: usize,
}

impl Fenwick {
    fn from_values(values: &[u64]) -> Self {
        let mut fenwick = Self {
            tree: vec![0; values.len() + 1],
            n: values.len(),
        };
        for (index, value) in values.iter().copied().enumerate() {
            fenwick.add(index, value as i64);
        }
        fenwick
    }

    fn add(&mut self, index: usize, delta: i64) {
        if delta == 0 || self.n == 0 {
            return;
        }
        let mut cursor = index + 1;
        while cursor <= self.n {
            if delta > 0 {
                self.tree[cursor] = self.tree[cursor].saturating_add(delta as u64);
            } else {
                self.tree[cursor] = self.tree[cursor].saturating_sub((-delta) as u64);
            }
            cursor += cursor.isolate_lowest_one();
        }
    }

    fn prefix(&self, index: usize) -> u64 {
        let mut cursor = index.min(self.n);
        let mut sum = 0u64;
        while cursor > 0 {
            sum += self.tree[cursor];
            cursor -= cursor.isolate_lowest_one();
        }
        sum
    }

    fn total(&self) -> u64 {
        self.prefix(self.n)
    }

    /// Line whose half-open pixel span contains `target` milli-pixels.
    fn find_index(&self, target: u64) -> usize {
        if self.n == 0 {
            return 0;
        }
        let mut index = 0usize;
        let mut bit = self.n.next_power_of_two();
        let mut acc = 0u64;
        while bit > 0 {
            let next = index + bit;
            if next <= self.n && acc + self.tree[next] <= target {
                index = next;
                acc += self.tree[next];
            }
            bit >>= 1;
        }
        index.min(self.n - 1)
    }
}

impl ViewCache {
    pub(crate) fn new() -> Self {
        Self {
            epoch: u64::MAX,
            width: 0.0,
            font_size: 0.0,
            line_height: 1.0,
            advance: 0.0,
            advance_font: 0.0,
            ready: false,
            line_bytes: Vec::new(),
            line_chars: Vec::new(),
            carry: Vec::new(),
            heights: Vec::new(),
            exact: Vec::new(),
            fenwick: Fenwick::from_values(&[]),
            rows: HashMap::new(),
            order: VecDeque::new(),
            pixels: Vec::new(),
            color: [0, 0, 0, 255],
            stamp: None,
        }
    }

    pub(crate) fn pixels_cap(&self) -> usize {
        self.pixels.capacity()
    }
}

impl LayoutEngine {
    pub(crate) fn sync_view(&mut self, text: &str, epoch: u64, width: f32, font_size: f32) {
        let width = width.max(1.0);
        let font_size = font_size.max(1.0);
        if self.view.ready
            && self.view.epoch == epoch
            && (self.view.width - width).abs() < 0.5
            && (self.view.font_size - font_size).abs() < 0.01
        {
            return;
        }
        let text_changed = !self.view.ready || self.view.epoch != epoch;
        self.view.width = width;
        self.view.font_size = font_size;
        self.view.line_height =
            crate::layout::snapped_metrics(font_size, self.line_height_ratio).line_height;
        if (self.view.advance_font - font_size).abs() > 0.01 || self.view.advance <= 0.0 {
            let rows = self.layout_rows("M", 10_000.0, font_size, 0, false, None);
            self.view.advance = rows
                .first()
                .and_then(|row| row.glyphs.first())
                .map(|glyph| glyph.w)
                .filter(|advance| *advance > 0.5)
                .unwrap_or(font_size * 0.6);
            self.view.advance_font = font_size;
        }
        if text_changed {
            self.rebuild_lines(text);
            self.view.epoch = epoch;
            self.view.ready = true;
        } else {
            self.reestimate(text);
        }
        self.view.rows.clear();
        self.view.order.clear();
        self.view.stamp = None;
    }

    pub(crate) fn exact_all_lines(&mut self, text: &str) {
        let count = self.view.line_chars.len();
        for line in 0..count {
            self.ensure_line(text, line);
        }
    }

    pub(crate) fn view_content_height(&self) -> f32 {
        let height = self.view.fenwick.total() as f32 / MILLI;
        height.max(self.view.line_height)
    }

    pub(crate) fn paint_view(
        &mut self,
        text: &str,
        scroll: f32,
        width: f32,
        height: f32,
        font_size: f32,
        color: [u8; 4],
    ) -> RasterPixmap {
        let epoch = self.view.epoch;
        self.sync_view(text, epoch, width, font_size);
        if self.view.color != color {
            self.view.color = color;
            self.view.rows.clear();
            self.view.order.clear();
            self.view.exact.fill(0);
            self.view.stamp = None;
        }
        let scroll = scroll.max(0.0);
        let width_px = width.max(1.0).ceil() as u32;
        let height_px = height.max(1.0).ceil() as u32;
        let needed = width_px as usize * height_px as usize * 4;
        let size_changed = self.view.pixels.len() != needed;
        if self.view.pixels.len() != needed {
            self.view.pixels.clear();
            self.view.pixels.resize(needed, 0);
        }
        let scroll_i = scroll.floor() as i32;
        let font_bits = font_size.to_bits();
        let stamp = self.view.stamp.as_ref().map(|stamp| Stamp {
            epoch: stamp.epoch,
            width: stamp.width,
            height: stamp.height,
            font_bits: stamp.font_bits,
            color: stamp.color,
            scroll: stamp.scroll,
        });
        let mut blitted = false;
        if !size_changed
            && let Some(stamp) = stamp.as_ref()
            && stamp.epoch == self.view.epoch
            && stamp.width == width_px
            && stamp.height == height_px
            && stamp.font_bits == font_bits
            && stamp.color == color
        {
            let dy = scroll_i - stamp.scroll;
            if dy != 0 && dy.unsigned_abs() < height_px {
                shift_pixels(&mut self.view.pixels, width_px, dy);
                blitted = true;
            }
        }
        if !blitted {
            self.view.pixels.fill(0);
        }

        let mut height_changed = false;
        for _ in 0..2 {
            let (first, last) = self.visible_lines(scroll, height);
            let mut changed = false;
            for line in first..=last {
                changed |= self.ensure_line(text, line);
            }
            height_changed |= changed;
            if !changed {
                break;
            }
        }
        if height_changed && blitted {
            self.view.pixels.fill(0);
            blitted = false;
        }

        let (first, last) = self.visible_lines(scroll, height);
        let preserved = if blitted {
            let previous = stamp.as_ref().map(|stamp| stamp.scroll).unwrap_or(scroll_i);
            Some(preserved_rows(scroll_i - previous, height_px as i32))
        } else {
            None
        };
        for line in first..=last {
            let top = self.line_top(line);
            let line_h = self.line_span(line);
            let y0 = (top - scroll).floor() as i32;
            let y1 = (top + line_h - scroll).ceil() as i32;
            let clean = preserved
                .as_ref()
                .is_some_and(|rows| rows.start <= y0 && y1 <= rows.end);
            if clean {
                continue;
            }
            if blitted {
                clear_rows(&mut self.view.pixels, width_px, y0, y1);
            }
            self.draw_line(text, line, scroll_i, width_px, height_px, color);
        }
        self.view.stamp = Some(Stamp {
            epoch: self.view.epoch,
            width: width_px,
            height: height_px,
            font_bits,
            color,
            scroll: scroll_i,
        });
        RasterPixmap {
            width: width_px,
            height: height_px,
            pixels: self.view.pixels.clone(),
        }
    }

    pub(crate) fn hit_test_view(&mut self, text: &str, x: f32, y: f32) -> Caret {
        if self.view.line_chars.is_empty() {
            return Caret::new(0, Affinity::After);
        }
        let line = self
            .view
            .fenwick
            .find_index(px_milli(y.max(0.0)))
            .min(self.view.line_chars.len() - 1);
        self.ensure_line(text, line);
        let top = self.line_top(line);
        let rows = self.cached_rows(line);
        let local = (y - top).max(0.0);
        let mut cursor = 0.0f32;
        let mut chosen = 0usize;
        for (index, row) in rows.iter().enumerate() {
            chosen = index;
            if local < cursor + row.height {
                break;
            }
            cursor += row.height;
        }
        let Some(row) = rows.get(chosen) else {
            return Caret::new(self.view.line_chars[line], Affinity::After);
        };
        closest_stop(
            &caret_stops(row, self.view.line_chars[line], self.view.width),
            x,
        )
    }

    pub(crate) fn caret_rect_view(&mut self, text: &str, caret: Caret) -> TextRect {
        if self.view.line_chars.is_empty() {
            return TextRect {
                x: 0.0,
                y: 0.0,
                width: 1.5,
                height: self.view.line_height,
            };
        }
        let line = self.line_for_char(caret.offset);
        self.ensure_line(text, line);
        let top = self.line_top(line);
        let rows = self.cached_rows(line);
        let mut rel = 0.0f32;
        let mut fallback = None;
        for row in &rows {
            for stop in caret_stops(row, self.view.line_chars[line], self.view.width) {
                if stop.caret.offset != caret.offset {
                    continue;
                }
                let rect = TextRect {
                    x: stop.x,
                    y: top + rel,
                    width: 1.5,
                    height: row.height,
                };
                if stop.caret.affinity == caret.affinity {
                    return rect;
                }
                fallback = Some(rect);
            }
            rel += row.height;
        }
        fallback.unwrap_or(TextRect {
            x: if rows.first().is_some_and(|row| row.rtl) {
                self.view.width
            } else {
                0.0
            },
            y: top,
            width: 1.5,
            height: rows
                .first()
                .map(|row| row.height)
                .unwrap_or(self.view.line_height),
        })
    }

    pub(crate) fn move_visual_view(
        &mut self,
        text: &str,
        caret: Caret,
        direction: VisualDirection,
    ) -> Caret {
        if self.view.line_chars.is_empty() {
            return caret;
        }
        let line = self.line_for_char(caret.offset);
        self.ensure_line(text, line);
        let mut located = None;
        let rows = self.cached_rows(line);
        for (row_index, row) in rows.iter().enumerate() {
            let mut stops = caret_stops(row, self.view.line_chars[line], self.view.width);
            stops.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            stops.dedup_by(|a, b| (a.x - b.x).abs() < 0.1 && a.caret == b.caret);
            if let Some(stop_index) =
                stops
                    .iter()
                    .position(|stop| stop.caret == caret)
                    .or_else(|| {
                        stops
                            .iter()
                            .position(|stop| stop.caret.offset == caret.offset)
                    })
            {
                located = Some((row_index, stop_index, stops));
                break;
            }
        }
        let Some((row_index, stop_index, stops)) = located else {
            return caret;
        };
        match direction {
            VisualDirection::Left if stop_index > 0 => stops[stop_index - 1].caret,
            VisualDirection::Right if stop_index + 1 < stops.len() => stops[stop_index + 1].caret,
            VisualDirection::Left => self.edge_caret(text, line, row_index, true),
            VisualDirection::Right => self.edge_caret(text, line, row_index, false),
        }
    }

    pub(crate) fn move_vertical_view(
        &mut self,
        text: &str,
        caret: Caret,
        lines: i32,
        preferred_x: f32,
    ) -> Caret {
        let current = self.caret_rect_view(text, caret);
        let target = (current.y + lines as f32 * self.view.line_height).max(0.0);
        self.hit_test_view(text, preferred_x, target + self.view.line_height * 0.5)
    }

    pub(crate) fn selection_rects_view(
        &mut self,
        text: &str,
        range: Range<usize>,
        y0: f32,
        y1: f32,
    ) -> Vec<TextRect> {
        if range.is_empty() || self.view.line_chars.is_empty() {
            return Vec::new();
        }
        let first_line = self
            .line_for_char(range.start)
            .max(self.view.fenwick.find_index(px_milli(y0.max(0.0))));
        let last_line = self
            .line_for_char(range.end.saturating_sub(1))
            .min(self.view.fenwick.find_index(px_milli(y1.max(0.0))));
        if first_line > last_line {
            return Vec::new();
        }
        let mut rects: Vec<TextRect> = Vec::new();
        for line in first_line..=last_line {
            let line_start = self.view.line_chars[line];
            let line_end = self
                .view
                .line_chars
                .get(line + 1)
                .copied()
                .unwrap_or(usize::MAX);
            if range.end <= line_start || range.start >= line_end {
                continue;
            }
            self.ensure_line(text, line);
            let top = self.line_top(line);
            let mut rel = 0.0f32;
            for row in self.cached_rows(line) {
                let mut selected: Vec<&CompactGlyph> = row
                    .glyphs
                    .iter()
                    .filter(|glyph| {
                        glyph.end_char > range.start
                            && glyph.start_char < range.end
                            && glyph.w > 0.0
                    })
                    .collect();
                selected.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
                for glyph in selected {
                    if let Some(last) = rects.last_mut()
                        && (last.y - (top + rel)).abs() < 0.1
                        && glyph.x <= last.x + last.width + 1.0
                    {
                        last.width = (glyph.x + glyph.w - last.x).max(last.width);
                    } else {
                        rects.push(TextRect {
                            x: glyph.x,
                            y: top + rel,
                            width: glyph.w.max(1.0),
                            height: row.height,
                        });
                    }
                }
                rel += row.height;
            }
        }
        rects
    }

    pub(crate) fn char_span_view(&self, y0: f32, y1: f32) -> Range<usize> {
        if self.view.line_chars.is_empty() {
            return 0..0;
        }
        let first = self.view.fenwick.find_index(px_milli(y0.max(0.0)));
        let last = self.view.fenwick.find_index(px_milli(y1.max(0.0)));
        let start = self.view.line_chars[first];
        let end = self
            .view
            .line_chars
            .get(last + 1)
            .copied()
            .unwrap_or(usize::MAX);
        start..end
    }

    pub(crate) fn source_lines_view(&self, y0: f32, y1: f32) -> Vec<crate::layout::SourceLineSpan> {
        if self.view.line_chars.is_empty() {
            return Vec::new();
        }
        let (first, last) = self.visible_lines(y0, (y1 - y0).max(1.0));
        (first..=last)
            .map(|index| crate::layout::SourceLineSpan {
                index,
                top: self.line_top(index),
                height: self.line_span(index),
            })
            .collect()
    }

    pub(crate) fn source_line_count_view(&self) -> usize {
        self.view.line_chars.len().max(1)
    }

    pub(crate) fn source_line_for_offset_view(
        &self,
        offset: usize,
    ) -> Option<crate::layout::SourceLineSpan> {
        if self.view.line_chars.is_empty() {
            return None;
        }
        let index = self.line_for_char(offset);
        Some(crate::layout::SourceLineSpan {
            index,
            top: self.line_top(index),
            height: self.line_span(index),
        })
    }

    fn rebuild_lines(&mut self, text: &str) {
        self.view.line_bytes.clear();
        self.view.line_chars.clear();
        self.view.carry.clear();
        self.view.heights.clear();
        self.view.exact.clear();
        let mut carry = Carry::None;
        let mut char_index = 0usize;
        let mut byte_index = 0usize;
        loop {
            let relative = text[byte_index..].find('\n');
            let (end, has_newline) = match relative {
                Some(offset) => (byte_index + offset, true),
                None => (text.len(), false),
            };
            let raw = &text[byte_index..end];
            let logical = raw.trim_end_matches('\r');
            self.view.line_bytes.push(byte_index);
            self.view.line_chars.push(char_index);
            self.view.carry.push(carry.to_byte());
            self.view.heights.push(self.estimate_milli(logical));
            self.view.exact.push(0);
            carry = carry_after(logical, carry);
            char_index += logical.chars().count();
            if !has_newline {
                break;
            }
            char_index += raw.len() - logical.len() + 1;
            byte_index = end + 1;
            if byte_index > text.len() {
                break;
            }
            if byte_index == text.len() {
                self.view.line_bytes.push(byte_index);
                self.view.line_chars.push(char_index);
                self.view.carry.push(carry.to_byte());
                self.view.heights.push(self.estimate_milli(""));
                self.view.exact.push(0);
                break;
            }
        }
        self.view.fenwick = Fenwick::from_values(&self.view.heights);
    }

    fn reestimate(&mut self, text: &str) {
        for line in 0..self.view.line_chars.len() {
            self.view.exact[line] = 0;
            let logical = self.line_text(text, line);
            self.view.heights[line] = self.estimate_milli(logical);
        }
        self.view.fenwick = Fenwick::from_values(&self.view.heights);
    }

    fn estimate_milli(&self, line: &str) -> u64 {
        let cols = (self.view.width / self.view.advance.max(1.0))
            .floor()
            .max(1.0);
        let rows = if line.is_empty() {
            1.0
        } else {
            (line.chars().count() as f32 / cols).ceil().max(1.0)
        };
        px_milli(rows * self.view.line_height).max(1)
    }

    fn ensure_line(&mut self, text: &str, line: usize) -> bool {
        if self.view.exact.get(line).copied().unwrap_or(0) == 1
            && self.view.rows.contains_key(&(line as u32))
        {
            return false;
        }
        self.shape_line(text, line)
    }

    fn shape_line(&mut self, text: &str, line: usize) -> bool {
        let logical = self.line_text(text, line).to_owned();
        let carry = Carry::from_byte(self.view.carry.get(line).copied().unwrap_or(0));
        let (isolated, _) = isolate_line(&logical, carry);
        let start_char = self.view.line_chars.get(line).copied().unwrap_or(0);
        self.syntax_carry = carry;
        let rows = self.layout_rows(
            isolated.as_ref(),
            self.view.width,
            self.view.font_size,
            start_char,
            false,
            Some(self.view.color),
        );
        let milli = rows
            .iter()
            .map(|row| px_milli(row.height))
            .sum::<u64>()
            .max(1);
        let old = self.view.heights.get(line).copied().unwrap_or(milli);
        let changed = milli != old;
        if changed && line < self.view.heights.len() {
            self.view.fenwick.add(line, milli as i64 - old as i64);
            self.view.heights[line] = milli;
        }
        if line < self.view.exact.len() {
            self.view.exact[line] = 1;
        }
        let compact = rows
            .into_iter()
            .map(|row| CompactRow {
                height: row.height,
                rtl: row.rtl,
                glyphs: row
                    .glyphs
                    .into_iter()
                    .map(|glyph| CompactGlyph {
                        x: glyph.x,
                        w: glyph.w,
                        level: glyph.level,
                        start_char: glyph.start_char,
                        end_char: glyph.end_char,
                    })
                    .collect(),
            })
            .collect();
        self.remember(line as u32, compact);
        changed
    }

    fn draw_line(
        &mut self,
        text: &str,
        line: usize,
        scroll_i: i32,
        width_px: u32,
        height_px: u32,
        color: [u8; 4],
    ) {
        let logical = self.line_text(text, line).to_owned();
        let carry = Carry::from_byte(self.view.carry.get(line).copied().unwrap_or(0));
        let (isolated, _) = isolate_line(&logical, carry);
        let start_char = self.view.line_chars.get(line).copied().unwrap_or(0);
        self.syntax_carry = carry;
        let _ = self.layout_rows(
            isolated.as_ref(),
            self.view.width,
            self.view.font_size,
            start_char,
            false,
            Some(color),
        );
        let y_offset = self.line_top(line).floor() as i32 - scroll_i;
        let mut pixels = std::mem::take(&mut self.view.pixels);
        self.draw_current(color, &mut pixels, [width_px, height_px], y_offset);
        self.view.pixels = pixels;
    }

    fn remember(&mut self, line: u32, rows: Vec<CompactRow>) {
        if let Some(slot) = self.view.order.iter().position(|cached| *cached == line) {
            self.view.order.remove(slot);
        }
        self.view.order.push_back(line);
        self.view.rows.insert(line, rows);
        while self.view.order.len() > LINE_CACHE {
            let Some(old) = self.view.order.pop_front() else {
                break;
            };
            if old != line {
                self.view.rows.remove(&old);
            }
        }
    }

    fn cached_rows(&self, line: usize) -> Vec<CompactRow> {
        self.view
            .rows
            .get(&(line as u32))
            .cloned()
            .unwrap_or_default()
    }

    fn visible_lines(&self, scroll: f32, height: f32) -> (usize, usize) {
        let count = self.view.line_chars.len();
        if count == 0 {
            return (0, 0);
        }
        let first = self.view.fenwick.find_index(px_milli(scroll.max(0.0)));
        let last = self
            .view
            .fenwick
            .find_index(px_milli(scroll.max(0.0) + height.max(1.0)));
        (
            first.min(count - 1),
            last.min(count - 1).max(first.min(count - 1)),
        )
    }

    fn line_top(&self, line: usize) -> f32 {
        self.view.fenwick.prefix(line) as f32 / MILLI
    }

    fn line_span(&self, line: usize) -> f32 {
        let next = if line + 1 >= self.view.heights.len() {
            self.view.fenwick.total()
        } else {
            self.view.fenwick.prefix(line + 1)
        };
        (next - self.view.fenwick.prefix(line)) as f32 / MILLI
    }

    fn line_for_char(&self, offset: usize) -> usize {
        let index = self
            .view
            .line_chars
            .partition_point(|start| *start <= offset);
        index
            .saturating_sub(1)
            .min(self.view.line_chars.len().saturating_sub(1))
    }

    fn line_text<'a>(&self, text: &'a str, line: usize) -> &'a str {
        let start = self
            .view
            .line_bytes
            .get(line)
            .copied()
            .unwrap_or(0)
            .min(text.len());
        let end = self
            .view
            .line_bytes
            .get(line + 1)
            .copied()
            .unwrap_or(text.len())
            .min(text.len());
        text[start..end].trim_end_matches(['\n', '\r'])
    }

    fn edge_caret(&mut self, text: &str, line: usize, row_index: usize, to_left: bool) -> Caret {
        let rows = self.cached_rows(line);
        if to_left {
            if row_index > 0 {
                return last_stop(
                    &rows[row_index - 1],
                    self.view.line_chars[line],
                    self.view.width,
                );
            }
            if line == 0 {
                return first_stop(&rows[0], self.view.line_chars[line], self.view.width);
            }
            self.ensure_line(text, line - 1);
            let prev = self.cached_rows(line - 1);
            let Some(row) = prev.last() else {
                return Caret::new(self.view.line_chars[line - 1], Affinity::After);
            };
            last_stop(row, self.view.line_chars[line - 1], self.view.width)
        } else {
            if row_index + 1 < rows.len() {
                return first_stop(
                    &rows[row_index + 1],
                    self.view.line_chars[line],
                    self.view.width,
                );
            }
            if line + 1 >= self.view.line_chars.len() {
                return last_stop(
                    rows.last().unwrap_or(&CompactRow {
                        height: self.view.line_height,
                        rtl: false,
                        glyphs: Vec::new(),
                    }),
                    self.view.line_chars[line],
                    self.view.width,
                );
            }
            self.ensure_line(text, line + 1);
            let next = self.cached_rows(line + 1);
            let Some(row) = next.first() else {
                return Caret::new(self.view.line_chars[line + 1], Affinity::After);
            };
            first_stop(row, self.view.line_chars[line + 1], self.view.width)
        }
    }
}

struct CaretStop {
    x: f32,
    caret: Caret,
}

fn caret_stops(row: &CompactRow, line_start: usize, width: f32) -> Vec<CaretStop> {
    if row.glyphs.is_empty() {
        return vec![CaretStop {
            x: if row.rtl { width } else { 0.0 },
            caret: Caret::new(line_start, Affinity::After),
        }];
    }
    let mut stops = Vec::with_capacity(row.glyphs.len() * 2);
    for glyph in &row.glyphs {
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

fn closest_stop(stops: &[CaretStop], x: f32) -> Caret {
    stops
        .iter()
        .min_by(|a, b| {
            (a.x - x)
                .abs()
                .partial_cmp(&(b.x - x).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|stop| stop.caret)
        .unwrap_or_else(|| Caret::new(0, Affinity::After))
}

fn first_stop(row: &CompactRow, line_start: usize, width: f32) -> Caret {
    let mut stops = caret_stops(row, line_start, width);
    stops.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    stops
        .first()
        .map(|stop| stop.caret)
        .unwrap_or_else(|| Caret::new(line_start, Affinity::After))
}

fn last_stop(row: &CompactRow, line_start: usize, width: f32) -> Caret {
    let mut stops = caret_stops(row, line_start, width);
    stops.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    stops
        .last()
        .map(|stop| stop.caret)
        .unwrap_or_else(|| Caret::new(line_start, Affinity::After))
}

fn px_milli(px: f32) -> u64 {
    (px.max(0.0) * MILLI).round() as u64
}

fn shift_pixels(pixels: &mut [u8], width: u32, dy: i32) {
    let stride = width as usize * 4;
    if stride == 0 || pixels.is_empty() {
        return;
    }
    let height = pixels.len() / stride;
    if dy > 0 {
        let dy = dy as usize;
        if dy < height {
            pixels.copy_within(dy * stride..height * stride, 0);
            pixels[(height - dy) * stride..height * stride].fill(0);
        }
    } else if dy < 0 {
        let dy = (-dy) as usize;
        if dy < height {
            pixels.copy_within(0..(height - dy) * stride, dy * stride);
            pixels[..dy * stride].fill(0);
        }
    }
}

fn preserved_rows(dy: i32, height: i32) -> Range<i32> {
    if dy > 0 {
        0..(height - dy)
    } else {
        (-dy)..height
    }
}

fn clear_rows(pixels: &mut [u8], width: u32, y0: i32, y1: i32) {
    let stride = width as usize * 4;
    if stride == 0 {
        return;
    }
    let height = pixels.len() / stride;
    let start = y0.max(0) as usize;
    let end = (y1.max(0) as usize).min(height);
    if start < end {
        pixels[start * stride..end * stride].fill(0);
    }
}

#[cfg(test)]
mod tests {
    use crate::{FrameInput, LayoutEngine};

    fn frame<'a>(text: &'a str, epoch: u64, width: f32, font_size: f32) -> FrameInput<'a> {
        FrameInput {
            text,
            epoch,
            width,
            font_size,
        }
    }

    #[test]
    fn viewport_pixmap_stays_window_sized_and_scrolls_to_a_marker() {
        let mut text = String::new();
        for _ in 0..3_000 {
            text.push('\n');
        }
        text.push_str("HelloMarker\n");
        let mut engine = LayoutEngine::new();
        let color = [20, 20, 20, 255];
        let top = engine.rasterize_window(frame(&text, 1, 320.0, 14.0), 0.0, 80.0, color);
        assert_eq!(
            top.pixels.len(),
            top.width as usize * top.height as usize * 4
        );
        assert!(top.height <= 81, "viewport grew to {}", top.height);
        assert_eq!(top.ink_count(24), 0, "blank lines should not ink the top");
        let content = engine.content_height(frame(&text, 1, 320.0, 14.0));
        let bottom =
            engine.rasterize_window(frame(&text, 1, 320.0, 14.0), content - 80.0, 80.0, color);
        assert_eq!(bottom.pixels.len(), top.pixels.len());
        assert!(
            bottom.ink_count(24) > 40,
            "marker line should paint at the end, ink={}",
            bottom.ink_count(24)
        );
        let again = engine.rasterize_window(frame(&text, 1, 320.0, 14.0), 40.0, 80.0, color);
        let _ = engine.rasterize_window(frame(&text, 1, 320.0, 14.0), content - 80.0, 80.0, color);
        assert!(
            engine.retained_pixel_capacity() <= again.pixels.len() + 64,
            "pixel buffer grew past the viewport: {}",
            engine.retained_pixel_capacity()
        );
    }

    #[test]
    fn scroll_blit_matches_a_fresh_paint() {
        let mut text = String::new();
        for index in 0..80 {
            text.push_str(&format!("line {index} hello\n"));
        }
        let color = [28, 25, 23, 255];
        let mut sequential = LayoutEngine::new();
        let _ = sequential.rasterize_window(frame(&text, 7, 420.0, 14.0), 0.0, 120.0, color);
        let blitted = sequential.rasterize_window(frame(&text, 7, 420.0, 14.0), 36.0, 120.0, color);
        let mut fresh = LayoutEngine::new();
        let direct = fresh.rasterize_window(frame(&text, 7, 420.0, 14.0), 36.0, 120.0, color);
        assert_eq!(blitted.pixels, direct.pixels);
    }

    #[test]
    fn jumping_a_hundred_thousand_lines_does_not_shape_the_file() {
        let mut text = String::with_capacity(100_000 * 4);
        for _ in 0..100_000 {
            text.push_str("abc\n");
        }
        let started = std::time::Instant::now();
        let mut engine = LayoutEngine::new();
        let color = [0, 0, 0, 255];
        let _ = engine.rasterize_window(frame(&text, 3, 400.0, 14.0), 0.0, 180.0, color);
        let content = engine.content_height(frame(&text, 3, 400.0, 14.0));
        let bottom =
            engine.rasterize_window(frame(&text, 3, 400.0, 14.0), content - 180.0, 180.0, color);
        assert!(bottom.ink_count(24) > 0);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "viewport jump took {:?}",
            started.elapsed()
        );
        assert!(engine.retained_pixel_capacity() < 400 * 200 * 4);
    }
}
