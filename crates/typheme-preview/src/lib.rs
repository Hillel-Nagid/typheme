//! Preview surface types. Pixmap compile lands in M0.2.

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

#[derive(Debug, Clone, Default)]
pub struct PreviewState {
    pub mode: FollowMode,
    pub generation: Generation,
    pub page: u32,
    pub page_count: u32,
}

impl PreviewState {
    pub fn new() -> Self {
        Self {
            page: 1,
            page_count: 1,
            ..Self::default()
        }
    }

    pub fn toggle_frozen(&mut self) {
        self.mode = self.mode.toggle();
    }
}
