//! Viewport compositor for the cosmic-text BiDi raster.
//!
//! Rune owns the scroll viewport. This surface rasterizes only the visible window
//! (glyphs, selection, diagnostics, gutter) into a [`rune::Pixels`] buffer, so a
//! fling can update pixels without rebuilding the document.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

use rune::Pixels;
use typheme_editor::{
    Caret, Diagnostic, DiagnosticSeverity, FrameInput, LayoutEngine, Selection, TextRect,
    VisualDirection,
};

use crate::tokens::{FONT_SIZE_EDITOR, Palette, color_bytes};

pub struct EditorSurface {
    engine: RefCell<LayoutEngine>,
    text: RefCell<String>,
    epoch: Cell<u64>,
    selection: RefCell<Selection>,
    diagnostics: RefCell<Vec<Diagnostic>>,
    spelling: RefCell<Vec<Range<usize>>>,
    find_matches: RefCell<Vec<Range<usize>>>,
    occurrences: RefCell<Vec<Range<usize>>>,
    flash: Cell<Option<(usize, usize)>>,
    scroll_y: Cell<f32>,
    viewport: Cell<(f32, f32)>,
    /// Device pixels per logical point. The raster is this many texels per point.
    scale: Cell<f32>,
    font_size: Cell<f32>,
    show_lines: Cell<bool>,
    ink: Cell<[u8; 4]>,
    paper: Cell<[u8; 4]>,
    gutter_paper: Cell<[u8; 4]>,
    gutter_ink: Cell<[u8; 4]>,
    faint: Cell<[u8; 4]>,
    hairline: Cell<[u8; 4]>,
    accent: Cell<[u8; 4]>,
    danger: Cell<[u8; 4]>,
    warning: Cell<[u8; 4]>,
    pixels: Pixels,
    goal_x: Cell<Option<f32>>,
    /// Logical content height, recomputed when the raster changes.
    content_h: Cell<f32>,
    /// Last painted frame, so a tab switch can put it back without rasterizing again.
    painted: RefCell<Option<(u32, u32, Vec<u8>)>>,
    drafts: RefCell<HashMap<String, DraftRaster>>,
}

struct DraftRaster {
    text: String,
    selection: Selection,
    scroll_y: f32,
    viewport: (f32, f32),
    scale: f32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl EditorSurface {
    pub fn new(text: impl Into<String>, palette: Palette) -> Self {
        let surface = Self {
            engine: RefCell::new(LayoutEngine::new()),
            text: RefCell::new(text.into()),
            epoch: Cell::new(1),
            selection: RefCell::new(Selection::caret(0)),
            diagnostics: RefCell::new(Vec::new()),
            spelling: RefCell::new(Vec::new()),
            find_matches: RefCell::new(Vec::new()),
            occurrences: RefCell::new(Vec::new()),
            flash: Cell::new(None),
            scroll_y: Cell::new(0.0),
            viewport: Cell::new((640.0, 600.0)),
            scale: Cell::new(1.0),
            font_size: Cell::new(FONT_SIZE_EDITOR),
            show_lines: Cell::new(true),
            ink: Cell::new([0; 4]),
            paper: Cell::new([0; 4]),
            gutter_paper: Cell::new([0; 4]),
            gutter_ink: Cell::new([0; 4]),
            faint: Cell::new([0; 4]),
            hairline: Cell::new([0; 4]),
            accent: Cell::new([0; 4]),
            danger: Cell::new([0; 4]),
            warning: Cell::new([0; 4]),
            pixels: Pixels::new(),
            goal_x: Cell::new(None),
            content_h: Cell::new(1.0),
            painted: RefCell::new(None),
            drafts: RefCell::new(HashMap::new()),
        };
        surface.apply_colors(palette);
        surface.paint();
        surface
    }

    pub fn pixels(&self) -> &Pixels {
        &self.pixels
    }

    pub fn text(&self) -> String {
        self.text.borrow().clone()
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y.get()
    }

    pub fn viewport_size(&self) -> (f32, f32) {
        self.viewport.get()
    }

    pub fn set_font_size(&self, size: f32) {
        let size = size.clamp(10.0, 28.0);
        if (self.font_size.get() - size).abs() > f32::EPSILON {
            self.font_size.set(size);
            self.paint();
        }
    }

    pub fn set_font_family(&self, family: &str) {
        self.engine.borrow_mut().set_font_family(family);
        self.paint();
    }

    pub fn set_line_height_ratio(&self, ratio: f32) {
        self.engine.borrow_mut().set_line_height_ratio(ratio);
        self.paint();
    }

    pub fn set_show_line_numbers(&self, show: bool) {
        if self.show_lines.get() != show {
            self.show_lines.set(show);
            self.paint();
        }
    }

    pub fn set_palette(&self, palette: Palette) {
        self.apply_colors(palette);
        self.paint();
    }

    fn apply_colors(&self, palette: Palette) {
        self.ink.set(color_bytes(palette.text_primary));
        self.paper.set(color_bytes(palette.paper_editor));
        self.gutter_paper.set(gutter_paper(palette));
        self.gutter_ink.set(color_bytes(palette.text_mute));
        self.faint.set(color_bytes(palette.text_faint));
        self.hairline.set(color_bytes(palette.hairline));
        self.accent.set(color_bytes(palette.accent));
        self.danger.set(color_bytes(palette.danger));
        self.warning.set(color_bytes(palette.warning));
    }

    pub fn flash_range(&self, range: Option<(usize, usize)>) {
        self.flash.set(range);
        self.paint();
    }

    pub fn sync(
        &self,
        text: &str,
        selection: Selection,
        diagnostics: &[Diagnostic],
        spelling: &[Range<usize>],
        find_matches: &[Range<usize>],
        occurrences: &[Range<usize>],
    ) {
        let text_changed = self.text.borrow().as_str() != text;
        let same = !text_changed
            && *self.selection.borrow() == selection
            && self.diagnostics.borrow().as_slice() == diagnostics
            && self.spelling.borrow().as_slice() == spelling
            && self.find_matches.borrow().as_slice() == find_matches
            && self.occurrences.borrow().as_slice() == occurrences;
        if same {
            return;
        }
        if text_changed {
            *self.text.borrow_mut() = text.to_owned();
            self.epoch.set(self.epoch.get().wrapping_add(1));
        }
        *self.selection.borrow_mut() = selection;
        *self.diagnostics.borrow_mut() = diagnostics.to_vec();
        *self.spelling.borrow_mut() = spelling.to_vec();
        *self.find_matches.borrow_mut() = find_matches.to_vec();
        *self.occurrences.borrow_mut() = occurrences.to_vec();
        self.paint();
    }

    /// Integer scroll keeps the raster origin on whole pixels.
    /// Rasterize at the window's device scale so glyphs are one texel per screen pixel.
    pub fn set_scale(&self, scale: f32) {
        let scale = if scale.is_finite() {
            scale.max(1.0)
        } else {
            1.0
        };
        if (self.scale.get() - scale).abs() > 0.01 {
            self.scale.set(scale);
            self.paint();
        }
    }

    fn device(&self) -> f32 {
        self.scale.get().max(1.0)
    }

    pub fn set_viewport(&self, offset_y: f32, width: f32, height: f32) {
        let offset_y = offset_y.max(0.0).floor();
        let width = width.max(1.0).floor();
        let height = height.max(1.0).floor();
        let (old_w, old_h) = self.viewport.get();
        let changed = (self.scroll_y.get() - offset_y).abs() > 0.5
            || (old_w - width).abs() > 0.5
            || (old_h - height).abs() > 0.5;
        self.scroll_y.set(offset_y);
        self.viewport.set((width, height));
        if changed {
            self.paint();
        }
    }

    pub fn content_height(&self) -> f32 {
        self.content_h.get().max(1.0)
    }

    fn remember_height(&self) {
        let text = self.text();
        let width = self.layout_width();
        let height = self
            .engine
            .borrow_mut()
            .content_height(self.input(&text, width))
            / self.device();
        self.content_h.set(height.max(1.0));
    }

    /// Where a completion box should sit: just under the caret, in the editor's
    /// content coordinates (gutter included, not scrolled away).
    pub fn caret_popup_origin(&self) -> (f32, f32) {
        let text = self.text();
        let width = self.layout_width();
        let mut rect = self.engine.borrow_mut().caret_rect(
            self.input(&text, width),
            self.selection.borrow().head_caret(),
        );
        let scale = self.device();
        rect.x /= scale;
        rect.y /= scale;
        rect.height /= scale;
        let x = (self.gutter() + rect.x).max(0.0);
        let y = rect.y + rect.height;
        (x, y)
    }

    pub fn scroll_for_caret(&self) -> Option<f32> {
        let text = self.text();
        let width = self.layout_width();
        let mut rect = self.engine.borrow_mut().caret_rect(
            self.input(&text, width),
            self.selection.borrow().head_caret(),
        );
        let scale = self.device();
        rect.y /= scale;
        rect.height /= scale;
        scroll_offset_for_rect(rect, self.scroll_y.get(), self.viewport.get().1)
    }

    pub fn scroll_for_range(&self, range: Range<usize>) -> Option<f32> {
        let height = self.viewport.get().1;
        if height <= 1.0 || range.end <= range.start {
            return None;
        }
        let rects = self.overlay_rects(&[range]);
        let first = rects.first()?;
        let top = first.y;
        let bottom = rects
            .iter()
            .map(|rect| rect.y + rect.height)
            .fold(top, f32::max);
        let span = (bottom - top).max(first.height);
        let target = (top + span * 0.5 - height * 0.5).max(0.0);
        ((target - self.scroll_y.get()).abs() >= 1.0).then_some(target)
    }

    pub fn clear_goal_x(&self) {
        self.goal_x.set(None);
    }

    pub fn hit(&self, x: f32, y: f32) -> Caret {
        let text = self.text();
        let width = self.layout_width();
        self.engine.borrow_mut().hit_test(
            self.input(&text, width),
            (x - self.gutter()).max(0.0) * self.device(),
            y * self.device(),
        )
    }

    pub fn move_visual(&self, caret: Caret, direction: VisualDirection) -> Caret {
        let text = self.text();
        let width = self.layout_width();
        self.engine
            .borrow_mut()
            .move_visual(self.input(&text, width), caret, direction)
    }

    pub fn move_vertical(&self, caret: Caret, lines: i32) -> Caret {
        let text = self.text();
        let width = self.layout_width();
        let x = match self.goal_x.get() {
            Some(x) => x,
            None => {
                let x = self
                    .engine
                    .borrow_mut()
                    .caret_rect(self.input(&text, width), caret)
                    .x;
                self.goal_x.set(Some(x));
                x
            }
        };
        self.engine
            .borrow_mut()
            .move_vertical_at(self.input(&text, width), caret, lines, x)
    }

    pub fn page_lines(&self) -> i32 {
        (self.viewport.get().1 / (self.font_size.get() * 1.4))
            .floor()
            .max(1.0) as i32
    }

    pub fn gutter(&self) -> f32 {
        if !self.show_lines.get() {
            return 0.0;
        }
        gutter_width_for_lines(
            self.text.borrow().lines().count().max(1),
            self.font_size.get(),
        )
    }

    /// Remember the visible raster under `id` before another document replaces it.
    pub fn retain_draft(&self, id: &str) {
        let Some((width, height, rgba)) = self.painted.borrow().clone() else {
            return;
        };
        self.drafts.borrow_mut().insert(
            id.to_owned(),
            DraftRaster {
                text: self.text.borrow().clone(),
                selection: *self.selection.borrow(),
                scroll_y: self.scroll_y.get(),
                viewport: self.viewport.get(),
                scale: self.scale.get(),
                width,
                height,
                rgba,
            },
        );
    }

    /// Put a retained raster back when the document and the viewport still match.
    pub fn restore_draft(&self, id: &str, text: &str, selection: Selection) -> bool {
        let drafts = self.drafts.borrow();
        let Some(draft) = drafts.get(id) else {
            return false;
        };
        let same_view = draft.viewport == self.viewport.get()
            && (draft.scale - self.scale.get()).abs() < 0.01
            && (draft.scroll_y - self.scroll_y.get()).abs() < 0.5;
        if !same_view || draft.text != text || draft.selection != selection {
            return false;
        }
        let width = draft.width;
        let height = draft.height;
        let rgba = draft.rgba.clone();
        drop(drafts);
        *self.text.borrow_mut() = text.to_owned();
        *self.selection.borrow_mut() = selection;
        *self.painted.borrow_mut() = Some((width, height, rgba.clone()));
        self.pixels.set(width, height, rgba);
        self.remember_height();
        true
    }

    pub fn paint(&self) {
        let (width, height, rgba) = self.render();
        if width > 0 && height > 0 {
            *self.painted.borrow_mut() = Some((width, height, rgba.clone()));
            self.pixels.set(width, height, rgba);
            self.remember_height();
        }
    }

    pub fn render(&self) -> (u32, u32, Vec<u8>) {
        let (view_w, view_h) = self.viewport.get();
        let scale = self.device();
        let width = (view_w * scale).round().max(1.0) as u32;
        let height = (view_h * scale).round().max(1.0) as u32;
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        fill(&mut rgba, self.paper.get());
        let text = self.text();
        let gutter = self.gutter();
        let layout_w = self.layout_width();
        let pixmap = self.engine.borrow_mut().rasterize_window(
            self.input(&text, layout_w),
            self.scroll_y.get() * scale,
            view_h * scale,
            self.ink.get(),
        );
        blit(
            &mut rgba,
            (width, height),
            ((gutter * scale) as i32, 0),
            &pixmap.pixels,
            (pixmap.width, pixmap.height),
        );
        self.paint_current_line(&mut rgba, width, height, gutter);
        self.paint_ranges(
            &mut rgba,
            width,
            height,
            &self.find_matches.borrow(),
            [242, 178, 46, 51],
        );
        let mut selections = self.occurrences.borrow().clone();
        let selection = *self.selection.borrow();
        if selection.has_range() {
            let primary = selection.range();
            if !selections.contains(&primary) {
                selections.push(primary);
            }
        }
        self.paint_ranges(&mut rgba, width, height, &selections, [13, 140, 145, 61]);
        self.paint_squiggles(&mut rgba, width, height);
        if let Some((start, end)) = self.flash.get()
            && end > start
        {
            let flash = start..end;
            self.paint_ranges(
                &mut rgba,
                width,
                height,
                std::slice::from_ref(&flash),
                [254, 243, 199, 140],
            );
        }
        if !selection.has_range() {
            self.paint_caret(&mut rgba, width, height);
        }
        if self.show_lines.get() {
            self.paint_gutter(&mut rgba, width, height, gutter);
        }
        (width, height, rgba)
    }

    fn paint_ranges(
        &self,
        rgba: &mut [u8],
        width: u32,
        height: u32,
        ranges: &[Range<usize>],
        color: [u8; 4],
    ) {
        let scale = self.device();
        let gutter = self.gutter() * scale;
        let scroll = self.scroll_y.get() * scale;
        for rect in self.overlay_rects(ranges) {
            fill_rect(
                rgba,
                (width, height),
                (
                    (rect.x + gutter).floor() as i32,
                    (rect.y - scroll).floor() as i32,
                ),
                (
                    rect.width.ceil().max(1.0) as u32,
                    rect.height.ceil().max(1.0) as u32,
                ),
                color,
            );
        }
    }

    fn paint_squiggles(&self, rgba: &mut [u8], width: u32, height: u32) {
        let scale = self.device();
        let gutter = self.gutter() * scale;
        let scroll = self.scroll_y.get() * scale;
        let mut ordered = self.diagnostics.borrow().clone();
        ordered.sort_by_key(|diagnostic| match diagnostic.severity {
            DiagnosticSeverity::Warning => 0u8,
            DiagnosticSeverity::Error => 1,
        });
        for diagnostic in &ordered {
            let color = match diagnostic.severity {
                DiagnosticSeverity::Error => self.danger.get(),
                DiagnosticSeverity::Warning => self.warning.get(),
            };
            for rect in self.overlay_rects(std::slice::from_ref(&diagnostic.range)) {
                squiggle(
                    rgba,
                    width,
                    height,
                    (rect.x + gutter).floor() as i32,
                    (rect.y + rect.height - scroll - 1.0).floor() as i32,
                    rect.width.ceil().max(4.0) as u32,
                    color,
                );
            }
        }
        let spell = self.warning.get();
        for range in self.spelling.borrow().iter() {
            for rect in self.overlay_rects(std::slice::from_ref(range)) {
                dots(
                    rgba,
                    width,
                    height,
                    (rect.x + gutter).floor() as i32,
                    (rect.y + rect.height - scroll - 2.0).floor() as i32,
                    rect.width.ceil().max(2.0) as u32,
                    spell,
                );
            }
        }
    }

    fn paint_caret(&self, rgba: &mut [u8], width: u32, height: u32) {
        let text = self.text();
        let rect = self.engine.borrow_mut().caret_rect(
            self.input(&text, self.layout_width()),
            self.selection.borrow().head_caret(),
        );
        fill_rect(
            rgba,
            (width, height),
            (
                (rect.x + self.gutter() * self.device()).round() as i32,
                (rect.y - self.scroll_y.get() * self.device()).round() as i32,
            ),
            (
                rect.width.ceil().max(1.0) as u32,
                rect.height.ceil().max(1.0) as u32,
            ),
            self.ink.get(),
        );
    }

    fn paint_current_line(&self, rgba: &mut [u8], width: u32, height: u32, gutter: f32) {
        if gutter <= 0.5 {
            return;
        }
        let text = self.text();
        let offset = self.selection.borrow().head_caret().offset;
        let Some(span) = self
            .engine
            .borrow_mut()
            .source_line_for_offset(self.input(&text, self.layout_width()), offset)
        else {
            return;
        };
        let scale = self.device();
        let scroll = self.scroll_y.get() * scale;
        let gutter = gutter * scale;
        let mut wash = self.accent.get();
        wash[3] = 15;
        fill_rect(
            rgba,
            (width, height),
            (gutter.floor() as i32, (span.top - scroll).floor() as i32),
            (
                (width as f32 - gutter).floor().max(0.0) as u32,
                span.height.ceil().max(1.0) as u32,
            ),
            wash,
        );
    }

    fn paint_gutter(&self, rgba: &mut [u8], width: u32, height: u32, gutter: f32) {
        if gutter <= 0.5 {
            return;
        }
        let scale = self.device();
        let gutter = gutter * scale;
        fill_rect(
            rgba,
            (width, height),
            (0, 0),
            (gutter.floor() as u32, height),
            self.gutter_paper.get(),
        );
        fill_rect(
            rgba,
            (width, height),
            (gutter.floor() as i32 - 1, 0),
            (1, height),
            self.hairline.get(),
        );
        let text = self.text();
        let scroll = self.scroll_y.get() * scale;
        let view_h = self.viewport.get().1 * scale;
        let layout_w = self.layout_width();
        let current = self
            .engine
            .borrow_mut()
            .source_line_for_offset(
                self.input(&text, layout_w),
                self.selection.borrow().head_caret().offset,
            )
            .map(|span| span.index);
        let spans = self.engine.borrow_mut().source_lines_in_y(
            self.input(&text, layout_w),
            scroll,
            scroll + view_h,
        );
        for span in spans {
            let ink = if current == Some(span.index) {
                self.gutter_ink.get()
            } else {
                self.faint.get()
            };
            let label = (span.index + 1).to_string();
            let digit = gutter_digit_scale(self.font_size.get());
            let device = scale.round().max(1.0) as i32;
            let cell = digit * device;
            let advance = 6 * cell;
            let y = (span.top - scroll).floor() as i32
                + ((span.height - 7.0 * cell as f32) / 2.0).max(1.0) as i32;
            let x = (gutter as i32 - 6 * device - label.len() as i32 * advance).max(4 * device);
            draw_digits(
                rgba,
                (width, height),
                DigitPen {
                    x,
                    y,
                    cell,
                    color: ink,
                },
                &label,
            );
        }
    }

    fn overlay_rects(&self, ranges: &[Range<usize>]) -> Vec<TextRect> {
        let text = self.text();
        let width = self.layout_width();
        let scale = self.device();
        let scroll = self.scroll_y.get() * scale;
        let view_h = self.viewport.get().1 * scale;
        let y0 = (scroll - 32.0 * scale).max(0.0);
        let y1 = scroll + view_h + 32.0 * scale;
        let mut rects = Vec::new();
        let mut engine = self.engine.borrow_mut();
        for range in ranges {
            if range.end <= range.start {
                continue;
            }
            rects.extend(engine.selection_rects(
                self.input(&text, width),
                Selection::new(range.start, range.end),
                y0,
                y1,
            ));
        }
        rects
    }

    fn input<'a>(&self, text: &'a str, width: f32) -> FrameInput<'a> {
        let scale = self.device();
        FrameInput {
            text,
            epoch: self.epoch.get(),
            width: (width * scale).max(1.0),
            font_size: self.font_size.get() * scale,
        }
    }

    fn layout_width(&self) -> f32 {
        (self.viewport.get().0 - self.gutter()).max(1.0)
    }
}

/// Pure scroll-into-view math. Returns a new absolute Y when the rect is outside
/// the viewport (with a small margin).
pub fn scroll_offset_for_rect(rect: TextRect, offset_y: f32, viewport_h: f32) -> Option<f32> {
    if viewport_h <= 1.0 {
        return None;
    }
    let margin = 4.0;
    if rect.y < offset_y + margin {
        Some((rect.y - margin).max(0.0))
    } else if rect.y + rect.height > offset_y + viewport_h - margin {
        Some((rect.y + rect.height + margin - viewport_h).max(0.0))
    } else {
        None
    }
}

/// How many logical pixels one cell of the 5×7 digit bitmap covers.
/// The glyph is about as tall as the editor font. A 15px font is 14px (2×).
/// Scale 1 is the old one-pixel glyph; rounding up to 3× made a 21px bitmap.
pub fn gutter_digit_scale(font_size: f32) -> i32 {
    let px = font_size.max(1.0);
    ((px / 7.0).round() as i32).max(2)
}

/// Pixel height of a gutter digit at `font_size`.
pub fn gutter_digit_height(font_size: f32) -> i32 {
    7 * gutter_digit_scale(font_size)
}

pub fn gutter_width_for_lines(line_count: usize, font_size: f32) -> f32 {
    let digits = ((line_count.max(1) as f32).log10().floor() as u32) + 1;
    let advance = 6.0 * gutter_digit_scale(font_size) as f32;
    8.0 + digits as f32 * advance + 8.0
}

pub fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let index = offset.min(chars.len().saturating_sub(1));
    let class = char_class(chars[index]);
    let mut start = index;
    let mut end = index + 1;
    while start > 0 && char_class(chars[start - 1]) == class {
        start -= 1;
    }
    while end < chars.len() && char_class(chars[end]) == class {
        end += 1;
    }
    start..end
}

pub fn line_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let offset = offset.min(chars.len());
    let start = chars[..offset]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map_or(0, |index| index + 1);
    let end = chars[offset..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |index| offset + index);
    start..end
}

fn char_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

/// Iced mixed the editor paper toward the desk so the gutter reads as a rail.
fn gutter_paper(palette: Palette) -> [u8; 4] {
    let paper = color_bytes(palette.paper_editor);
    let desk = color_bytes(palette.desk);
    let mix = |page: u8, chrome: u8| (page as f32 * 0.92 + chrome as f32 * 0.08).round() as u8;
    [
        mix(paper[0], desk[0]),
        mix(paper[1], desk[1]),
        mix(paper[2], desk[2]),
        255,
    ]
}

fn fill(rgba: &mut [u8], color: [u8; 4]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.copy_from_slice(&color);
    }
}

fn fill_rect(rgba: &mut [u8], size: (u32, u32), at: (i32, i32), span: (u32, u32), color: [u8; 4]) {
    let (width, height) = size;
    let (x, y) = at;
    let (w, h) = span;
    for row in 0..h {
        let yy = y + row as i32;
        if yy < 0 || yy as u32 >= height {
            continue;
        }
        for col in 0..w {
            let xx = x + col as i32;
            if xx < 0 || xx as u32 >= width {
                continue;
            }
            let index = (yy as usize * width as usize + xx as usize) * 4;
            blend(&mut rgba[index..index + 4], color);
        }
    }
}

fn blend(dst: &mut [u8], src: [u8; 4]) {
    let sa = src[3] as f32 / 255.0;
    if sa <= 0.0 {
        return;
    }
    if sa >= 0.999 {
        dst.copy_from_slice(&src);
        return;
    }
    let inv = 1.0 - sa;
    for channel in 0..3 {
        dst[channel] = (src[channel] as f32 * sa + dst[channel] as f32 * inv).round() as u8;
    }
    dst[3] = 255;
}

fn blit(dst: &mut [u8], dst_size: (u32, u32), at: (i32, i32), src: &[u8], src_size: (u32, u32)) {
    let (dst_w, dst_h) = dst_size;
    let (x, y) = at;
    let (src_w, src_h) = src_size;
    if src_w == 0 || src_h == 0 {
        return;
    }
    for row in 0..src_h {
        for col in 0..src_w {
            let index = (row as usize * src_w as usize + col as usize) * 4;
            if index + 4 > src.len() {
                return;
            }
            fill_rect(
                dst,
                (dst_w, dst_h),
                (x + col as i32, y + row as i32),
                (1, 1),
                [src[index], src[index + 1], src[index + 2], src[index + 3]],
            );
        }
    }
}

fn squiggle(rgba: &mut [u8], width: u32, height: u32, x: i32, y: i32, span: u32, color: [u8; 4]) {
    let mut cursor = 0i32;
    while cursor < span as i32 {
        fill_rect(rgba, (width, height), (x + cursor, y), (2, 1), color);
        fill_rect(
            rgba,
            (width, height),
            (x + cursor + 2, y - 2),
            (2, 1),
            color,
        );
        cursor += 4;
    }
}

fn dots(rgba: &mut [u8], width: u32, height: u32, x: i32, y: i32, span: u32, color: [u8; 4]) {
    let mut cursor = 0i32;
    while cursor < span as i32 {
        fill_rect(rgba, (width, height), (x + cursor, y), (2, 1), color);
        cursor += 4;
    }
}

struct DigitPen {
    x: i32,
    y: i32,
    cell: i32,
    color: [u8; 4],
}

fn draw_digits(rgba: &mut [u8], canvas: (u32, u32), pen: DigitPen, text: &str) {
    let cell = pen.cell.max(1);
    let advance = 6 * cell;
    for (index, ch) in text.chars().enumerate() {
        for (row, bits) in digit_bits(ch).iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    fill_rect(
                        rgba,
                        canvas,
                        (
                            pen.x + index as i32 * advance + col * cell,
                            pen.y + row as i32 * cell,
                        ),
                        (cell as u32, cell as u32),
                        pen.color,
                    );
                }
            }
        }
    }
}

fn digit_bits(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_click_ranges_use_character_offsets() {
        let text = "שלום hello\nnext";
        assert_eq!(word_range_at(text, 5), 5..10);
        assert_eq!(line_range_at(text, 7), 0..10);
        assert_eq!(line_range_at(text, 12), 11..15);
    }

    #[test]
    fn scroll_into_view_when_caret_below_fold() {
        let rect = TextRect {
            x: 0.0,
            y: 500.0,
            width: 1.5,
            height: 20.0,
        };
        let next = scroll_offset_for_rect(rect, 0.0, 200.0).expect("should scroll");
        assert!(next > 300.0, "expected scroll near caret, got {next}");
        assert!(scroll_offset_for_rect(rect, next, 200.0).is_none());
    }

    #[test]
    fn scroll_into_view_when_caret_above_fold() {
        let rect = TextRect {
            x: 0.0,
            y: 10.0,
            width: 1.5,
            height: 20.0,
        };
        let next = scroll_offset_for_rect(rect, 400.0, 200.0).expect("should scroll up");
        assert!(next < 50.0, "expected near-top scroll, got {next}");
    }

    #[test]
    fn gutter_digits_match_the_body_text() {
        let scale = gutter_digit_scale(15.0);
        let height = gutter_digit_height(15.0);
        assert_eq!(
            scale, 2,
            "a 15px font is a 2× digit, not the 3× giant bitmap"
        );
        assert!(
            (height - 15).abs() <= 2,
            "digit height {height}px should match the 15px body"
        );
        assert_ne!(height, 7, "not the old one-pixel 5×7 glyph");
        assert_ne!(height, 21, "not the 3× bitmap that overshot the body");
        let large = gutter_digit_height(28.0);
        assert!(
            (large - 28).abs() <= 3,
            "digits stay with the font size, got {large}px at 28px"
        );
        let one = gutter_width_for_lines(9, 15.0);
        let three = gutter_width_for_lines(100, 15.0);
        assert!(one >= 28.0, "one digit still has padding, got {one}");
        assert!(three > one);
        assert!(
            gutter_width_for_lines(10_000, 15.0) > 56.0,
            "four digits are not squeezed back down"
        );
    }

    #[test]
    fn long_document_raster_stays_viewport_sized_and_scrolls() {
        let mut text = String::new();
        for _ in 0..3_000 {
            text.push('\n');
        }
        text.push_str("HelloMarker\n");
        let surface = EditorSurface::new(text, Palette::light());
        surface.set_viewport(0.0, 320.0, 80.0);
        let (width, height, top) = surface.render();
        assert_eq!((width, height), (320, 80));
        assert_eq!(top.len(), 320 * 80 * 4);
        let content = surface.content_height();
        assert!(content > 400.0, "document should be taller than the window");
        surface.set_viewport(content - 80.0, 320.0, 80.0);
        let (width, height, bottom) = surface.render();
        assert_eq!((width, height), (320, 80));
        assert_eq!(bottom.len(), top.len());
        assert_ne!(top, bottom, "scrolling must repaint a different window");
    }

    #[test]
    fn line_numbers_paint_a_gutter_the_page_does_not() {
        let surface = EditorSurface::new("one\ntwo\nthree\n", Palette::light());
        surface.set_viewport(0.0, 240.0, 90.0);
        let gutter = surface.gutter() as usize;
        assert!(gutter > 8);
        let (width, _, with) = surface.render();
        let paper = color_bytes(Palette::light().paper_editor);
        let rail = with.as_chunks::<4>().0.chunks(width as usize).any(|row| {
            row[..gutter.min(row.len())]
                .iter()
                .any(|pixel| *pixel != paper)
        });
        assert!(rail, "gutter should not be the same paper as the page");
        surface.set_show_line_numbers(false);
        assert_eq!(surface.gutter(), 0.0);
        let (_, _, without) = surface.render();
        assert_ne!(with, without);
    }

    #[test]
    fn hebrew_window_raster_has_ink() {
        let surface = EditorSurface::new("שלום hello", Palette::light());
        surface.set_viewport(0.0, 480.0, 200.0);
        let (_w, _h, rgba) = surface.render();
        let paper = color_bytes(Palette::light().paper_editor);
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|px| *px != paper),
            "expected shaped glyphs in the viewport raster"
        );
    }
}
