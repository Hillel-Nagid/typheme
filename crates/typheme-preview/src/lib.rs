//! Pixmap preview state, stale-result rejection, and Frozen viewport behavior.

pub use typheme_typst::{Diagnostic, PagePixmap, PreviewEvent, SourceRegion};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FollowMode {
    #[default]
    Live,
    Frozen,
}

impl FollowMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Live => Self::Frozen,
            Self::Frozen => Self::Live,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Frozen => "Frozen",
        }
    }

    pub fn is_frozen(self) -> bool {
        matches!(self, Self::Frozen)
    }
}

/// Generation token so stale compile results can be dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Generation(pub u64);

impl Generation {
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Debug, Clone)]
pub struct PreviewState {
    pub mode: FollowMode,
    pub generation: Generation,
    pub page: u32,
    pub page_count: u32,
    pub pages: Vec<PagePixmap>,
    pub diagnostics: Vec<Diagnostic>,
    pub highlight: Option<SourceRegion>,
    source_regions: Vec<SourceRegion>,
    pending: Option<PreviewEvent>,
}

impl PreviewState {
    pub fn new() -> Self {
        Self {
            page: 1,
            page_count: 0,
            mode: FollowMode::Live,
            generation: Generation::default(),
            pages: Vec::new(),
            diagnostics: Vec::new(),
            highlight: None,
            source_regions: Vec::new(),
            pending: None,
        }
    }

    pub fn toggle_frozen(&mut self) {
        self.mode = self.mode.toggle();
        if !self.mode.is_frozen()
            && let Some(event) = self.pending.take()
        {
            self.apply_now(event);
        }
    }

    pub fn request_compile(&mut self) -> Generation {
        self.generation = self.generation.next();
        self.generation
    }

    pub fn apply_compile(&mut self, event: PreviewEvent) -> bool {
        if event.generation < self.generation.0 {
            return false;
        }
        if self.mode.is_frozen() && !self.pages.is_empty() {
            self.pending = Some(event);
            return false;
        }
        self.apply_now(event);
        true
    }

    /// Page and highlight for `offset`, without touching the live preview.
    pub fn caret_target(regions: &[SourceRegion], offset: usize) -> Option<(u32, SourceRegion)> {
        let region = nearest_region(regions, offset)?;
        Some((region.page as u32 + 1, region))
    }

    pub fn follow_caret(&mut self, offset: usize) {
        if self.mode.is_frozen() {
            return;
        }
        let Some(region) = self
            .current_regions()
            .and_then(|regions| nearest_region(regions, offset))
        else {
            return;
        };
        self.page = region.page as u32 + 1;
        self.highlight = Some(region);
    }

    pub fn current_page(&self) -> Option<&PagePixmap> {
        self.pages.get(self.page.saturating_sub(1) as usize)
    }

    /// Manual page navigation. No-op while Frozen (scroll/focus locked).
    pub fn set_page(&mut self, page: u32) -> bool {
        if self.mode.is_frozen() || self.page_count == 0 {
            return false;
        }
        let page = page.clamp(1, self.page_count);
        if self.page == page {
            return false;
        }
        self.page = page;
        self.highlight = None;
        true
    }

    pub fn prev_page(&mut self) -> bool {
        self.set_page(self.page.saturating_sub(1))
    }

    pub fn next_page(&mut self) -> bool {
        self.set_page(self.page.saturating_add(1))
    }

    pub fn set_active_page_from_viewport(&mut self, page: u32) {
        if !self.mode.is_frozen() && self.page_count > 0 {
            self.page = page.clamp(1, self.page_count);
        }
    }

    pub fn source_regions(&self) -> &[SourceRegion] {
        &self.source_regions
    }

    fn apply_now(&mut self, event: PreviewEvent) {
        self.generation = Generation(event.generation);
        self.page_count = event.pages.len() as u32;
        self.page = self.page.clamp(1, self.page_count.max(1));
        self.pages = event.pages;
        self.diagnostics = event.diagnostics;
        self.source_regions = event.source_regions;
    }

    fn current_regions(&self) -> Option<&[SourceRegion]> {
        (!self.source_regions.is_empty()).then_some(self.source_regions.as_slice())
    }
}

impl Default for PreviewState {
    fn default() -> Self {
        Self::new()
    }
}

fn nearest_region(regions: &[SourceRegion], offset: usize) -> Option<SourceRegion> {
    regions
        .iter()
        .copied()
        .find(|region| offset >= region.start_char && offset < region.end_char)
        .or_else(|| {
            regions
                .iter()
                .copied()
                .min_by_key(|region| region.start_char.abs_diff(offset))
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn event(generation: u64, marker: u8) -> PreviewEvent {
        PreviewEvent {
            generation,
            pages: vec![PagePixmap {
                width: 10,
                height: 20,
                png: Arc::from([marker]),
                svg: None,
            }],
            diagnostics: Vec::new(),
            source_regions: vec![SourceRegion {
                start_char: 0,
                end_char: 10,
                page: 0,
                x: 0.0,
                y: 2.0,
                width: 10.0,
                height: 3.0,
            }],
        }
    }

    #[test]
    fn stale_compile_is_dropped() {
        let mut state = PreviewState::new();
        state.request_compile();
        state.request_compile();
        assert!(!state.apply_compile(event(1, 1)));
        assert!(state.pages.is_empty());
    }

    #[test]
    fn frozen_holds_pages_until_unfrozen() {
        let mut state = PreviewState::new();
        state.apply_compile(event(1, 1));
        state.toggle_frozen();
        assert!(!state.apply_compile(event(2, 2)));
        assert_eq!(state.pages[0].png.as_ref(), &[1]);
        state.toggle_frozen();
        assert_eq!(state.pages[0].png.as_ref(), &[2]);
    }

    #[test]
    fn freeze_toggle_without_compile_keeps_current_pages() {
        let mut state = PreviewState::new();
        state.apply_compile(event(1, 1));
        state.toggle_frozen();
        state.toggle_frozen();
        assert_eq!(state.pages[0].png.as_ref(), &[1]);
    }

    #[test]
    fn live_caret_selects_source_region() {
        let mut state = PreviewState::new();
        state.apply_compile(event(1, 1));
        state.follow_caret(5);
        assert_eq!(state.page, 1);
        assert_eq!(state.highlight.expect("highlight").y, 2.0);
    }

    fn multi_page_event(generation: u64) -> PreviewEvent {
        PreviewEvent {
            generation,
            pages: vec![
                PagePixmap {
                    width: 10,
                    height: 20,
                    png: Arc::from([1]),
                    svg: None,
                },
                PagePixmap {
                    width: 10,
                    height: 20,
                    png: Arc::from([2]),
                    svg: None,
                },
            ],
            diagnostics: Vec::new(),
            source_regions: Vec::new(),
        }
    }

    #[test]
    fn next_prev_page_navigates_when_live() {
        let mut state = PreviewState::new();
        state.apply_compile(multi_page_event(1));
        assert_eq!(state.page, 1);
        assert!(state.next_page());
        assert_eq!(state.page, 2);
        assert!(!state.next_page());
        assert!(state.prev_page());
        assert_eq!(state.page, 1);
    }

    #[test]
    fn frozen_blocks_manual_page_navigation() {
        let mut state = PreviewState::new();
        state.apply_compile(multi_page_event(1));
        state.toggle_frozen();
        assert!(!state.next_page());
        assert_eq!(state.page, 1);
        state.toggle_frozen();
        assert!(state.next_page());
        assert_eq!(state.page, 2);
    }
}
