//! Closing marks Katvan inserts.
//!
//! The opening set is Katvan's `OPENING_BRACKETS`: `( { [ $ " < * _`.
//! In content (the writing mode) `$ " < * _` close unless escaped, and
//! `( { [` close after `#`. A typed closer that is already the next character
//! is skipped, the same way Katvan steps over an auto-inserted mark.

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
    if let Some(selected) = selected.filter(|value| !value.is_empty()) {
        let close = closer(typed, None, false)?;
        return Some(PairAction::Insert {
            text: format!("{typed}{selected}{close}"),
            retreat: 1,
        });
    }
    let prev = caret
        .checked_sub(1)
        .and_then(|index| chars.get(index))
        .copied();
    let next = chars.get(caret).copied();
    // Katvan steps over a closer that is already the next character before it
    // considers inserting a new pair.
    if next == Some(typed) && is_closer(typed) {
        return Some(PairAction::Skip);
    }
    if next.is_some_and(|ch| ch.is_alphanumeric()) {
        return None;
    }
    let close = closer(typed, prev, false)?;
    Some(PairAction::Insert {
        text: format!("{typed}{close}"),
        retreat: 1,
    })
}

fn closer(open: char, prev: Option<char>, _in_code: bool) -> Option<char> {
    let escaped = prev == Some('\\');
    match open {
        '$' if !escaped => Some('$'),
        '"' if !escaped && !prev.is_some_and(is_hebrew) => Some('"'),
        '<' => Some('>'),
        '*' => Some('*'),
        '_' => Some('_'),
        '(' if prev == Some('#') => Some(')'),
        '{' if prev == Some('#') => Some('}'),
        '[' if prev == Some('#') => Some(']'),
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
}
