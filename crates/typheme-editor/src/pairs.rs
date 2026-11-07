//! Closing marks Katvan inserts.
//!
//! The opening set is Katvan's `OPENING_BRACKETS`: `( { [ $ " < * _`.
//! Whether a mark pairs depends on the code, math, and emphasis state at the
//! caret, using the same rules as `CodeModel::getMatchingCloseBracket`. A typed
//! closer that is already the next character is skipped.

use crate::bracket_state::{self, Kind, Place};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairAction {
    /// Replace the selection (or insert at the caret) with this text.
    /// The caret should then retreat `retreat` characters.
    Insert { text: String, retreat: usize },
    /// The closer is already there. Move the caret forward one character.
    Skip,
}

pub fn pair_action(
    text: &str,
    caret: usize,
    selected: Option<&str>,
    typed: char,
) -> Option<PairAction> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let next = chars.get(caret).copied();
    // Katvan steps over a closer that is already the next character before it
    // considers inserting a new pair.
    if selected.is_none() && next == Some(typed) && is_closer(typed) {
        return Some(PairAction::Skip);
    }
    let place = bracket_state::place_at(text, caret);
    let at_end = place.at_line_end;
    if selected.is_none() && !at_end && next.is_some_and(|ch| ch.is_alphanumeric()) {
        return None;
    }
    let close = matching_close(typed, place, selected.is_some())?;
    if let Some(selected) = selected.filter(|value| !value.is_empty()) {
        return Some(PairAction::Insert {
            text: format!("{typed}{selected}{close}"),
            retreat: 1,
        });
    }
    Some(PairAction::Insert {
        text: format!("{typed}{close}"),
        retreat: 1,
    })
}

fn matching_close(open: char, place: Place, selected: bool) -> Option<char> {
    let state = place.state;
    let prev = place.prev_char;
    let in_code = bracket_state::is_code(state);
    let in_math = bracket_state::is_math(state);
    let in_content = bracket_state::is_content(state);
    let function = bracket_state::is_function_call(state);
    let raw = bracket_state::is_raw(state);
    let escaped = prev == Some('\\');
    match open {
        '(' if in_code || function || in_math || (in_content && prev == Some('#')) => Some(')'),
        '{' if in_code || ((in_content || in_math) && prev == Some('#')) => Some('}'),
        '[' if in_code
            || function
            || ((in_content || in_math) && prev == Some('#'))
            || place.prev_state == Kind::CodeArguments
            || place.prev_state == Kind::ContentBlock =>
        {
            Some(']')
        }
        '$' if in_code || (in_content && !escaped) => Some('$'),
        '"' if in_code
            || in_math
            || ((in_content || raw) && !escaped && (selected || !prev.is_some_and(is_hebrew))) =>
        {
            Some('"')
        }
        '<' if in_content => Some('>'),
        '*' if in_content && state != Kind::ContentStrong => Some('*'),
        '_' if in_content && state != Kind::ContentEmphasis => Some('_'),
        _ => None,
    }
}

fn is_closer(ch: char) -> bool {
    matches!(ch, ')' | '}' | ']' | '$' | '"' | '>' | '*' | '_')
}

fn is_hebrew(ch: char) -> bool {
    ('\u{0590}'..='\u{05FF}').contains(&ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KATVAN: &str = "\
== English \\\\content
תוכן *מודגש* _כזה_ בעברית
#while 1 > 2
$\"AB\" = ln(1 + x)$
// a comment
`raw content`
#par $ x = #rect $
#text()";

    fn at(line: usize, column: usize) -> usize {
        let mut offset = 0usize;
        for (index, text) in KATVAN.split('\n').enumerate() {
            if index == line {
                return offset + column;
            }
            offset += text.chars().count() + 1;
        }
        panic!("line {line}");
    }

    fn closes(line: usize, column: usize, typed: char) -> bool {
        matches!(
            pair_action(KATVAN, at(line, column), None, typed),
            Some(PairAction::Insert { .. })
        )
    }

    #[test]
    fn dollar_inserts_its_closer() {
        let action = pair_action("hello ", 6, None, '$').expect("pair");
        assert_eq!(
            action,
            PairAction::Insert {
                text: "$$".into(),
                retreat: 1
            }
        );
    }

    #[test]
    fn a_typed_closer_steps_over_the_one_already_there() {
        assert_eq!(pair_action("$$", 1, None, '$'), Some(PairAction::Skip));
    }

    #[test]
    fn brackets_pair_after_a_hash() {
        assert!(matches!(
            pair_action("#", 1, None, '('),
            Some(PairAction::Insert { .. })
        ));
        assert!(pair_action("hello ", 6, None, '(').is_none());
    }

    #[test]
    fn katvan_opening_set_is_covered() {
        for open in ['$', '"', '<', '*', '_'] {
            assert!(pair_action("", 0, None, open).is_some(), "{open}");
        }
    }

    #[test]
    fn code_pairs_brackets_and_not_emphasis() {
        // Space after `#while`. Content-mode would not pair `(` or `{` here.
        assert!(closes(2, 6, '('), "code pairs (");
        assert!(closes(2, 6, '{'), "code pairs {{");
        assert!(closes(2, 6, '['), "code pairs [");
        assert!(closes(2, 6, '$'), "code pairs $");
        assert!(!closes(2, 6, '*'), "code does not pair *");
        assert!(!closes(2, 6, '_'), "code does not pair _");
        assert!(!closes(2, 6, '<'), "code does not pair <");
        assert!(!closes(2, 0, '('), "# itself is still content");
    }

    #[test]
    fn math_pairs_parens_and_quotes_but_not_dollars_or_emphasis() {
        // Space after the string in `$"AB" = ln(1 + x)$`.
        assert!(closes(3, 5, '('), "math pairs (");
        assert!(closes(3, 5, '"'), "math pairs quotes");
        assert!(!closes(3, 5, '$'), "math does not pair $");
        assert!(!closes(3, 5, '*'), "math does not pair *");
        assert!(!closes(3, 5, '_'), "math does not pair _");
        assert!(!closes(3, 5, '<'), "math does not pair <");
        assert!(!closes(3, 5, '{'), "math does not pair {{");
        assert!(!closes(3, 12, '{'), "math arguments do not pair {{");
        assert!(closes(3, 12, '('), "math arguments pair (");
    }

    #[test]
    fn a_string_inside_math_does_not_pair() {
        // The closing quote, whose next character is a space.
        assert!(!closes(3, 4, '"'), "string does not pair quotes");
        assert!(!closes(3, 4, '('), "string does not pair (");
    }

    #[test]
    fn emphasis_suppresses_only_its_own_marker() {
        // Closing `*` of `*מודגש*`, next character is a space.
        assert!(!closes(1, 11, '*'), "strong emphasis does not pair *");
        assert!(closes(1, 11, '_'), "strong emphasis still pairs _");
        // Closing `_` of `_כזה_`.
        assert!(!closes(1, 17, '_'), "emphasis does not pair _");
        assert!(closes(1, 17, '*'), "emphasis still pairs *");
        assert!(!closes(1, 3, '('), "hebrew prose does not pair (");
        assert!(!closes(1, 3, '"'), "a hebrew letter does not pair quotes");
    }

    #[test]
    fn a_selected_hebrew_letter_still_pairs_quotes() {
        let caret = at(1, 3);
        assert!(matches!(
            pair_action(KATVAN, caret, Some("ן"), '"'),
            Some(PairAction::Insert { .. })
        ));
    }

    #[test]
    fn comments_and_raw_blocks_follow_katvan() {
        assert!(!closes(4, 2, '"'), "a comment does not pair quotes");
        assert!(!closes(4, 2, '*'), "a comment does not pair *");
        assert!(!closes(4, 2, '$'), "a comment does not pair $");
        assert!(closes(5, 4, '"'), "raw pairs quotes");
        assert!(!closes(5, 4, '*'), "raw does not pair *");
        assert!(!closes(5, 4, '$'), "raw does not pair $");
        assert!(!closes(5, 4, '('), "raw does not pair (");
    }

    #[test]
    fn a_function_name_and_a_finished_call_pair_brackets() {
        // Space after `#par`: the name is an implicitly closed code state.
        assert!(closes(6, 4, '('), "#par pairs (");
        assert!(closes(6, 4, '['), "#par pairs [");
        assert!(!closes(6, 4, '{'), "#par does not pair {{");
        // Just after `#text()`.
        assert!(closes(7, 7, '['), "after #text() pairs [");
        assert!(!closes(7, 7, '('), "after #text() does not pair (");
        assert!(!closes(7, 7, '{'), "after #text() does not pair {{");
    }

    #[test]
    fn an_escaped_dollar_in_content_does_not_pair() {
        assert!(!closes(0, 12, '$'), "\\\\$ does not pair");
        assert!(closes(0, 10, '*'), "a heading still pairs *");
        assert!(!closes(0, 10, '('), "a heading does not pair (");
    }

    #[test]
    fn math_and_emphasis_continue_across_lines_until_they_close() {
        let math = "$ x\n+ y$\n";
        let second = math.find('\n').unwrap() + 1;
        assert!(
            matches!(
                pair_action(math, second, None, '('),
                Some(PairAction::Insert { .. })
            ),
            "the next line of math pairs ("
        );
        assert!(pair_action(math, second, None, '$').is_none());

        let strong = "*hello \nworld\n";
        let end_of_hello = strong.find('\n').unwrap();
        assert!(
            pair_action(strong, end_of_hello, None, '*').is_none(),
            "strong emphasis stays open onto the next line"
        );
        let world_end = strong.rfind('\n').unwrap();
        assert!(
            pair_action(strong, world_end, None, '*').is_none(),
            "the following line is still emphasis"
        );
        let broken = "*hello\n\nworld \n";
        let after = broken.rfind(' ').unwrap();
        assert!(
            matches!(
                pair_action(broken, after, None, '*'),
                Some(PairAction::Insert { .. })
            ),
            "a blank line ends emphasis"
        );
    }

    #[test]
    fn a_code_line_does_not_leak_into_the_next_line() {
        let text = "#while 1 > 2\nhello \n";
        let hello = text.find("hello").unwrap() + "hello".len();
        assert!(pair_action(text, hello, None, '(').is_none());
        assert!(matches!(
            pair_action(text, hello, None, '*'),
            Some(PairAction::Insert { .. })
        ));
    }
}
