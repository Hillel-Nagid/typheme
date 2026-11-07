use std::ops::Range;

use crate::buffer::Buffer;
use crate::diagnostic::Diagnostic;
use crate::selection::{Caret, Selection};

const HISTORY_LIMIT: usize = 256;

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
    /// Extra ranges from Ctrl+D (select next occurrence). Primary is `selection`.
    occurrence_extras: Vec<Range<usize>>,
    occurrence_needle: Option<String>,
    version: u64,
    diagnostic_version: u64,
    diagnostics: Vec<Diagnostic>,
    clean_text: Option<String>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}

#[derive(Debug, Clone)]
struct HistoryEntry {
    buffer: Buffer,
    selection: Selection,
}

impl Session {
    pub fn new() -> Self {
        Self {
            buffer: Buffer::new(),
            selection: Selection::caret(0),
            occurrence_extras: Vec::new(),
            occurrence_needle: None,
            version: 0,
            diagnostic_version: 0,
            diagnostics: Vec::new(),
            clean_text: Some(String::new()),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn from_text(text: impl AsRef<str>) -> Self {
        let text = text.as_ref();
        Self {
            buffer: Buffer::from_text(text),
            selection: Selection::caret(0),
            occurrence_extras: Vec::new(),
            occurrence_needle: None,
            version: 0,
            diagnostic_version: 0,
            diagnostics: Vec::new(),
            clean_text: Some(text.to_owned()),
            undo: Vec::new(),
            redo: Vec::new(),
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
        if version == self.diagnostic_version && self.diagnostics == diagnostics {
            return false;
        }
        self.diagnostic_version = version;
        self.diagnostics = diagnostics;
        true
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.clear_occurrences();
        let offset = offset.min(self.buffer.len_chars());
        self.selection.move_to(offset, extend);
    }

    pub fn move_caret_to(&mut self, mut caret: Caret, extend: bool) {
        self.clear_occurrences();
        caret.offset = caret.offset.min(self.buffer.len_chars());
        self.selection.move_caret_to(caret, extend);
    }

    pub fn select_all(&mut self) {
        self.clear_occurrences();
        self.selection = Selection::new(0, self.buffer.len_chars());
    }

    pub fn select(&mut self, anchor: usize, caret: Caret) {
        self.clear_occurrences();
        self.selection = Selection::with_caret(
            anchor.min(self.buffer.len_chars()),
            Caret::new(caret.offset.min(self.buffer.len_chars()), caret.affinity),
        );
    }

    /// Ctrl+D: select the word under the caret, then each call adds the next match.
    pub fn select_next_occurrence(&mut self) -> bool {
        if !self.selection.has_range() {
            let range = word_range_at(&self.buffer.as_text(), self.selection.caret_offset());
            if range.start >= range.end {
                return false;
            }
            self.selection = Selection::new(range.start, range.end);
            self.occurrence_needle = Some(self.selected_text());
            self.occurrence_extras.clear();
            return true;
        }

        let needle = if let Some(needle) = self.occurrence_needle.clone() {
            needle
        } else {
            let needle = self.selected_text();
            self.occurrence_needle = Some(needle.clone());
            needle
        };
        if needle.is_empty() {
            return false;
        }

        let mut selected = self.occurrence_ranges();
        selected.sort_by_key(|range| range.start);
        let search_from = selected
            .last()
            .map(|range| range.end)
            .unwrap_or_else(|| self.selection.range().end);

        let Some(next) = next_unselected_match(&self.buffer, &needle, search_from, &selected)
        else {
            return false;
        };

        let primary = self.selection.range();
        if !self.occurrence_extras.contains(&primary) && primary.start < primary.end {
            self.occurrence_extras.push(primary);
        }
        self.selection = Selection::new(next.start, next.end);
        true
    }

    pub fn occurrence_ranges(&self) -> Vec<Range<usize>> {
        let mut ranges = self.occurrence_extras.clone();
        if self.selection.has_range() {
            let primary = self.selection.range();
            if !ranges.contains(&primary) {
                ranges.push(primary);
            }
        }
        ranges
    }

    fn clear_occurrences(&mut self) {
        self.occurrence_extras.clear();
        self.occurrence_needle = None;
    }

    pub fn move_word(&mut self, direction: i32, extend: bool) {
        let chars: Vec<char> = self.buffer.as_text().chars().collect();
        let mut offset = self.selection.caret_offset().min(chars.len());
        if direction < 0 {
            while offset > 0 && !is_word_char(chars[offset - 1]) {
                offset -= 1;
            }
            while offset > 0 && is_word_char(chars[offset - 1]) {
                offset -= 1;
            }
        } else {
            while offset < chars.len() && is_word_char(chars[offset]) {
                offset += 1;
            }
            while offset < chars.len() && !is_word_char(chars[offset]) {
                offset += 1;
            }
        }
        self.move_to(offset, extend);
    }

    pub fn move_line_boundary(&mut self, end: bool, extend: bool) {
        let (line, _) = self
            .buffer
            .offset_to_line_col(self.selection.caret_offset());
        let Some(range) = self.buffer.line_range(line) else {
            return;
        };
        let mut offset = if end { range.end } else { range.start };
        if end && offset > range.start && self.buffer.char_at(offset - 1) == Some('\n') {
            offset -= 1;
            if offset > range.start && self.buffer.char_at(offset - 1) == Some('\r') {
                offset -= 1;
            }
        }
        self.move_to(offset, extend);
    }

    pub fn move_document_boundary(&mut self, end: bool, extend: bool) {
        self.move_to(if end { self.buffer.len_chars() } else { 0 }, extend);
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice(self.selection.range())
    }

    pub fn mark_clean(&mut self) {
        self.buffer.mark_clean();
        self.clean_text = Some(self.buffer.as_text());
    }

    pub fn mark_dirty(&mut self) {
        self.buffer.mark_dirty();
        self.clean_text = None;
    }

    pub fn insert(&mut self, text: &str) -> Vec<Edit> {
        if self.occurrence_extras.is_empty() {
            return self.insert_primary(text);
        }
        let primary = self.selection.range();
        let mut targets = self.occurrence_extras.clone();
        if !targets.contains(&primary) {
            targets.push(primary.clone());
        }
        if text.is_empty() && targets.iter().all(|range| range.start == range.end) {
            return Vec::new();
        }
        self.record_history();
        targets.sort_by_key(|range| std::cmp::Reverse(range.start));
        targets.dedup();
        let inserted = text.chars().count();
        let mut edits = Vec::new();
        let mut carets = Vec::new();
        for range in targets {
            let is_primary = range == primary;
            let start = range.start.min(self.buffer.len_chars());
            let end = range.end.min(self.buffer.len_chars()).max(start);
            if start < end {
                let deleted = self.buffer.slice(start..end);
                self.buffer.delete(start..end);
                edits.push(Edit::Delete {
                    offset: start,
                    text: deleted,
                });
            }
            if !text.is_empty() {
                self.buffer.insert(start, text);
                edits.push(Edit::Insert {
                    offset: start,
                    text: text.to_string(),
                });
            }
            carets.push((is_primary, start + inserted));
        }
        let mut extras = Vec::new();
        let mut primary_caret = self.selection.caret_offset();
        for (is_primary, caret) in carets {
            if is_primary {
                primary_caret = caret;
            } else {
                extras.push(caret..caret);
            }
        }
        self.selection.collapse_to(primary_caret);
        self.occurrence_extras = extras;
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    fn insert_primary(&mut self, text: &str) -> Vec<Edit> {
        if text.is_empty() && !self.selection.has_range() {
            return Vec::new();
        }
        self.clear_occurrences();
        self.record_history();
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

    /// Replace an exact character span (find/replace). Clears multi-occurrence extras.
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str) -> Vec<Edit> {
        let start = start.min(self.buffer.len_chars());
        let end = end.min(self.buffer.len_chars()).max(start);
        if start == end && text.is_empty() {
            return Vec::new();
        }
        self.clear_occurrences();
        self.record_history();
        let mut edits = Vec::new();
        if start < end {
            let deleted = self.buffer.slice(start..end);
            self.buffer.delete(start..end);
            edits.push(Edit::Delete {
                offset: start,
                text: deleted,
            });
        }
        if !text.is_empty() {
            self.buffer.insert(start, text);
            edits.push(Edit::Insert {
                offset: start,
                text: text.to_string(),
            });
        }
        self.selection.collapse_to(start + text.chars().count());
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    pub fn delete_backward(&mut self) -> Vec<Edit> {
        if !self.selection.has_range() && self.selection.caret_offset() == 0 {
            return Vec::new();
        }
        self.clear_occurrences();
        self.record_history();
        let edits = if self.selection.has_range() {
            self.delete_selection()
        } else {
            let head = self.selection.caret_offset();
            let start = self.buffer.prev_grapheme(head);
            self.delete_range(start, head)
        };
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    pub fn delete_forward(&mut self) -> Vec<Edit> {
        if !self.selection.has_range() && self.selection.caret_offset() >= self.buffer.len_chars() {
            return Vec::new();
        }
        self.clear_occurrences();
        self.record_history();
        let edits = if self.selection.has_range() {
            self.delete_selection()
        } else {
            let head = self.selection.caret_offset();
            let end = self.buffer.next_grapheme(head);
            self.delete_range(head, end)
        };
        if !edits.is_empty() {
            self.changed();
        }
        edits
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.history_entry());
        self.restore(previous);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = self.history_entry();
        self.push_undo(current);
        self.restore(next);
        true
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

    fn history_entry(&self) -> HistoryEntry {
        HistoryEntry {
            buffer: self.buffer.clone(),
            selection: self.selection,
        }
    }

    fn record_history(&mut self) {
        let current = self.history_entry();
        self.push_undo(current);
        self.redo.clear();
    }

    fn push_undo(&mut self, entry: HistoryEntry) {
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(entry);
    }

    fn restore(&mut self, entry: HistoryEntry) {
        self.clear_occurrences();
        self.buffer = entry.buffer;
        self.selection = entry.selection;
        let text = self.buffer.as_text();
        if self.clean_text.as_deref() == Some(text.as_str()) {
            self.buffer.mark_clean();
        } else {
            self.buffer.mark_dirty();
        }
        self.changed();
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let mut index = offset.min(chars.len());
    if index == chars.len() {
        index = chars.len() - 1;
    }
    if !is_word_char(chars[index]) {
        if index > 0 && is_word_char(chars[index - 1]) {
            index -= 1;
        } else {
            return offset..offset;
        }
    }
    let mut start = index;
    let mut end = index + 1;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    start..end
}

fn next_unselected_match(
    buffer: &Buffer,
    needle: &str,
    from: usize,
    selected: &[Range<usize>],
) -> Option<Range<usize>> {
    let first = buffer
        .find_next(needle, from)
        .or_else(|| buffer.find_next(needle, 0))?;
    let mut candidate = first.clone();
    for _ in 0..selected.len().saturating_add(2) {
        if !selected.contains(&candidate) {
            return Some(candidate);
        }
        let next_from = candidate.end;
        candidate = buffer
            .find_next(needle, next_from)
            .or_else(|| buffer.find_next(needle, 0))?;
        if candidate == first {
            return None;
        }
    }
    None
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
    fn replace_range_exact_ascii_span() {
        let mut session = Session::from_text("= Section 3\n");
        session.replace_range(2, 11, "Section Three");
        assert_eq!(session.buffer().as_text(), "= Section Three\n");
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
        assert!(
            !session.set_diagnostics(session.version(), Vec::new()),
            "an unchanged diagnostic snapshot must not repaint"
        );
    }

    #[test]
    fn undo_redo_restores_mixed_text_and_selection() {
        let mut session = Session::from_text("שלום hello");
        session.move_to(4, false);
        session.insert(" + עברית");
        let edited = session.buffer().as_text();
        assert!(session.undo());
        assert_eq!(session.buffer().as_text(), "שלום hello");
        assert_eq!(session.selection().caret_offset(), 4);
        assert!(session.redo());
        assert_eq!(session.buffer().as_text(), edited);
    }

    #[test]
    fn new_edit_clears_redo_history() {
        let mut session = Session::from_text("ab");
        session.move_to(2, false);
        session.insert("c");
        assert!(session.undo());
        session.insert("d");
        assert!(!session.redo());
        assert_eq!(session.buffer().as_text(), "abd");
    }

    #[test]
    fn undo_dirty_state_tracks_the_latest_explicit_save() {
        let mut session = Session::new();
        session.insert("a");
        session.mark_clean();
        session.insert("b");
        assert!(session.buffer().is_dirty());
        assert!(session.undo());
        assert_eq!(session.buffer().as_text(), "a");
        assert!(!session.buffer().is_dirty());
        assert!(session.undo());
        assert_eq!(session.buffer().as_text(), "");
        assert!(session.buffer().is_dirty());
    }

    #[test]
    fn word_and_line_navigation_use_character_offsets() {
        let mut session = Session::from_text("שלום hello\nnext");
        session.move_to(10, false);
        session.move_word(-1, false);
        assert_eq!(session.selection().caret_offset(), 5);
        session.move_line_boundary(false, false);
        assert_eq!(session.selection().caret_offset(), 0);
        session.move_line_boundary(true, false);
        assert_eq!(session.selection().caret_offset(), 10);
        session.move_document_boundary(true, false);
        assert_eq!(
            session.selection().caret_offset(),
            session.buffer().len_chars()
        );
    }

    #[test]
    fn ctrl_d_selects_word_then_next_occurrence() {
        let mut session = Session::from_text("foo bar foo baz foo");
        session.move_to(1, false);
        assert!(session.select_next_occurrence());
        assert_eq!(session.selected_text(), "foo");
        assert_eq!(session.selection().range(), 0..3);
        assert!(session.select_next_occurrence());
        assert_eq!(session.selection().range(), 8..11);
        let ranges = session.occurrence_ranges();
        assert!(ranges.contains(&(0..3)));
        assert!(ranges.contains(&(8..11)));
        assert!(session.select_next_occurrence());
        assert_eq!(session.selection().range(), 16..19);
        assert_eq!(session.occurrence_ranges().len(), 3);
        assert!(!session.select_next_occurrence());
    }

    #[test]
    fn typing_replaces_every_ctrl_d_cursor() {
        let mut session = Session::from_text("foo bar foo");
        session.move_to(1, false);
        assert!(session.select_next_occurrence());
        assert!(session.select_next_occurrence());
        session.insert("bar");
        assert_eq!(session.buffer().as_text(), "bar bar bar");
        session.insert("!");
        assert_eq!(session.buffer().as_text(), "bar! bar bar!");
    }
}
