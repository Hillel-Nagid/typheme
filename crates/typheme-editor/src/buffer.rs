use std::ops::Range;

use ropey::Rope;

use crate::grapheme;

/// Logical document buffer. Offsets are ropey char indices, not visual columns.
#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
    dirty: bool,
}

impl Buffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            dirty: false,
        }
    }

    pub fn from_text(text: impl AsRef<str>) -> Self {
        Self {
            rope: Rope::from_str(text.as_ref()),
            dirty: false,
        }
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn as_text(&self) -> String {
        self.rope.to_string()
    }

    /// Cheap snapshot. The rope shares its chunks, so a key can hand the document
    /// to another thread without copying the text on the UI thread.
    pub fn clone_rope(&self) -> Rope {
        self.rope.clone()
    }

    pub fn find_all(&self, query: &str) -> Vec<Range<usize>> {
        crate::search::find_all(&self.rope, query, true)
    }

    pub fn find_all_case_insensitive(&self, query: &str) -> Vec<Range<usize>> {
        crate::search::find_all(&self.rope, query, false)
    }

    pub fn count_matches(&self, query: &str) -> usize {
        crate::search::count_matches(&self.rope, query, true)
    }

    pub fn find_next(&self, query: &str, from: usize) -> Option<Range<usize>> {
        crate::search::find_next(&self.rope, query, from, true)
    }

    pub fn find_prev(&self, query: &str, before: usize) -> Option<Range<usize>> {
        crate::search::find_prev(&self.rope, query, before, true)
    }

    /// Hits that overlap `range`, at most `limit`, without copying the document.
    pub fn find_in_range(
        &self,
        query: &str,
        range: Range<usize>,
        limit: usize,
    ) -> Vec<Range<usize>> {
        crate::search::find_in_range(&self.rope, query, range, limit, true)
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let range = self.clamp_range(range);
        if range.start >= range.end {
            return String::new();
        }
        self.rope.slice(range).to_string()
    }

    pub fn char_at(&self, offset: usize) -> Option<char> {
        let offset = self.clamp(offset);
        (offset < self.rope.len_chars()).then(|| self.rope.char(offset))
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        if line >= self.rope.len_lines() {
            return None;
        }
        let start = self.rope.line_to_char(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(line + 1)
        } else {
            self.rope.len_chars()
        };
        Some(start..end)
    }

    pub fn offset_to_line_col(&self, offset: usize) -> (usize, usize) {
        let offset = self.clamp(offset);
        let line = self.rope.char_to_line(offset);
        let start = self.rope.line_to_char(line);
        (line, offset - start)
    }

    pub fn line_col_to_offset(&self, line: usize, col: usize) -> usize {
        let Some(range) = self.line_range(line) else {
            return self.rope.len_chars();
        };
        (range.start + col).min(range.end)
    }

    pub fn insert(&mut self, offset: usize, text: &str) {
        self.rope.insert(self.clamp(offset), text);
        self.dirty = true;
    }

    pub fn delete(&mut self, range: Range<usize>) {
        let range = self.clamp_range(range);
        if range.start < range.end {
            self.rope.remove(range);
            self.dirty = true;
        }
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.clamp(range.start);
        self.delete(range);
        self.insert(start, text);
    }

    pub fn next_grapheme(&self, offset: usize) -> usize {
        grapheme::next_offset(&self.rope, offset)
    }

    pub fn prev_grapheme(&self, offset: usize) -> usize {
        grapheme::prev_offset(&self.rope, offset)
    }

    pub fn grapheme_at(&self, offset: usize) -> Option<String> {
        grapheme::at_offset(&self.rope, offset)
    }

    fn clamp(&self, offset: usize) -> usize {
        offset.min(self.rope.len_chars())
    }

    fn clamp_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.clamp(range.start);
        let end = self.clamp(range.end).max(start);
        start..end
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hebrew_insert_uses_char_offsets() {
        let mut buffer = Buffer::from_text("שלום");
        assert_eq!(buffer.len_chars(), 4);
        buffer.insert(2, "־");
        assert_eq!(buffer.as_text(), "של־ום");
        assert_eq!(buffer.slice(2..3), "־");
    }

    #[test]
    fn delete_mixed_script_range() {
        let mut buffer = Buffer::from_text("abשלוםcd");
        buffer.delete(2..6);
        assert_eq!(buffer.as_text(), "abcd");
        assert!(buffer.is_dirty());
    }

    #[test]
    fn line_col_roundtrip() {
        let buffer = Buffer::from_text("ab\ncd\n");
        let offset = buffer.line_col_to_offset(1, 1);
        assert_eq!(buffer.offset_to_line_col(offset), (1, 1));
    }
}
