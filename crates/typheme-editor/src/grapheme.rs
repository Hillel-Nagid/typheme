use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

const WINDOW: usize = 32;

fn window(rope: &Rope, around: usize) -> (usize, String) {
    let start = around.saturating_sub(WINDOW);
    let end = (around + WINDOW).min(rope.len_chars());
    (start, rope.slice(start..end).to_string())
}

fn char_to_byte(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len())
}

fn byte_to_char(text: &str, byte_offset: usize) -> usize {
    text.get(..byte_offset)
        .map(|prefix| prefix.chars().count())
        .unwrap_or_else(|| text.chars().count())
}

pub fn next_offset(rope: &Rope, char_offset: usize) -> usize {
    let clamped = char_offset.min(rope.len_chars());
    if clamped >= rope.len_chars() {
        return rope.len_chars();
    }
    let (base, text) = window(rope, clamped);
    let local = clamped - base;
    let current_byte = char_to_byte(&text, local);
    for (byte_idx, _) in text.grapheme_indices(true) {
        if byte_idx > current_byte {
            return base + byte_to_char(&text, byte_idx);
        }
    }
    (base + text.chars().count()).min(rope.len_chars())
}

pub fn prev_offset(rope: &Rope, char_offset: usize) -> usize {
    let clamped = char_offset.min(rope.len_chars());
    if clamped == 0 {
        return 0;
    }
    let (base, text) = window(rope, clamped);
    let local = clamped - base;
    let current_byte = char_to_byte(&text, local);
    let mut prev = 0;
    for (byte_idx, _) in text.grapheme_indices(true) {
        if byte_idx >= current_byte {
            break;
        }
        prev = byte_idx;
    }
    base + byte_to_char(&text, prev)
}

pub fn at_offset(rope: &Rope, char_offset: usize) -> Option<String> {
    let clamped = char_offset.min(rope.len_chars());
    if clamped >= rope.len_chars() {
        return None;
    }
    let (base, text) = window(rope, clamped);
    let target_byte = char_to_byte(&text, clamped - base);
    text.grapheme_indices(true).find_map(|(idx, grapheme)| {
        let end = idx + grapheme.len();
        (target_byte >= idx && target_byte < end).then(|| grapheme.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_cluster_is_one_step() {
        let rope = Rope::from_str("a👩🏽‍💻b");
        let next = next_offset(&rope, 1);
        assert_eq!(at_offset(&rope, 1).as_deref(), Some("👩🏽‍💻"));
        assert_eq!(prev_offset(&rope, next), 1);
        assert_eq!(rope.char(next), 'b');
        assert_eq!(next_offset(&rope, next), rope.len_chars());
    }
}
