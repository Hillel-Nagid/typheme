//! Wrap Typst LTR islands so Unicode BiDi cannot split their delimiters.
//!
//! `$x<2$` in a Hebrew paragraph otherwise paints as `x<2$$` because `$` and
//! `<` are neutrals. Same class of bug hits raw `` `code` ``, `#calls`, labels,
//! and `//` comments.

use std::ops::Range;

pub const LRI: char = '\u{2066}';
pub const PDI: char = '\u{2069}';

pub fn is_bidi_isolate(ch: char) -> bool {
    matches!(ch, '\u{2066}' | '\u{2067}' | '\u{2068}' | '\u{2069}')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolateKind {
    Math,
    Raw,
    Hash,
    Label,
    Ref,
    Comment,
    Url,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolateSpan {
    pub range: Range<usize>,
    pub kind: IsolateKind,
}

/// Byte ranges that must stay LTR, never crossing a newline.
pub fn ltr_spans(text: &str) -> Vec<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if let Some(span) = scan_at(text, i) {
            i = span.range.end.max(i + 1);
            spans.extend(split_span_on_newlines(text, span));
            continue;
        }
        i += next_char_len(bytes, i);
    }
    spans
}

/// Open multiline construct at the start of a logical line.
///
/// Isolates never contain a newline, but a block comment, raw fence, or math
/// dollar can, so a continuation line still needs to know it is inside one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    None,
    BlockComment,
    Raw(u8),
    /// An opening `$` on an earlier line has not been closed yet.
    Math,
}

impl Carry {
    pub(crate) fn to_byte(self) -> u8 {
        match self {
            Self::None => 0,
            Self::BlockComment => 1,
            // 255 is reserved for math. Raw fences are a handful of backticks.
            Self::Raw(ticks) => ticks.saturating_add(2).min(254),
            Self::Math => 255,
        }
    }

    pub(crate) fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::None,
            1 => Self::BlockComment,
            255 => Self::Math,
            ticks => Self::Raw(ticks.saturating_sub(2)),
        }
    }
}

/// Isolate one logical line. `incoming` is the carry from the previous line.
///
/// Lines with no open span and no Typst trigger bytes borrow `line` unchanged.
pub fn isolate_line<'a>(line: &'a str, incoming: Carry) -> (std::borrow::Cow<'a, str>, Carry) {
    use std::borrow::Cow;
    if incoming == Carry::None && !line_needs_scan(line) {
        return (Cow::Borrowed(line), Carry::None);
    }
    let mut out = String::new();
    let mut rest = line;
    let mut carry = incoming;
    loop {
        match carry {
            Carry::None => {
                let next = outgoing_carry(rest);
                let isolated = with_ltr_isolates(rest);
                if out.is_empty() {
                    if isolated == rest {
                        return (Cow::Borrowed(line), next);
                    }
                    return (Cow::Owned(isolated), next);
                }
                out.push_str(&isolated);
                return (Cow::Owned(out), next);
            }
            Carry::BlockComment if rest.is_empty() => {
                return finish_carry(line, out, Carry::BlockComment);
            }
            Carry::Raw(_) if rest.is_empty() => {
                return finish_carry(line, out, carry);
            }
            Carry::BlockComment => {
                if let Some(rel) = rest.find("*/") {
                    let end = rel + 2;
                    push_wrapped(&mut out, &rest[..end]);
                    rest = &rest[end..];
                    carry = Carry::None;
                } else {
                    push_wrapped(&mut out, rest);
                    return (Cow::Owned(out), Carry::BlockComment);
                }
            }
            Carry::Raw(ticks) => {
                let ticks = ticks.max(1) as usize;
                let needle = "`".repeat(ticks);
                if let Some(rel) = rest.find(&needle) {
                    let end = rel + ticks;
                    push_wrapped(&mut out, &rest[..end]);
                    rest = &rest[end..];
                    carry = Carry::None;
                } else {
                    push_wrapped(&mut out, rest);
                    return (Cow::Owned(out), Carry::Raw(ticks as u8));
                }
            }
            Carry::Math if rest.is_empty() => {
                return finish_carry(line, out, Carry::Math);
            }
            Carry::Math => {
                if let Some(rel) = unescaped_dollar(rest) {
                    let end = rel + 1;
                    push_wrapped(&mut out, &rest[..end]);
                    rest = &rest[end..];
                    carry = Carry::None;
                } else {
                    push_wrapped(&mut out, rest);
                    return (Cow::Owned(out), Carry::Math);
                }
            }
        }
    }
}

/// Carry at the end of `line` without building the isolated string.
pub(crate) fn carry_after(line: &str, incoming: Carry) -> Carry {
    match incoming {
        Carry::None if !line_needs_scan(line) => Carry::None,
        Carry::None => outgoing_carry(line),
        Carry::BlockComment => match line.find("*/") {
            Some(rel) => outgoing_carry(&line[rel + 2..]),
            None => Carry::BlockComment,
        },
        Carry::Raw(ticks) => {
            let ticks = ticks.max(1) as usize;
            let needle = "`".repeat(ticks);
            match line.find(&needle) {
                Some(rel) => outgoing_carry(&line[rel + ticks..]),
                None => Carry::Raw(ticks as u8),
            }
        }
        Carry::Math => match unescaped_dollar(line) {
            Some(rel) => outgoing_carry(&line[rel + 1..]),
            None => Carry::Math,
        },
    }
}

fn finish_carry<'a>(
    line: &'a str,
    out: String,
    carry: Carry,
) -> (std::borrow::Cow<'a, str>, Carry) {
    use std::borrow::Cow;
    if out.is_empty() {
        (Cow::Borrowed(line), carry)
    } else {
        (Cow::Owned(out), carry)
    }
}

fn push_wrapped(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push(LRI);
    out.push_str(text);
    out.push(PDI);
}

fn line_needs_scan(line: &str) -> bool {
    line.bytes().any(|b| {
        matches!(
            b,
            b'$' | b'`' | b'#' | b'<' | b'@' | b'/' | b'h' | b'w' | b'\\'
        )
    })
}

fn outgoing_carry(line: &str) -> Carry {
    let Some(last) = ltr_spans(line).into_iter().last() else {
        return Carry::None;
    };
    if last.range.end != line.len() {
        return Carry::None;
    }
    match last.kind {
        IsolateKind::Comment => {
            let body = &line[last.range.start..];
            if body.starts_with("/*") && !body.contains("*/") {
                Carry::BlockComment
            } else {
                Carry::None
            }
        }
        IsolateKind::Raw => {
            let body = &line[last.range.start..];
            let ticks = body.bytes().take_while(|byte| *byte == b'`').count();
            if ticks == 0 {
                return Carry::None;
            }
            let rest = &body[ticks..];
            if rest.contains(&"`".repeat(ticks)) {
                Carry::None
            } else {
                Carry::Raw(ticks as u8)
            }
        }
        IsolateKind::Math if unclosed_math(&line[last.range.clone()]) => Carry::Math,
        _ => Carry::None,
    }
}

fn unescaped_dollar(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' {
            return Some(i);
        }
        i += next_char_len(bytes, i);
    }
    None
}

/// True when `$` delimiters in `body` leave math open (an odd count).
fn unclosed_math(body: &str) -> bool {
    let bytes = body.as_bytes();
    let mut count = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' {
            count += 1;
        }
        i += next_char_len(bytes, i);
    }
    count % 2 == 1
}

/// Insert LRI/PDI around each island. Isolates stay inside one line.
pub fn with_ltr_isolates(text: &str) -> String {
    let spans = ltr_spans(text);
    let mut out = String::with_capacity(text.len() + spans.len() * LRI.len_utf8() * 2);
    let mut last = 0;
    for span in spans {
        let start = floor_char_boundary(text, span.range.start);
        let end = floor_char_boundary(text, span.range.end.min(text.len()));
        if start < last || end <= start {
            continue;
        }
        out.push_str(&text[last..start]);
        out.push(LRI);
        out.push_str(&text[start..end]);
        out.push(PDI);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

fn split_span_on_newlines(text: &str, span: IsolateSpan) -> Vec<IsolateSpan> {
    let IsolateSpan { range, kind } = span;
    let end = floor_char_boundary(text, range.end.min(text.len()));
    let start = ceil_char_boundary(text, range.start.min(end));
    if start >= end {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut span_start = start;
    let mut idx = start;
    while idx < end {
        let Some(ch) = text.get(idx..).and_then(|s| s.chars().next()) else {
            break;
        };
        let len = ch.len_utf8();
        if ch == '\n' || ch == '\r' {
            if idx > span_start {
                out.push(IsolateSpan {
                    range: span_start..idx,
                    kind,
                });
            }
            span_start = idx + len;
        }
        idx += len;
    }
    if end > span_start {
        out.push(IsolateSpan {
            range: span_start..end,
            kind,
        });
    }
    out
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn scan_at(text: &str, i: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    match bytes[i] {
        b'$' => scan_math(text, i),
        b'`' => scan_raw(text, i),
        b'#' => scan_hash(text, i),
        b'<' => scan_label(text, i),
        b'@' => scan_ref(text, i),
        b'/' if bytes.get(i + 1) == Some(&b'/') => scan_line_comment(text, i),
        b'/' if bytes.get(i + 1) == Some(&b'*') => scan_block_comment(text, i),
        b'h' if text[i..].starts_with("http://") || text[i..].starts_with("https://") => {
            scan_url(text, i)
        }
        b'w' if text[i..].starts_with("www.") => scan_url(text, i),
        _ => None,
    }
}

fn scan_math(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' {
            return Some(IsolateSpan {
                range: start..i + 1,
                kind: IsolateKind::Math,
            });
        }
        i += next_char_len(bytes, i);
    }
    Some(IsolateSpan {
        range: start..i,
        kind: IsolateKind::Math,
    })
}

fn scan_raw(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut ticks = 0;
    let mut i = start;
    while i < bytes.len() && bytes[i] == b'`' {
        ticks += 1;
        i += 1;
    }
    if ticks == 0 {
        return None;
    }
    while i + ticks <= bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if starts_with_ticks(bytes, i, ticks) {
            return Some(IsolateSpan {
                range: start..i + ticks,
                kind: IsolateKind::Raw,
            });
        }
        i += next_char_len(bytes, i);
    }
    Some(IsolateSpan {
        range: start..text.len(),
        kind: IsolateKind::Raw,
    })
}

fn scan_hash(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() {
        return Some(IsolateSpan {
            range: start..i,
            kind: IsolateKind::Hash,
        });
    }
    if matches!(bytes[i], b'(' | b'[' | b'{') {
        let (open, close) = match bytes[i] {
            b'(' => (b'(', b')'),
            b'[' => (b'[', b']'),
            _ => (b'{', b'}'),
        };
        // A call that runs past the line still colors the `#` and the opener.
        // Dropping the whole span is what left `#pagebreak()` uncolored.
        if let Some(end) = scan_balanced(bytes, i, open, close) {
            i = attach_hash_suffix(bytes, end);
        } else {
            i += 1;
        }
    } else if is_ident_start(bytes[i]) {
        let ident_end = scan_ident(bytes, i);
        let keyword = &text[start + 1..ident_end];
        i = attach_hash_suffix(bytes, ident_end);
        if matches!(keyword, "set" | "show" | "let" | "import" | "include")
            && let Some(end) = scan_keyword_tail(bytes, ident_end)
        {
            i = i.max(end);
        }
    } else {
        return None;
    }
    Some(IsolateSpan {
        range: start..i,
        kind: IsolateKind::Hash,
    })
}

fn attach_hash_suffix(bytes: &[u8], mut i: usize) -> usize {
    loop {
        let next = skip_spaces(bytes, i);
        if next < bytes.len()
            && bytes[next] == b'.'
            && bytes.get(next + 1).is_some_and(|c| is_ident_start(*c))
        {
            i = scan_ident(bytes, next + 1);
            continue;
        }
        if next < bytes.len()
            && let Some(end) = match bytes[next] {
                b'(' => scan_balanced(bytes, next, b'(', b')'),
                b'[' => scan_balanced(bytes, next, b'[', b']'),
                b'{' => scan_balanced(bytes, next, b'{', b'}'),
                _ => None,
            }
        {
            i = end;
            continue;
        }
        break;
    }
    i
}

fn scan_keyword_tail(bytes: &[u8], after_kw: usize) -> Option<usize> {
    let i = skip_spaces(bytes, after_kw);
    if i >= bytes.len() || i == after_kw {
        return None;
    }
    let i = if bytes[i] == b'(' {
        scan_balanced(bytes, i, b'(', b')')?
    } else if is_ident_start(bytes[i]) {
        scan_ident(bytes, i)
    } else {
        return None;
    };
    Some(attach_hash_suffix(bytes, i))
}

fn starts_with_ticks(bytes: &[u8], i: usize, ticks: usize) -> bool {
    bytes[i..].len() >= ticks && bytes[i..i + ticks].iter().all(|&b| b == b'`')
}

fn scan_label(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() || !is_ident_start(bytes[i]) {
        return None;
    }
    i = scan_ident(bytes, i);
    if bytes.get(i) == Some(&b'>') {
        Some(IsolateSpan {
            range: start..i + 1,
            kind: IsolateKind::Label,
        })
    } else {
        None
    }
}

fn scan_ref(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() || !is_ident_start(bytes[i]) {
        return None;
    }
    i = scan_ident(bytes, i);
    let next = skip_spaces(bytes, i);
    if bytes.get(next) == Some(&b'[')
        && let Some(end) = scan_balanced(bytes, next, b'[', b']')
    {
        i = end;
    }
    Some(IsolateSpan {
        range: start..i,
        kind: IsolateKind::Ref,
    })
}

fn scan_line_comment(text: &str, start: usize) -> Option<IsolateSpan> {
    let end = text[start..]
        .find(['\n', '\r'])
        .map(|off| start + off)
        .unwrap_or(text.len());
    Some(IsolateSpan {
        range: start..end,
        kind: IsolateKind::Comment,
    })
}

fn scan_block_comment(text: &str, start: usize) -> Option<IsolateSpan> {
    let rest = &text[start + 2..];
    let end = rest
        .find("*/")
        .map(|off| start + 2 + off + 2)
        .unwrap_or(text.len());
    Some(IsolateSpan {
        range: start..end,
        kind: IsolateKind::Comment,
    })
}

fn scan_url(text: &str, start: usize) -> Option<IsolateSpan> {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    while i > start && matches!(bytes[i - 1], b'.' | b',' | b';' | b':' | b')' | b']') {
        i -= 1;
    }
    Some(IsolateSpan {
        range: start..i,
        kind: IsolateKind::Url,
    })
}

fn scan_ident(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && is_ident_cont(bytes[i]) {
        i += 1;
    }
    i
}

fn scan_balanced(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let mut depth = 0;
    let mut i = start;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' {
            return None;
        }
        if in_str {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

fn skip_spaces(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn next_char_len(bytes: &[u8], i: usize) -> usize {
    match bytes[i] {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(IsolateKind, &str)> {
        ltr_spans(text)
            .into_iter()
            .map(|s| (s.kind, &text[s.range]))
            .collect()
    }

    #[test]
    fn math_with_less_than_is_one_span() {
        let text = "התנאי $x<2$ נשאר";
        assert_eq!(kinds(text), [(IsolateKind::Math, "$x<2$")]);
    }

    #[test]
    fn escaped_dollar_is_not_math() {
        assert!(ltr_spans(r"מחיר \$5").is_empty());
    }

    #[test]
    fn raw_and_hash_and_label() {
        let text = "קוד `let x = 1` וגם #lorem(12) ואז <intro>";
        assert_eq!(
            kinds(text),
            [
                (IsolateKind::Raw, "`let x = 1`"),
                (IsolateKind::Hash, "#lorem(12)"),
                (IsolateKind::Label, "<intro>"),
            ]
        );
    }

    #[test]
    fn set_rule_is_one_hash_span() {
        let text = "#set text(lang: \"he\")";
        assert_eq!(kinds(text), [(IsolateKind::Hash, text)]);
    }

    #[test]
    fn block_raw_splits_per_line() {
        let text = "לפני ```typ\n#let x = 1\n``` אחרי";
        let got = kinds(text);
        assert_eq!(got[0], (IsolateKind::Raw, "```typ"));
        assert_eq!(got[1], (IsolateKind::Raw, "#let x = 1"));
        assert_eq!(got[2], (IsolateKind::Raw, "```"));
    }

    #[test]
    fn wraps_with_isolates() {
        let wrapped = with_ltr_isolates("ש $x<2$ ם");
        assert!(wrapped.contains(&format!("{LRI}$x<2${PDI}")));
        assert!(!wrapped.contains("x<2$$"));
    }

    fn stitch(text: &str) -> String {
        let mut out = String::new();
        let mut carry = Carry::None;
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let (isolated, next) = isolate_line(line, carry);
            assert_eq!(next, carry_after(line, carry));
            out.push_str(&isolated);
            carry = next;
        }
        out
    }

    #[test]
    fn per_line_isolates_match_the_full_document() {
        let sample = include_str!("../../../samples/bilingual-article.typ");
        assert_eq!(stitch(sample), with_ltr_isolates(sample));
        let comment = "לפני /* הערה\nשורה פנימית\nסוף */ אחרי $x$";
        assert_eq!(stitch(comment), with_ltr_isolates(comment));
        let raw = "לפני ```typ\n#let x = 1\n``` אחרי";
        assert_eq!(stitch(raw), with_ltr_isolates(raw));
        assert_eq!(stitch("plain\nline"), with_ltr_isolates("plain\nline"));
    }

    #[test]
    fn pagebreak_call_is_a_hash_span() {
        assert_eq!(kinds("#pagebreak()"), [(IsolateKind::Hash, "#pagebreak()")]);
    }

    #[test]
    fn math_and_cases_continue_past_a_newline() {
        let text = "$\ncases(\n$";
        let got = kinds(text);
        assert!(
            got.iter()
                .any(|(kind, body)| *kind == IsolateKind::Math && body.contains("cases")),
            "cases should stay in math across the newline, got {got:?}"
        );
        assert_eq!(carry_after("$", Carry::None), Carry::Math);
        assert_eq!(carry_after("cases(", Carry::Math), Carry::Math);
        assert_eq!(carry_after("$", Carry::Math), Carry::None);
    }

    #[test]
    fn split_span_tolerates_truncated_utf8_ranges() {
        // Mid-char indices must not panic when a corrupt range reaches the splitter.
        let text = "שלום";
        let span = IsolateSpan {
            range: 1..text.len(),
            kind: IsolateKind::Raw,
        };
        let _ = split_span_on_newlines(text, span);
        let _ = with_ltr_isolates("```\nשלום\n```");
    }
}
