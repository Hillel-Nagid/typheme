//! Literal search over a rope without copying the document.
//!
//! Chunks are scanned with `memchr`'s Two-Way finder. Only `needle.len() - 1`
//! bytes are carried across a chunk boundary, so a hit split between leaves is
//! still found and the document is never materialized.

use std::ops::Range;

use memchr::memmem::Finder;
use ropey::Rope;

pub fn find_all(rope: &Rope, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    let mut hits = Vec::new();
    scan(rope, query, case_sensitive, |range| {
        hits.push(range);
        true
    });
    hits
}

pub fn count_matches(rope: &Rope, query: &str, case_sensitive: bool) -> usize {
    let mut count = 0usize;
    scan(rope, query, case_sensitive, |_| {
        count += 1;
        true
    });
    count
}

pub fn find_next(
    rope: &Rope,
    query: &str,
    from: usize,
    case_sensitive: bool,
) -> Option<Range<usize>> {
    let mut found = None;
    scan(rope, query, case_sensitive, |range| {
        if range.start >= from {
            found = Some(range);
            return false;
        }
        true
    });
    found
}

pub fn find_prev(
    rope: &Rope,
    query: &str,
    before: usize,
    case_sensitive: bool,
) -> Option<Range<usize>> {
    let mut found = None;
    scan(rope, query, case_sensitive, |range| {
        if range.start >= before {
            return false;
        }
        found = Some(range);
        true
    });
    found
}

pub fn find_in_range(
    rope: &Rope,
    query: &str,
    span: Range<usize>,
    limit: usize,
    case_sensitive: bool,
) -> Vec<Range<usize>> {
    if limit == 0 || span.start >= span.end {
        return Vec::new();
    }
    let mut hits = Vec::new();
    scan(rope, query, case_sensitive, |range| {
        if range.end <= span.start {
            return true;
        }
        if range.start >= span.end {
            return false;
        }
        hits.push(range);
        hits.len() < limit
    });
    hits
}

fn scan(
    rope: &Rope,
    query: &str,
    case_sensitive: bool,
    mut on_hit: impl FnMut(Range<usize>) -> bool,
) {
    if query.is_empty() || rope.len_chars() == 0 {
        return;
    }
    let needle_chars = query.chars().count();
    let needle_owned;
    let needle: &[u8] = if case_sensitive {
        query.as_bytes()
    } else {
        needle_owned = query
            .bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .collect::<Vec<_>>();
        needle_owned.as_slice()
    };
    let finder = Finder::new(needle);
    let mut pending = Vec::<u8>::new();
    let mut region = Vec::<u8>::new();
    let mut folded = Vec::<u8>::new();
    let mut char_base = 0usize;

    for chunk in rope.chunks() {
        let pending_len = pending.len();
        region.clear();
        region.extend_from_slice(&pending);
        region.extend_from_slice(chunk.as_bytes());
        let haystack: &[u8] = if case_sensitive {
            region.as_slice()
        } else {
            folded.clear();
            folded.extend(region.iter().copied().map(|byte| byte.to_ascii_lowercase()));
            folded.as_slice()
        };
        let region_str = std::str::from_utf8(&region).unwrap_or("");
        let mut byte_cursor = 0usize;
        let mut char_cursor = 0usize;
        let mut stop = false;
        for start_byte in finder.find_iter(haystack) {
            if start_byte + needle.len() <= pending_len {
                continue;
            }
            if start_byte > byte_cursor {
                char_cursor += region_str[byte_cursor..start_byte].chars().count();
                byte_cursor = start_byte;
            }
            let start = char_base + char_cursor;
            if !on_hit(start..start + needle_chars) {
                stop = true;
                break;
            }
        }
        if stop {
            return;
        }
        let keep = aligned_suffix_len(&region, needle.len().saturating_sub(1));
        let drop_bytes = region.len() - keep;
        char_base += region_str[..drop_bytes].chars().count();
        pending.clear();
        pending.extend_from_slice(&region[drop_bytes..]);
    }
}

/// Byte length of a char-aligned suffix no shorter than `max_bytes` when the
/// cut would land inside a UTF-8 sequence.
fn aligned_suffix_len(bytes: &[u8], max_bytes: usize) -> usize {
    if max_bytes == 0 || bytes.is_empty() {
        return 0;
    }
    let mut start = bytes.len().saturating_sub(max_bytes);
    while start > 0 && bytes[start] & 0b1100_0000 == 0b1000_0000 {
        start -= 1;
    }
    bytes.len() - start
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    #[test]
    fn hebrew_matches_are_character_offsets() {
        let buffer = Buffer::from_text("שלום hello שלום");
        assert_eq!(buffer.find_all("שלום"), vec![0..4, 11..15]);
        assert_eq!(buffer.count_matches("שלום"), 2);
        assert_eq!(buffer.find_next("שלום", 1), Some(11..15));
        assert_eq!(buffer.find_prev("שלום", 11), Some(0..4));
        assert_eq!(
            buffer.find_in_range("שלום", 5..11, 8),
            Vec::<std::ops::Range<usize>>::new()
        );
        assert_eq!(buffer.find_in_range("hello", 0..20, 1), vec![5..10]);
    }

    #[test]
    fn needle_split_across_rope_chunks_is_found() {
        let needle = "Qw".repeat(ropey::MAX_BYTES / 2 + 16);
        let filler = "x".repeat(ropey::MAX_BYTES);
        let start = filler.len() / 2;
        let mut rope = Rope::from_str(&filler);
        rope.insert(start, &needle);
        assert!(
            rope.chunks().count() >= 2,
            "fixture should span more than one rope leaf"
        );
        assert!(
            rope.chunks().all(|chunk| !chunk.contains(needle.as_str())),
            "needle should not sit inside a single chunk"
        );
        assert_eq!(
            find_all(&rope, &needle, true),
            vec![start..start + needle.chars().count()]
        );
    }

    #[test]
    fn ascii_case_fold_does_not_fold_hebrew() {
        let buffer = Buffer::from_text("Hello HELLO שלום");
        assert_eq!(buffer.find_all_case_insensitive("hello").len(), 2);
        assert!(buffer.find_all_case_insensitive("שלום").len() == 1);
        assert!(buffer.find_all("hello").is_empty());
    }

    #[test]
    fn searching_a_megabyte_stays_within_a_generous_bound() {
        let text = "abc def ghi ".repeat(80_000);
        let buffer = Buffer::from_text(&text);
        let started = std::time::Instant::now();
        let hits = buffer.find_all("def");
        assert_eq!(hits.len(), 80_000);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1500),
            "search took {:?}",
            started.elapsed()
        );
        assert_eq!(buffer.count_matches("def"), 80_000);
    }
}
