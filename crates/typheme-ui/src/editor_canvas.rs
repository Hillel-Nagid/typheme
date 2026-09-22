use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::time::{Duration, Instant};

use iced::advanced::image::{FilterMethod, Handle, Image};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::canvas::{self, Cache, Geometry, Path, Stroke};
use iced::widget::scrollable::Viewport;
use iced::widget::{Action, Canvas, Id, scrollable};
use iced::{Color, Element, Fill, Length, Point, Rectangle, Renderer, Size, Theme};

use typheme_editor::{
    Caret, Diagnostic, DiagnosticSeverity, FrameInput, LayoutEngine, Selection, TextRect,
    VisualDirection,
};

use crate::Message as AppMessage;
use crate::tokens::{FONT_SIZE_EDITOR, Palette};

#[derive(Debug, Clone)]
pub enum Message {
    MoveTo {
        caret: Caret,
        extend: bool,
    },
    MoveVisual {
        direction: VisualDirection,
        extend: bool,
    },
    MoveVertical {
        lines: i32,
        extend: bool,
    },
    Select {
        anchor: usize,
        caret: Caret,
    },
    MoveWord {
        direction: i32,
        extend: bool,
    },
    MoveLineBoundary {
        end: bool,
        extend: bool,
    },
    MoveDocumentBoundary {
        end: bool,
        extend: bool,
    },
    Insert(String),
    Backspace,
    Delete,
    Undo,
    Redo,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Complete,
    OpenFind,
    OpenDocument,
    SaveDocument,
    SelectNextOccurrence,
    Scrolled {
        offset_y: f32,
        viewport_h: f32,
    },
}

/// Stable id for editor `scrollable` — used by scroll-into-view tasks.
pub const EDITOR_SCROLL_ID: &str = "typheme-editor-scroll";

#[derive(Debug, Default)]
pub struct State {
    focused: bool,
    dragging: bool,
    last_click_at: Option<Instant>,
    last_click_position: Option<Point>,
    click_count: u8,
}

pub struct EditorCanvas {
    text: String,
    selection: Selection,
    occurrence_ranges: Vec<Range<usize>>,
    diagnostics: Vec<Diagnostic>,
    spelling_issues: Vec<Range<usize>>,
    find_matches: Vec<Range<usize>>,
    color: Color,
    danger: Color,
    warning: Color,
    text_mute: Color,
    text_faint: Color,
    hairline: Color,
    frozen_bg: Color,
    accent: Color,
    paper_gutter: Color,
    show_line_numbers: bool,
    font_size: f32,
    engine: RefCell<LayoutEngine>,
    cache: Cache,
    last_width: Cell<f32>,
    scroll_offset_y: Cell<f32>,
    viewport_height: Cell<f32>,
    vertical_goal_x: Cell<Option<f32>>,
    text_epoch: Cell<u64>,
    keyboard_enabled: Cell<bool>,
    flash: Cell<Option<(usize, usize)>>,
}

impl EditorCanvas {
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        let palette = Palette::LIGHT;
        Self {
            text: text.into(),
            selection: Selection::caret(0),
            occurrence_ranges: Vec::new(),
            diagnostics: Vec::new(),
            spelling_issues: Vec::new(),
            find_matches: Vec::new(),
            color,
            danger: palette.danger,
            warning: palette.warning,
            text_mute: palette.text_mute,
            text_faint: palette.text_faint,
            hairline: palette.hairline,
            frozen_bg: palette.frozen_bg,
            accent: palette.accent,
            paper_gutter: gutter_paper(palette),
            show_line_numbers: true,
            font_size: FONT_SIZE_EDITOR,
            engine: RefCell::new(LayoutEngine::new()),
            cache: Cache::new(),
            last_width: Cell::new(1.0),
            scroll_offset_y: Cell::new(0.0),
            viewport_height: Cell::new(600.0),
            vertical_goal_x: Cell::new(None),
            text_epoch: Cell::new(1),
            keyboard_enabled: Cell::new(true),
            flash: Cell::new(None),
        }
    }

    pub fn set_document(
        &mut self,
        text: impl Into<String>,
        selection: Selection,
        diagnostics: &[Diagnostic],
        spelling_issues: &[Range<usize>],
        find_matches: &[Range<usize>],
    ) {
        let text = text.into();
        if self.text != text {
            self.text = text;
            self.text_epoch.set(self.text_epoch.get().wrapping_add(1));
            self.cache.clear();
        }
        self.set_overlays(selection, diagnostics, spelling_issues, find_matches);
    }

    pub fn set_overlays(
        &mut self,
        selection: Selection,
        diagnostics: &[Diagnostic],
        spelling_issues: &[Range<usize>],
        find_matches: &[Range<usize>],
    ) {
        self.selection = selection;
        self.diagnostics.clear();
        self.diagnostics.extend_from_slice(diagnostics);
        self.spelling_issues.clear();
        self.spelling_issues.extend_from_slice(spelling_issues);
        self.find_matches.clear();
        self.find_matches.extend_from_slice(find_matches);
    }

    pub fn set_occurrence_ranges(&mut self, ranges: &[Range<usize>]) {
        if self.occurrence_ranges.as_slice() != ranges {
            self.occurrence_ranges.clear();
            self.occurrence_ranges.extend_from_slice(ranges);
            self.cache.clear();
        }
    }

    pub fn set_keyboard_enabled(&self, enabled: bool) {
        self.keyboard_enabled.set(enabled);
    }

    pub fn flash_range(&self, range: Option<(usize, usize)>) {
        self.flash.set(range);
        self.cache.clear();
    }

    pub fn set_font_size(&mut self, size: f32) {
        let size = size.clamp(10.0, 28.0);
        if (self.font_size - size).abs() > f32::EPSILON {
            self.font_size = size;
            self.cache.clear();
        }
    }

    pub fn set_font_family(&mut self, family: &str) {
        self.engine.borrow_mut().set_font_family(family);
        self.cache.clear();
    }

    pub fn set_line_height_ratio(&mut self, ratio: f32) {
        self.engine.borrow_mut().set_line_height_ratio(ratio);
        self.cache.clear();
    }

    pub fn set_color(&mut self, color: Color) {
        if self.color != color {
            self.color = color;
            self.cache.clear();
        }
    }

    pub fn set_palette(&mut self, palette: Palette) {
        let gutter = gutter_paper(palette);
        let changed = self.danger != palette.danger
            || self.warning != palette.warning
            || self.text_mute != palette.text_mute
            || self.text_faint != palette.text_faint
            || self.hairline != palette.hairline
            || self.frozen_bg != palette.frozen_bg
            || self.accent != palette.accent
            || self.paper_gutter != gutter;
        self.danger = palette.danger;
        self.warning = palette.warning;
        self.text_mute = palette.text_mute;
        self.text_faint = palette.text_faint;
        self.hairline = palette.hairline;
        self.frozen_bg = palette.frozen_bg;
        self.accent = palette.accent;
        self.paper_gutter = gutter;
        if changed {
            self.cache.clear();
        }
    }

    pub fn set_show_line_numbers(&mut self, show: bool) {
        if self.show_line_numbers != show {
            self.show_line_numbers = show;
            self.cache.clear();
        }
    }

    pub fn set_viewport(&mut self, offset_y: f32, viewport_h: f32) {
        // Integer scroll keeps the raster origin on device pixels.
        let offset_y = offset_y.max(0.0).floor();
        let changed = (self.scroll_offset_y.get() - offset_y).abs() > 0.5
            || (self.viewport_height.get() - viewport_h).abs() > 1.0;
        self.scroll_offset_y.set(offset_y);
        if viewport_h > 1.0 {
            self.viewport_height.set(viewport_h.floor().max(1.0));
        }
        if changed {
            self.cache.clear();
        }
    }

    pub fn view(&self) -> Element<'_, AppMessage> {
        let content_h = self
            .content_height()
            .max(self.viewport_height.get())
            .max(1.0);
        let canvas = Canvas::new(self)
            .width(Fill)
            .height(Length::Fixed(content_h));
        scrollable(canvas)
            .id(Id::new(EDITOR_SCROLL_ID))
            .width(Fill)
            .height(Fill)
            .on_scroll(|viewport: Viewport| {
                let offset = viewport.absolute_offset();
                AppMessage::Editor(Message::Scrolled {
                    offset_y: offset.y,
                    viewport_h: viewport.bounds().height,
                })
            })
            .into()
    }

    pub fn move_visual(&self, caret: Caret, direction: VisualDirection) -> Caret {
        let width = self.layout_width(self.last_width.get());
        self.engine.borrow_mut().move_visual(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width,
                font_size: self.font_size,
            },
            caret,
            direction,
        )
    }

    pub fn move_vertical(&self, caret: Caret, lines: i32) -> Caret {
        let width = self.layout_width(self.last_width.get());
        let x = match self.vertical_goal_x.get() {
            Some(x) => x,
            None => {
                let x = self
                    .engine
                    .borrow_mut()
                    .caret_rect(
                        FrameInput {
                            text: &self.text,
                            epoch: self.text_epoch.get(),
                            width,
                            font_size: self.font_size,
                        },
                        caret,
                    )
                    .x;
                self.vertical_goal_x.set(Some(x));
                x
            }
        };
        self.engine.borrow_mut().move_vertical_at(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width,
                font_size: self.font_size,
            },
            caret,
            lines,
            x,
        )
    }

    /// If the caret is outside the visible viewport, returns the absolute Y
    /// scroll offset that brings it back into view (with a small margin).
    pub fn scroll_offset_for_caret(&self, caret: Caret) -> Option<f32> {
        let width = self.layout_width(self.last_width.get());
        let vh = self.viewport_height.get();
        if vh <= 1.0 {
            return None;
        }
        let rect = self.engine.borrow_mut().caret_rect(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width,
                font_size: self.font_size,
            },
            caret,
        );
        scroll_offset_for_rect(rect, self.scroll_offset_y.get(), vh)
    }

    /// Prefer mid-viewport placement for diagnostic jumps.
    pub fn scroll_offset_for_flash(&self, range: Range<usize>) -> Option<f32> {
        let width = self.layout_width(self.last_width.get());
        let vh = self.viewport_height.get();
        if vh <= 1.0 || range.end <= range.start {
            return None;
        }
        let rects = self.overlay_rects(width, &[range]);
        let first = rects.first()?;
        let top = first.y;
        let bottom = rects
            .iter()
            .map(|rect| rect.y + rect.height)
            .fold(top, f32::max);
        let span = (bottom - top).max(first.height);
        let target = (top + span * 0.5 - vh * 0.5).max(0.0);
        let current = self.scroll_offset_y.get();
        if (target - current).abs() < 1.0 {
            None
        } else {
            Some(target)
        }
    }

    fn page_lines(&self) -> i32 {
        (self.viewport_height.get() / (self.font_size * 1.4))
            .floor()
            .max(1.0) as i32
    }

    fn content_height(&self) -> f32 {
        let width = self.layout_width(self.last_width.get());
        self.engine.borrow_mut().content_height(FrameInput {
            text: &self.text,
            epoch: self.text_epoch.get(),
            width,
            font_size: self.font_size,
        })
    }

    fn hit_test(&self, point: Point, width: f32) -> Caret {
        let gutter = self.gutter_width_for(width);
        let layout_w = (width - gutter).max(1.0);
        self.engine.borrow_mut().hit_test(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width: layout_w,
                font_size: self.font_size,
            },
            (point.x - gutter).max(0.0),
            point.y,
        )
    }

    fn paint_document(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        self.cache.draw(renderer, bounds.size(), |frame| {
            // Paint the cosmic-text swash pixmap. iced fill_text + Font::MONOSPACE
            // has no Hebrew fallback, so Hebrew clusters were invisible.
            let color = [
                (self.color.r * 255.0).round() as u8,
                (self.color.g * 255.0).round() as u8,
                (self.color.b * 255.0).round() as u8,
                (self.color.a * 255.0).round() as u8,
            ];
            let gutter = self.gutter_width_for(bounds.width);
            let overscan = 64.0;
            let window_y = (self.scroll_offset_y.get() - overscan).max(0.0).floor();
            let window_height = (self.viewport_height.get() + overscan * 2.0).ceil();
            let pixmap = self.engine.borrow_mut().rasterize_window(
                FrameInput {
                    text: &self.text,
                    epoch: self.text_epoch.get(),
                    width: self.layout_width(bounds.width),
                    font_size: self.font_size,
                },
                window_y,
                window_height,
                color,
            );
            if pixmap.width == 0 || pixmap.height == 0 {
                return;
            }
            let size = Size::new(pixmap.width as f32, pixmap.height as f32);
            let handle = Handle::from_rgba(pixmap.width, pixmap.height, pixmap.pixels);
            frame.draw_image(
                Rectangle::new(Point::new(gutter, window_y), size),
                Image::new(handle)
                    .filter_method(FilterMethod::Nearest)
                    .snap(true),
            );
        })
    }

    fn paint_selection(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let (y0, y1) = self.visible_y();
        let gutter = self.gutter_width_for(bounds.width);
        let mut ranges = self.occurrence_ranges.clone();
        if self.selection.has_range() {
            let primary = self.selection.range();
            if !ranges.contains(&primary) {
                ranges.push(primary);
            }
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for range in ranges {
            let rects = self.engine.borrow_mut().selection_rects(
                FrameInput {
                    text: &self.text,
                    epoch: self.text_epoch.get(),
                    width: self.layout_width(bounds.width),
                    font_size: self.font_size,
                },
                Selection::new(range.start, range.end),
                y0,
                y1,
            );
            for rect in rects {
                frame.fill_rectangle(
                    Point::new((rect.x + gutter).floor(), rect.y.floor()),
                    Size::new(rect.width.ceil().max(1.0), rect.height.ceil().max(1.0)),
                    Color::from_rgba(0.05, 0.55, 0.57, 0.24),
                );
            }
        }
        frame.into_geometry()
    }

    fn paint_find_matches(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let rects = self.overlay_rects(self.layout_width(bounds.width), &self.find_matches);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for rect in rects {
            frame.fill_rectangle(
                Point::new(rect.x + gutter, rect.y),
                Size::new(rect.width, rect.height),
                Color::from_rgba(0.95, 0.70, 0.18, 0.20),
            );
        }
        frame.into_geometry()
    }

    fn paint_flash(&self, renderer: &Renderer, bounds: Rectangle, range: Range<usize>) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let rects = self.overlay_rects(self.layout_width(bounds.width), &[range]);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let wash = Color::from_rgba(
            self.frozen_bg.r,
            self.frozen_bg.g,
            self.frozen_bg.b,
            0.55,
        );
        for rect in rects {
            frame.fill_rectangle(
                Point::new(rect.x + gutter, rect.y),
                Size::new(rect.width.max(8.0), rect.height),
                wash,
            );
        }
        frame.into_geometry()
    }

    fn paint_caret(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let rect = self.engine.borrow_mut().caret_rect(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width: self.layout_width(bounds.width),
                font_size: self.font_size,
            },
            self.selection.head_caret(),
        );
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let path = Path::rectangle(
            Point::new((rect.x + gutter).round(), rect.y.round()),
            Size::new(rect.width.ceil().max(1.0), rect.height.ceil().max(1.0)),
        );
        frame.fill(&path, self.color);
        frame.into_geometry()
    }

    fn paint_diagnostics(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let width = self.layout_width(bounds.width);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // Warnings first; errors on top so overlapping glyphs show danger.
        let mut ordered: Vec<&Diagnostic> = self.diagnostics.iter().collect();
        ordered.sort_by_key(|diagnostic| match diagnostic.severity {
            DiagnosticSeverity::Warning => 0u8,
            DiagnosticSeverity::Error => 1u8,
        });
        for diagnostic in ordered {
            let color = diagnostic_underline_color(diagnostic.severity, self.danger, self.warning);
            let width_stroke = match diagnostic.severity {
                DiagnosticSeverity::Error => 1.8,
                DiagnosticSeverity::Warning => 1.6,
            };
            let rects = self.overlay_rects(width, std::slice::from_ref(&diagnostic.range));
            for rect in rects {
                paint_squiggle(
                    &mut frame,
                    rect.x + gutter,
                    rect.y + rect.height - 1.0,
                    rect.width,
                    color,
                    width_stroke,
                );
            }
        }
        frame.into_geometry()
    }

    fn paint_spelling(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let rects = self.overlay_rects(self.layout_width(bounds.width), &self.spelling_issues);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for rect in rects {
            paint_squiggle(
                &mut frame,
                rect.x + gutter,
                rect.y + rect.height - 1.0,
                rect.width,
                Color::from_rgb(0.88, 0.55, 0.12),
                1.0,
            );
        }
        frame.into_geometry()
    }

    fn paint_gutter(&self, renderer: &Renderer, bounds: Rectangle) -> Geometry {
        let gutter = self.gutter_width_for(bounds.width);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        if gutter <= 0.5 {
            return frame.into_geometry();
        }
        let (y0, y1) = self.visible_y();
        let width = self.layout_width(bounds.width);
        frame.fill_rectangle(
            Point::new(0.0, y0),
            Size::new(gutter, (y1 - y0).max(bounds.height)),
            self.paper_gutter,
        );
        let hairline = Path::line(Point::new(gutter - 0.5, y0), Point::new(gutter - 0.5, y1));
        frame.stroke(
            &hairline,
            Stroke::default()
                .with_width(1.0)
                .with_color(self.hairline),
        );

        let lines = self.engine.borrow_mut().source_lines_in_y(
            FrameInput {
                text: &self.text,
                epoch: self.text_epoch.get(),
                width,
                font_size: self.font_size,
            },
            y0,
            y1,
        );
        let current = self
            .engine
            .borrow_mut()
            .source_line_for_offset(
                FrameInput {
                    text: &self.text,
                    epoch: self.text_epoch.get(),
                    width,
                    font_size: self.font_size,
                },
                self.selection.head_caret().offset,
            )
            .map(|span| span.index);
        let number_x = gutter - 8.0;
        for span in lines {
            let is_current = current == Some(span.index);
            if is_current {
                let wash = Color::from_rgba(self.accent.r, self.accent.g, self.accent.b, 0.06);
                frame.fill_rectangle(
                    Point::new(gutter, span.top),
                    Size::new(width.max(1.0), span.height.max(1.0)),
                    wash,
                );
            }
            let label = format!("{}", span.index + 1);
            frame.fill_text(canvas::Text {
                content: label,
                position: Point::new(number_x, span.top + span.height * 0.5),
                color: if is_current {
                    self.text_mute
                } else {
                    self.text_faint
                },
                size: 12.0.into(),
                align_x: iced::advanced::text::Alignment::Right,
                align_y: iced::alignment::Vertical::Center,
                font: iced::Font {
                    family: iced::font::Family::Name("Segoe UI"),
                    ..iced::Font::DEFAULT
                },
                ..canvas::Text::default()
            });
        }
        frame.into_geometry()
    }

    fn layout_width(&self, width: f32) -> f32 {
        (width.floor() - self.gutter_width_for(width))
            .max(1.0)
    }

    fn gutter_width_for(&self, _width: f32) -> f32 {
        if !self.show_line_numbers {
            return 0.0;
        }
        // Count lines from the buffer. Do not touch the layout RefCell here:
        // callers often already hold `engine.borrow_mut()` while computing width.
        let count = if self.text.is_empty() {
            1
        } else {
            self.text.bytes().filter(|byte| *byte == b'\n').count() + 1
        };
        gutter_width_for_lines(count)
    }

    fn visible_y(&self) -> (f32, f32) {
        let y0 = self.scroll_offset_y.get();
        let y1 = y0 + self.viewport_height.get() + 64.0;
        (y0, y1)
    }

    fn overlay_rects(&self, width: f32, ranges: &[Range<usize>]) -> Vec<TextRect> {
        let (y0, y1) = self.visible_y();
        let width = width.max(1.0);
        let epoch = self.text_epoch.get();
        let font_size = self.font_size;
        let mut engine = self.engine.borrow_mut();
        let span = engine.char_span_for_y(
            FrameInput {
                text: &self.text,
                epoch,
                width,
                font_size,
            },
            y0,
            y1,
        );
        let start = ranges.partition_point(|range| range.end <= span.start);
        let end = start + ranges[start..].partition_point(|range| range.start < span.end);
        let mut rects = Vec::new();
        for range in &ranges[start..end] {
            rects.extend(engine.selection_rects(
                FrameInput {
                    text: &self.text,
                    epoch,
                    width,
                    font_size,
                },
                Selection::new(range.start, range.end),
                y0,
                y1,
            ));
        }
        rects
    }
}

/// Pure scroll-into-view math (unit-tested). Returns new absolute Y if a scroll is needed.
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

pub fn diagnostic_underline_color(
    severity: DiagnosticSeverity,
    danger: Color,
    warning: Color,
) -> Color {
    match severity {
        DiagnosticSeverity::Error => danger,
        DiagnosticSeverity::Warning => warning,
    }
}

pub fn gutter_width_for_lines(line_count: usize) -> f32 {
    let digits = ((line_count.max(1) as f32).log10().floor() as u32) + 1;
    let width = 28.0 + digits as f32 * 8.0;
    width.clamp(40.0, 56.0)
}

fn gutter_paper(palette: Palette) -> Color {
    Color::from_rgb(
        palette.paper_editor.r * 0.92 + palette.desk.r * 0.08,
        palette.paper_editor.g * 0.92 + palette.desk.g * 0.08,
        palette.paper_editor.b * 0.92 + palette.desk.b * 0.08,
    )
}

fn paint_squiggle(
    frame: &mut canvas::Frame,
    x0: f32,
    y: f32,
    width: f32,
    color: Color,
    stroke_width: f32,
) {
    let mut x = x0;
    let end = x0 + width;
    while x < end {
        let path = Path::new(|builder| {
            builder.move_to(Point::new(x, y));
            builder.line_to(Point::new((x + 2.0).min(end), y - 1.5));
            builder.line_to(Point::new((x + 4.0).min(end), y));
        });
        frame.stroke(
            &path,
            Stroke::default()
                .with_width(stroke_width)
                .with_color(color),
        );
        x += 4.0;
    }
}

impl canvas::Program<AppMessage> for &EditorCanvas {
    type State = State;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<AppMessage>> {
        let publish = |message| Some(Action::publish(AppMessage::Editor(message)).and_capture());

        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                self.vertical_goal_x.set(None);
                let Some(point) = cursor.position_in(bounds) else {
                    state.focused = false;
                    state.dragging = false;
                    return None;
                };
                state.focused = true;
                state.dragging = true;
                let now = Instant::now();
                let repeated = state
                    .last_click_at
                    .zip(state.last_click_position)
                    .is_some_and(|(at, previous)| {
                        now.duration_since(at) <= Duration::from_millis(500)
                            && (point.x - previous.x).powi(2) + (point.y - previous.y).powi(2)
                                <= 25.0
                    });
                state.click_count = if repeated {
                    state.click_count % 3 + 1
                } else {
                    1
                };
                state.last_click_at = Some(now);
                state.last_click_position = Some(point);

                let caret = self.hit_test(point, bounds.width);
                match state.click_count {
                    2 => {
                        let range = word_range_at(&self.text, caret.offset);
                        publish(Message::Select {
                            anchor: range.start,
                            caret: Caret::new(range.end, caret.affinity),
                        })
                    }
                    3 => {
                        let range = line_range_at(&self.text, caret.offset);
                        publish(Message::Select {
                            anchor: range.start,
                            caret: Caret::new(range.end, caret.affinity),
                        })
                    }
                    _ => publish(Message::MoveTo {
                        caret,
                        extend: false,
                    }),
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
                Some(Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let Some(point) = cursor.position_from(bounds.position()) else {
                    state.dragging = false;
                    return None;
                };
                publish(Message::MoveTo {
                    caret: self.hit_test(point, bounds.width),
                    extend: true,
                })
            }
            canvas::Event::Mouse(mouse::Event::CursorLeft) => {
                state.dragging = false;
                None
            }
            canvas::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if state.focused && self.keyboard_enabled.get() => {
                let extend = modifiers.shift();
                let command = modifiers.command();
                if !matches!(
                    key.as_ref(),
                    Key::Named(Named::ArrowUp | Named::ArrowDown | Named::PageUp | Named::PageDown)
                ) {
                    self.vertical_goal_x.set(None);
                }
                match key.as_ref() {
                    Key::Named(Named::ArrowLeft) if command => publish(Message::MoveWord {
                        direction: -1,
                        extend,
                    }),
                    Key::Named(Named::ArrowRight) if command => publish(Message::MoveWord {
                        direction: 1,
                        extend,
                    }),
                    Key::Named(Named::ArrowLeft) => publish(Message::MoveVisual {
                        direction: VisualDirection::Left,
                        extend,
                    }),
                    Key::Named(Named::ArrowRight) => publish(Message::MoveVisual {
                        direction: VisualDirection::Right,
                        extend,
                    }),
                    Key::Named(Named::ArrowUp) => {
                        publish(Message::MoveVertical { lines: -1, extend })
                    }
                    Key::Named(Named::ArrowDown) => {
                        publish(Message::MoveVertical { lines: 1, extend })
                    }
                    Key::Named(Named::Home) if command => {
                        self.vertical_goal_x.set(None);
                        publish(Message::MoveDocumentBoundary { end: false, extend })
                    }
                    Key::Named(Named::End) if command => {
                        self.vertical_goal_x.set(None);
                        publish(Message::MoveDocumentBoundary { end: true, extend })
                    }
                    Key::Named(Named::Home) => {
                        self.vertical_goal_x.set(None);
                        publish(Message::MoveLineBoundary { end: false, extend })
                    }
                    Key::Named(Named::End) => {
                        self.vertical_goal_x.set(None);
                        publish(Message::MoveLineBoundary { end: true, extend })
                    }
                    Key::Named(Named::PageUp) => publish(Message::MoveVertical {
                        lines: -self.page_lines(),
                        extend,
                    }),
                    Key::Named(Named::PageDown) => publish(Message::MoveVertical {
                        lines: self.page_lines(),
                        extend,
                    }),
                    Key::Named(Named::Backspace) => publish(Message::Backspace),
                    Key::Named(Named::Delete) => publish(Message::Delete),
                    Key::Named(Named::Enter) => publish(Message::Insert("\n".into())),
                    Key::Named(Named::Tab) => publish(Message::Insert("\t".into())),
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("a") =>
                    {
                        publish(Message::SelectAll)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("d") =>
                    {
                        publish(Message::SelectNextOccurrence)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("c") =>
                    {
                        publish(Message::Copy)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("x") =>
                    {
                        publish(Message::Cut)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("v") =>
                    {
                        publish(Message::Paste)
                    }
                    Key::Character(" ") if command => publish(Message::Complete),
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("s") =>
                    {
                        publish(Message::SaveDocument)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("o") =>
                    {
                        publish(Message::OpenDocument)
                    }
                    Key::Character(value)
                        if command
                            && !extend
                            && !modifiers.alt()
                            && value.eq_ignore_ascii_case("f") =>
                    {
                        publish(Message::OpenFind)
                    }
                    Key::Character(value)
                        if command && extend && value.eq_ignore_ascii_case("z") =>
                    {
                        publish(Message::Redo)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("z") => {
                        publish(Message::Undo)
                    }
                    Key::Character(value) if command && value.eq_ignore_ascii_case("y") => {
                        publish(Message::Redo)
                    }
                    Key::Character(value) if !command && !modifiers.alt() => {
                        let insert = text
                            .as_ref()
                            .filter(|value| !value.chars().any(char::is_control))
                            .map(|value| value.to_string())
                            .filter(|value| !value.is_empty())
                            .or_else(|| {
                                let raw = value.to_string();
                                (!raw.is_empty() && !raw.chars().any(char::is_control))
                                    .then_some(raw)
                            });
                        insert.map(|value| {
                            Action::publish(AppMessage::Editor(Message::Insert(value))).and_capture()
                        })
                    }
                    _ => None,
                }
            }
            canvas::Event::InputMethod(iced::advanced::input_method::Event::Commit(text))
                if state.focused && self.keyboard_enabled.get() =>
            {
                publish(Message::Insert(text.clone()))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        self.last_width.set(bounds.width.floor().max(1.0));
        let mut layers = Vec::with_capacity(4);
        // Shape the pixmap before overlays so selection uses the same line boxes.
        layers.push(self.paint_document(renderer, bounds));
        if self.show_line_numbers {
            layers.push(self.paint_gutter(renderer, bounds));
        }
        if !self.find_matches.is_empty() {
            layers.push(self.paint_find_matches(renderer, bounds));
        }
        if self.selection.has_range() || !self.occurrence_ranges.is_empty() {
            layers.push(self.paint_selection(renderer, bounds));
        }
        if !self.diagnostics.is_empty() {
            layers.push(self.paint_diagnostics(renderer, bounds));
        }
        if !self.spelling_issues.is_empty() {
            layers.push(self.paint_spelling(renderer, bounds));
        }
        if let Some((start, end)) = self.flash.get()
            && end > start
        {
            layers.push(self.paint_flash(renderer, bounds, start..end));
        }
        if state.focused && !self.selection.has_range() {
            layers.push(self.paint_caret(renderer, bounds));
        }
        layers
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

fn word_range_at(text: &str, offset: usize) -> Range<usize> {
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

fn char_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

fn line_range_at(text: &str, offset: usize) -> Range<usize> {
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
        assert!(
            scroll_offset_for_rect(rect, next, 200.0).is_none(),
            "caret should be visible after scroll"
        );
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
    fn overlay_ranges_can_change_length_between_frames() {
        let mut editor = EditorCanvas::new("hello", Color::BLACK);
        let spelling = vec![0..2, 2..5];
        let matches = vec![1..2, 3..4];
        editor.set_document("hello", Selection::caret(0), &[], &spelling, &matches);
        editor.set_document("hello", Selection::caret(0), &[], &[], &[]);
    }

    #[test]
    fn diagnostic_underline_uses_severity_tokens() {
        let danger = Color::from_rgb(0.7, 0.1, 0.1);
        let warning = Color::from_rgb(0.7, 0.4, 0.05);
        assert_eq!(
            diagnostic_underline_color(DiagnosticSeverity::Error, danger, warning),
            danger
        );
        assert_eq!(
            diagnostic_underline_color(DiagnosticSeverity::Warning, danger, warning),
            warning
        );
    }

    #[test]
    fn gutter_width_grows_with_line_digits() {
        assert!((gutter_width_for_lines(9) - 40.0).abs() < f32::EPSILON);
        assert!(gutter_width_for_lines(100) > gutter_width_for_lines(9));
        assert!(gutter_width_for_lines(10_000) <= 56.0);
    }

    #[test]
    fn soft_wrap_shares_one_logical_line_number() {
        let mut engine = LayoutEngine::new();
        let text = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz";
        let spans = engine.source_lines_in_y(
            FrameInput {
                text,
                epoch: 1,
                width: 80.0,
                font_size: 15.0,
            },
            0.0,
            400.0,
        );
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].index, 0);
        assert!(spans[0].height > 20.0, "wrapped line should be taller");
    }
}
