use crate::buffer::Buffer;
use crate::diagnostic::Diagnostic;
use crate::selection::{Caret, Selection};

/// Recorded mutation so undo can land later without changing this API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Insert { offset: usize, text: String },
    Delete { offset: usize, text: String },
}

/// Buffer + logical selection. Visual Affinity caret is M0.1d.
#[derive(Debug, Clone)]
pub struct Session {
    buffer: Buffer,
    selection: Selection,
    version: u64,
    diagnostic_version: u64,
    diagnostics: Vec<Diagnostic>,
}

impl Session {
    pub fn new() -> Self {
        Self {
            buffer: Buffer::new(),
            selection: Selection::caret(0),
            version: 0,
            diagnostic_version: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn from_text(text: impl AsRef<str>) -> Self {
        Self {
            buffer: Buffer::from_text(text),
            selection: Selection::caret(0),
            version: 0,
            diagnostic_version: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn set_diagnostics(&mut self, version: u64, diagnostics: Vec<Diagnostic>) -> bool {
        if version < self.diagnostic_version || version < self.version {
            return false;
        }
        self.diagnostic_version = version;
        self.diagnostics = diagnostics;
        true
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = offset.min(self.buffer.len_chars());
        self.selection.move_to(offset, extend);
    }

    pub fn move_caret_to(&mut self, mut caret: Caret, extend: bool) {
        caret.offset = caret.offset.min(self.buffer.len_chars());
        self.selection.move_caret_to(caret, extend);
    }

    pub fn select_all(&mut self) {
        self.selection = Selection::new(0, self.buffer.len_chars());
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice(self.selection.range())
    }

    pub fn mark_clean(&mut self) {
        self.buffer.mark_clean();
    }

    pub fn mark_dirty(&mut self) {
        self.buffer.mark_dirty();
    }

    pub fn insert(&mut self, text: &str) -> Vec<Edit> {
        let mut edits = self.delete_selection();
        let offset = self.selection.caret_offset();
        if !text.is_empty() {
            self.buffer.insert(offset, text);
            edits.push(Edit::Insert {
                offset,
                text: text.to_string(),
            });
            self.selection.collapse_to(offset + text.chars().count());
        }
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    pub fn delete_backward(&mut self) -> Vec<Edit> {
        let edits = if self.selection.has_range() {
            self.delete_selection()
        } else {
            let head = self.selection.caret_offset();
            if head == 0 {
                return Vec::new();
            }
            let start = self.buffer.prev_grapheme(head);
            self.delete_range(start, head)
        };
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    pub fn delete_forward(&mut self) -> Vec<Edit> {
        let edits = if self.selection.has_range() {
            self.delete_selection()
        } else {
            let head = self.selection.caret_offset();
            if head >= self.buffer.len_chars() {
                return Vec::new();
            }
            let end = self.buffer.next_grapheme(head);
            self.delete_range(head, end)
        };
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    fn delete_selection(&mut self) -> Vec<Edit> {
        if !self.selection.has_range() {
            return Vec::new();
        }
        let range = self.selection.range();
        self.delete_range(range.start, range.end)
    }

    fn delete_range(&mut self, start: usize, end: usize) -> Vec<Edit> {
        if start >= end {
            return Vec::new();
        }
        let text = self.buffer.slice(start..end);
        self.buffer.delete(start..end);
        self.selection.collapse_to(start);
        vec![Edit::Delete {
            offset: start,
            text,
        }]
    }

    fn changed(&mut self) {
        self.version += 1;
        self.diagnostics.clear();
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_replaces_logical_selection() {
        let mut session = Session::from_text("שלום world");
        session.move_to(0, false);
        session.move_to(4, true);
        let edits = session.insert("hello");
        assert_eq!(session.buffer().as_text(), "hello world");
        assert_eq!(session.selection().caret_offset(), 5);
        assert_eq!(
            edits,
            vec![
                Edit::Delete {
                    offset: 0,
                    text: "שלום".into(),
                },
                Edit::Insert {
                    offset: 0,
                    text: "hello".into(),
                },
            ]
        );
    }

    #[test]
    fn backspace_deletes_one_grapheme() {
        let mut session = Session::from_text("a👩🏽‍💻b");
        session.move_to(session.buffer().next_grapheme(1), false);
        session.delete_backward();
        assert_eq!(session.buffer().as_text(), "ab");
        assert_eq!(session.selection().caret_offset(), 1);
    }

    #[test]
    fn mixed_hebrew_english_offsets_stay_logical() {
        let mut session = Session::from_text("abשcd");
        session.move_to(2, false);
        session.insert("XY");
        assert_eq!(session.buffer().as_text(), "abXYשcd");
        assert_eq!(session.selection().caret_offset(), 4);
        assert_eq!(session.buffer().char_at(4), Some('ש'));
    }

    #[test]
    fn stale_diagnostics_cannot_replace_newer_text() {
        let mut session = Session::from_text("abc");
        session.insert("x");
        assert!(!session.set_diagnostics(
            0,
            vec![Diagnostic {
                range: 0..1,
                severity: crate::DiagnosticSeverity::Error,
                message: "stale".into(),
            }],
        ));
        assert!(session.diagnostics().is_empty());
        assert!(session.set_diagnostics(session.version(), Vec::new()));
    }
}
