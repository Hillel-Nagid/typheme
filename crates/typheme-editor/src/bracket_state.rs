//! Katvan's bracket-insertion states.
//!
//! Spans follow `StateSpansListener`: a span covers positions strictly after its
//! start through its end inclusive. Instant code names are implicitly closed, so
//! the caret just after one still counts as that state. Block-scoped states
//! (a code line, a heading, a line comment) close the same way at the end of
//! the line. Math, emphasis, and strong emphasis stay open across lines until
//! their closer, and a blank line ends emphasis.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Invalid,
    Content,
    ContentBlock,
    ContentHeading,
    ContentEmphasis,
    ContentStrong,
    ContentRaw,
    ContentRawBlock,
    Math,
    MathArguments,
    CodeLine,
    CodeBlock,
    CodeArguments,
    CodeVariable,
    CodeFunction,
    StringLiteral,
    CommentLine,
    CommentBlock,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub state: Kind,
    pub prev_state: Kind,
    pub prev_char: Option<char>,
    pub at_line_end: bool,
}

pub(crate) fn place_at(text: &str, caret: usize) -> Place {
    let lines = split_lines(text);
    let (line_index, column, at_line_end) = column_at(&lines, caret);
    let mut carried = Vec::new();
    let mut spans = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let parsed = parse_line(line, &carried);
        if index == line_index {
            spans = parsed.spans;
            break;
        }
        carried = parsed.open;
    }
    let prev_span = column.checked_sub(1).and_then(|col| span_at(&spans, col));
    let mut state = Kind::Invalid;
    let prev_state = prev_span.map(|span| span.kind).unwrap_or(Kind::Invalid);
    if let Some(span) = prev_span
        && span.implicit
    {
        state = span.kind;
    }
    if state == Kind::Invalid {
        state = span_at(&spans, column)
            .map(|span| span.kind)
            .unwrap_or(Kind::Content);
    }
    let prev_char = column
        .checked_sub(1)
        .and_then(|col| lines.get(line_index).and_then(|line| line.get(col)))
        .copied();
    Place {
        state,
        prev_state,
        prev_char,
        at_line_end,
    }
}

pub(crate) fn is_content(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Content
            | Kind::ContentBlock
            | Kind::ContentHeading
            | Kind::ContentEmphasis
            | Kind::ContentStrong
    )
}

pub(crate) fn is_code(kind: Kind) -> bool {
    matches!(kind, Kind::CodeLine | Kind::CodeBlock | Kind::CodeArguments)
}

pub(crate) fn is_math(kind: Kind) -> bool {
    matches!(kind, Kind::Math | Kind::MathArguments)
}

pub(crate) fn is_function_call(kind: Kind) -> bool {
    matches!(kind, Kind::CodeVariable | Kind::CodeFunction)
}

pub(crate) fn is_raw(kind: Kind) -> bool {
    matches!(kind, Kind::ContentRaw | Kind::ContentRawBlock)
}

struct Span {
    kind: Kind,
    start: Option<usize>,
    end: Option<usize>,
    implicit: bool,
}

struct Open {
    kind: Kind,
    #[allow(dead_code)]
    start: Option<usize>,
}

struct Parsed {
    spans: Vec<Span>,
    open: Vec<Kind>,
}

fn split_lines(text: &str) -> Vec<Vec<char>> {
    let mut lines = vec![Vec::new()];
    for ch in text.chars() {
        if ch == '\n' {
            lines.push(Vec::new());
        } else if ch != '\r' {
            lines.last_mut().unwrap().push(ch);
        }
    }
    lines
}

fn column_at(lines: &[Vec<char>], caret: usize) -> (usize, usize, bool) {
    let mut seen = 0usize;
    for (index, line) in lines.iter().enumerate() {
        let end = seen + line.len();
        if caret <= end {
            return (index, caret - seen, caret == end);
        }
        seen = end + 1;
    }
    let last = lines.len().saturating_sub(1);
    (
        last,
        lines.get(last).map(|line| line.len()).unwrap_or(0),
        true,
    )
}

fn span_at(spans: &[Span], pos: usize) -> Option<&Span> {
    spans.iter().rev().find(|span| {
        span.start.is_none_or(|start| start < pos) && span.end.is_none_or(|end| end >= pos)
    })
}

fn parse_line(chars: &[char], carried: &[Kind]) -> Parsed {
    let mut spans: Vec<Span> = carried
        .iter()
        .copied()
        .map(|kind| Span {
            kind,
            start: None,
            end: None,
            implicit: false,
        })
        .collect();
    let mut stack: Vec<Open> = carried
        .iter()
        .copied()
        .map(|kind| Open { kind, start: None })
        .collect();
    if is_blank(chars) {
        while matches!(
            stack.last().map(|open| open.kind),
            Some(Kind::ContentEmphasis | Kind::ContentStrong | Kind::ContentHeading)
        ) {
            let kind = stack.pop().unwrap().kind;
            if let Some(span) = spans
                .iter_mut()
                .rev()
                .find(|span| span.kind == kind && span.end.is_none())
            {
                span.start = Some(1);
                span.end = Some(0);
            }
        }
    }
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 1;
            if i < chars.len() {
                i = skip_escape(chars, i);
            }
            continue;
        }
        let top = stack.last().map(|open| open.kind).unwrap_or(Kind::Content);
        if step(chars, &mut i, top, &mut stack, &mut spans) {
            continue;
        }
        i += 1;
    }
    let end = chars.len().saturating_sub(1);
    while stack.last().is_some_and(|open| is_block_scoped(open.kind)) {
        let open = stack.pop().unwrap();
        close_span(&mut spans, open.kind, end, true);
    }
    Parsed {
        spans,
        open: stack.into_iter().map(|open| open.kind).collect(),
    }
}

fn step(
    chars: &[char],
    i: &mut usize,
    top: Kind,
    stack: &mut Vec<Open>,
    spans: &mut Vec<Span>,
) -> bool {
    if is_content(top) {
        if starts_with(chars, *i, "//") {
            push(stack, spans, Kind::CommentLine, *i);
            *i = chars.len();
            return true;
        }
        if starts_with(chars, *i, "/*") {
            push(stack, spans, Kind::CommentBlock, *i);
            *i += 2;
            return true;
        }
        if chars[*i] == '#' && handle_code_start(chars, i, stack, spans) {
            return true;
        }
        if top == Kind::ContentBlock && chars[*i] == ']' {
            pop(stack, spans, *i, false);
            *i += 1;
            return true;
        }
        if chars[*i] == '$' {
            push(stack, spans, Kind::Math, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '_' {
            toggle(stack, spans, Kind::ContentEmphasis, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '*' {
            toggle(stack, spans, Kind::ContentStrong, *i);
            *i += 1;
            return true;
        }
        if starts_with(chars, *i, "```") {
            push(stack, spans, Kind::ContentRawBlock, *i);
            *i += 3;
            return true;
        }
        if chars[*i] == '`' {
            push(stack, spans, Kind::ContentRaw, *i);
            *i += 1;
            return true;
        }
        if *i == 0 && heading_marker(chars) {
            push(stack, spans, Kind::ContentHeading, 0);
            let mut next = 0;
            while next < chars.len() && chars[next] == '=' {
                next += 1;
            }
            if next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            *i = next;
            return true;
        }
        return false;
    }
    if top == Kind::ContentRawBlock && starts_with(chars, *i, "```") {
        pop(stack, spans, *i + 2, false);
        *i += 3;
        return true;
    }
    if top == Kind::ContentRaw && chars[*i] == '`' {
        pop(stack, spans, *i, false);
        *i += 1;
        return true;
    }
    if top == Kind::CommentBlock && starts_with(chars, *i, "*/") {
        pop(stack, spans, *i + 1, false);
        *i += 2;
        return true;
    }
    if is_math(top) {
        if chars[*i] == '#' && handle_code_start(chars, i, stack, spans) {
            return true;
        }
        if top == Kind::MathArguments && chars[*i] == ')' {
            pop(stack, spans, *i, false);
            *i += 1;
            return true;
        }
        if chars[*i] == '$' {
            while stack
                .last()
                .is_some_and(|open| open.kind == Kind::MathArguments)
            {
                pop(stack, spans, *i, false);
            }
            if stack.last().is_some_and(|open| open.kind == Kind::Math) {
                pop(stack, spans, *i, false);
            }
            *i += 1;
            return true;
        }
        if chars[*i] == '"' {
            push(stack, spans, Kind::StringLiteral, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '(' {
            push(stack, spans, Kind::MathArguments, *i);
            *i += 1;
            return true;
        }
        return false;
    }
    if is_code(top) {
        if starts_with(chars, *i, "//") {
            push(stack, spans, Kind::CommentLine, *i);
            *i = chars.len();
            return true;
        }
        if top == Kind::CodeBlock && chars[*i] == '}' {
            pop(stack, spans, *i, false);
            *i += 1;
            return true;
        }
        if top != Kind::CodeBlock && chars[*i] == ';' {
            pop(stack, spans, *i, false);
            *i += 1;
            return true;
        }
        if top == Kind::CodeArguments && chars[*i] == ')' {
            pop(stack, spans, *i, false);
            *i += 1;
            if *i < chars.len() && chars[*i] == '[' {
                push(stack, spans, Kind::ContentBlock, *i);
                *i += 1;
            }
            return true;
        }
        if chars[*i] == '{' {
            push(stack, spans, Kind::CodeBlock, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '(' {
            push(stack, spans, Kind::CodeArguments, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '[' {
            push(stack, spans, Kind::ContentBlock, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '"' {
            push(stack, spans, Kind::StringLiteral, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '$' {
            push(stack, spans, Kind::Math, *i);
            *i += 1;
            return true;
        }
        if chars[*i] == '`' {
            push(stack, spans, Kind::ContentRaw, *i);
            *i += 1;
            return true;
        }
        return false;
    }
    if top == Kind::StringLiteral && chars[*i] == '"' {
        pop(stack, spans, *i, false);
        *i += 1;
        return true;
    }
    false
}

fn handle_code_start(
    chars: &[char],
    i: &mut usize,
    stack: &mut Vec<Open>,
    spans: &mut Vec<Span>,
) -> bool {
    let start = *i;
    let after_hash = start + 1;
    if after_hash >= chars.len() {
        return false;
    }
    if let Some(word) = word_range(chars, after_hash) {
        let text: String = chars[word.clone()].iter().collect();
        if is_keyword(&text) {
            push(stack, spans, Kind::CodeLine, start);
            *i = word.end;
            return true;
        }
        let next = word.end;
        if next < chars.len() && (chars[next] == '(' || chars[next] == '[') {
            instant(spans, Kind::CodeFunction, start, word.end - 1);
            *i = next + 1;
            if chars[next] == '(' {
                push(stack, spans, Kind::CodeArguments, next);
            } else {
                push(stack, spans, Kind::ContentBlock, next);
            }
            return true;
        }
        instant(spans, Kind::CodeVariable, start, word.end - 1);
        *i = word.end;
        return true;
    }
    if chars[after_hash] == '{' {
        push(stack, spans, Kind::CodeBlock, after_hash);
        *i = after_hash + 1;
        return true;
    }
    if chars[after_hash] == '[' {
        push(stack, spans, Kind::ContentBlock, after_hash);
        *i = after_hash + 1;
        return true;
    }
    if chars[after_hash] == '(' {
        push(stack, spans, Kind::CodeArguments, after_hash);
        *i = after_hash + 1;
        return true;
    }
    false
}

fn heading_marker(chars: &[char]) -> bool {
    let mut i = 0;
    if chars.first() != Some(&'=') {
        return false;
    }
    while i < chars.len() && chars[i] == '=' {
        i += 1;
    }
    i < chars.len() && chars[i].is_whitespace()
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "and"
            | "as"
            | "auto"
            | "break"
            | "context"
            | "else"
            | "false"
            | "for"
            | "if"
            | "import"
            | "in"
            | "include"
            | "let"
            | "none"
            | "not"
            | "or"
            | "return"
            | "set"
            | "show"
            | "true"
            | "while"
    )
}

fn word_range(chars: &[char], start: usize) -> Option<Range<usize>> {
    let ch = *chars.get(start)?;
    if !ch.is_alphanumeric() {
        return None;
    }
    let mut end = start + 1;
    while end < chars.len() {
        let ch = chars[end];
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            end += 1;
        } else {
            break;
        }
    }
    while end > start && chars[end - 1] == '_' {
        end -= 1;
    }
    (end > start).then_some(start..end)
}

fn skip_escape(chars: &[char], mut i: usize) -> usize {
    if chars.get(i) == Some(&'u') && chars.get(i + 1) == Some(&'{') {
        let mut hex = i + 2;
        while chars.get(hex).is_some_and(|ch| ch.is_ascii_hexdigit()) {
            hex += 1;
        }
        if chars.get(hex) == Some(&'}') {
            return hex + 1;
        }
    }
    i += 1;
    i
}

fn starts_with(chars: &[char], i: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, ch)| chars.get(i + offset) == Some(&ch))
}

fn is_blank(chars: &[char]) -> bool {
    chars.iter().all(|ch| ch.is_whitespace())
}

fn is_block_scoped(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::CommentLine | Kind::ContentHeading | Kind::CodeLine
    )
}

fn push(stack: &mut Vec<Open>, spans: &mut Vec<Span>, kind: Kind, start: usize) {
    stack.push(Open {
        kind,
        start: Some(start),
    });
    spans.push(Span {
        kind,
        start: Some(start),
        end: None,
        implicit: false,
    });
}

fn instant(spans: &mut Vec<Span>, kind: Kind, start: usize, end: usize) {
    spans.push(Span {
        kind,
        start: Some(start),
        end: Some(end),
        implicit: true,
    });
}

fn pop(stack: &mut Vec<Open>, spans: &mut [Span], end: usize, implicit: bool) {
    let Some(open) = stack.pop() else {
        return;
    };
    close_span(spans, open.kind, end, implicit);
}

fn toggle(stack: &mut Vec<Open>, spans: &mut Vec<Span>, kind: Kind, at: usize) {
    if stack.last().is_some_and(|open| open.kind == kind) {
        pop(stack, spans, at, false);
    } else {
        push(stack, spans, kind, at);
    }
}

fn close_span(spans: &mut [Span], kind: Kind, end: usize, implicit: bool) {
    if let Some(span) = spans
        .iter_mut()
        .rev()
        .find(|span| span.kind == kind && span.end.is_none())
    {
        span.end = Some(end);
        span.implicit = implicit;
    }
}
