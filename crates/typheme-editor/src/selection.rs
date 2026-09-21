use std::ops::Range;

/// Which side of a visual BiDi boundary owns the caret.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Affinity {
    Before,
    #[default]
    After,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    pub offset: usize,
    pub affinity: Affinity,
}

impl Caret {
    pub const fn new(offset: usize, affinity: Affinity) -> Self {
        Self { offset, affinity }
    }
}

/// Caret and selection in logical (rope char) offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub affinity: Affinity,
}

impl Selection {
    pub fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
            affinity: Affinity::After,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            affinity: Affinity::After,
        }
    }

    pub fn with_caret(anchor: usize, caret: Caret) -> Self {
        Self {
            anchor,
            head: caret.offset,
            affinity: caret.affinity,
        }
    }

    pub fn has_range(&self) -> bool {
        self.anchor != self.head
    }

    pub fn caret_offset(&self) -> usize {
        self.head
    }

    pub fn head_caret(&self) -> Caret {
        Caret::new(self.head, self.affinity)
    }

    pub fn range(&self) -> Range<usize> {
        if self.head >= self.anchor {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }

    pub fn collapse_to(&mut self, offset: usize) {
        self.anchor = offset;
        self.head = offset;
        self.affinity = Affinity::After;
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.move_caret_to(Caret::new(offset, Affinity::After), extend);
    }

    pub fn move_caret_to(&mut self, caret: Caret, extend: bool) {
        self.head = caret.offset;
        self.affinity = caret.affinity;
        if !extend {
            self.anchor = caret.offset;
        }
    }

    pub fn clamp(&mut self, len: usize) {
        self.anchor = self.anchor.min(len);
        self.head = self.head.min(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backward_selection_normalizes_range() {
        let selection = Selection::new(8, 3);
        assert_eq!(selection.range(), 3..8);
        assert!(selection.has_range());
    }

    #[test]
    fn caret_affinity_survives_selection_extension() {
        let mut selection = Selection::caret(2);
        selection.move_caret_to(Caret::new(5, Affinity::Before), true);
        assert_eq!(selection.anchor, 2);
        assert_eq!(selection.head_caret(), Caret::new(5, Affinity::Before));
    }
}
