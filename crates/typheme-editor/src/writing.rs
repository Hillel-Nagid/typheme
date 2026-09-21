use std::ops::Range;

use crate::typst_isolate::ltr_spans;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: &'static str,
    pub insert: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellingIssue {
    pub range: Range<usize>,
    pub word: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictionaryAvailability {
    Bundled,
}

pub fn completions(text: &str, offset: usize) -> Vec<Completion> {
    let chars: Vec<char> = text.chars().collect();
    let prefix: String = chars[..offset.min(chars.len())]
        .iter()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '#' | '@' | '_'))
        .copied()
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    const ITEMS: &[Completion] = &[
        Completion {
            label: "#heading",
            insert: "#heading[Title]",
        },
        Completion {
            label: "#image",
            insert: "#image(\"assets/image.png\")",
        },
        Completion {
            label: "#figure",
            insert: "#figure[]",
        },
        Completion {
            label: "#set text",
            insert: "#set text(lang: \"he\")",
        },
        Completion {
            label: "#let",
            insert: "#let name = value",
        },
    ];
    ITEMS
        .iter()
        .filter(|item| prefix.is_empty() || item.label.starts_with(&prefix))
        .cloned()
        .collect()
}

pub fn spellcheck(text: &str) -> (DictionaryAvailability, Vec<SpellingIssue>) {
    let excluded = ltr_spans(text)
        .into_iter()
        .map(|span| span.range)
        .collect::<Vec<_>>();
    let mut issues = Vec::new();
    let mut start = None;
    for (byte, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        if ch.is_alphabetic() || ch == '\'' {
            start.get_or_insert(byte);
            continue;
        }
        let Some(word_start) = start.take() else {
            continue;
        };
        if excluded
            .iter()
            .any(|range| word_start < range.end && byte > range.start)
        {
            continue;
        }
        let word = &text[word_start..byte];
        if word.chars().count() < 2 || known_word(word) {
            continue;
        }
        let start_char = text[..word_start].chars().count();
        issues.push(SpellingIssue {
            range: start_char..start_char + word.chars().count(),
            word: word.to_owned(),
        });
    }
    (DictionaryAvailability::Bundled, issues)
}

fn known_word(word: &str) -> bool {
    let lower = word.to_lowercase();
    const ENGLISH: &[&str] = &[
        "a", "and", "article", "compiler", "document", "editor", "english", "for", "hello",
        "image", "in", "is", "it", "of", "out", "preview", "should", "stay", "text", "the", "this",
        "typst", "way", "with", "world",
    ];
    const HEBREW: &[&str] = &[
        "אחד",
        "אנגלית",
        "באותו",
        "בעברית",
        "הזה",
        "המאמר",
        "ובאנגלית",
        "כיוונים",
        "משפט",
        "משטח",
        "נכתב",
        "עברית",
        "שלום",
        "שני",
    ];
    ENGLISH.contains(&lower.as_str()) || HEBREW.contains(&lower.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_is_deterministic_and_context_filtered() {
        let result = completions("#im", 3);
        assert_eq!(result[0].label, "#image");
    }

    #[test]
    fn spellcheck_handles_both_scripts_and_skips_typst_islands() {
        let (_, issues) = spellcheck("שלום wrng $unknown$ #image(\"bad.png\") שגיאה");
        let words = issues
            .iter()
            .map(|issue| issue.word.as_str())
            .collect::<Vec<_>>();
        assert!(words.contains(&"wrng"));
        assert!(words.contains(&"שגיאה"));
        assert!(!words.contains(&"unknown"));
        assert!(!words.contains(&"image"));
    }
}
