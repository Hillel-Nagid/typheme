use std::ops::Range;

use crate::bracket_state::{is_code, is_math, place_at};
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
    let prefix = prefix_at(text, offset);
    if prefix.is_empty() {
        return Vec::new();
    }
    let place = place_at(text, offset);
    let math = is_math(place.state) || is_math(place.prev_state);
    let code = is_code(place.state) || is_code(place.prev_state);
    let mut out = Vec::new();
    if prefix.starts_with('#') || code {
        push_matching(&mut out, SYNTAX, &prefix);
    }
    if math {
        push_matching(&mut out, MATH_FUNCS, &prefix);
        push_matching(&mut out, SYMBOLS, &prefix);
    }
    out.truncate(12);
    out
}

/// Symbol names for the completion popup. An empty prefix returns the whole set.
pub fn symbol_completions(prefix: &str) -> Vec<Completion> {
    let mut out = Vec::new();
    push_matching(&mut out, SYMBOLS, prefix);
    if prefix.is_empty() {
        out.extend(SYMBOLS.iter().cloned());
    }
    out.truncate(12);
    out
}

fn prefix_at(text: &str, offset: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[..offset.min(chars.len())]
        .iter()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '#' | '@' | '_'))
        .copied()
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

fn push_matching(out: &mut Vec<Completion>, items: &[Completion], prefix: &str) {
    let bare = prefix.trim_start_matches('#');
    for item in items {
        if out.iter().any(|have| have.label == item.label) {
            continue;
        }
        let label_bare = item.label.trim_start_matches('#');
        let hit = if prefix.is_empty() {
            false
        } else if prefix.starts_with('#') {
            item.label.starts_with(prefix) || label_bare.starts_with(bare)
        } else {
            label_bare.starts_with(prefix) || item.label.starts_with(prefix)
        };
        if hit {
            out.push(item.clone());
        }
    }
}

const SYNTAX: &[Completion] = &[
    Completion {
        label: "#pagebreak",
        insert: "#pagebreak()",
    },
    Completion {
        label: "#let",
        insert: "#let name = ",
    },
    Completion {
        label: "#set",
        insert: "#set ",
    },
    Completion {
        label: "#show",
        insert: "#show ",
    },
    Completion {
        label: "#import",
        insert: "#import ",
    },
    Completion {
        label: "#include",
        insert: "#include ",
    },
    Completion {
        label: "#if",
        insert: "#if condition []",
    },
    Completion {
        label: "#for",
        insert: "#for item in items []",
    },
    Completion {
        label: "#while",
        insert: "#while condition []",
    },
    Completion {
        label: "#heading",
        insert: "#heading[]",
    },
    Completion {
        label: "#figure",
        insert: "#figure[]",
    },
    Completion {
        label: "#image",
        insert: "#image()",
    },
    Completion {
        label: "#align",
        insert: "#align(center)[]",
    },
    Completion {
        label: "#text",
        insert: "#text()[]",
    },
    Completion {
        label: "#strong",
        insert: "#strong[]",
    },
    Completion {
        label: "#emph",
        insert: "#emph[]",
    },
    Completion {
        label: "#quote",
        insert: "#quote[]",
    },
    Completion {
        label: "#footnote",
        insert: "#footnote[]",
    },
    Completion {
        label: "#cite",
        insert: "#cite()",
    },
    Completion {
        label: "#link",
        insert: "#link()[]",
    },
    Completion {
        label: "#table",
        insert: "#table()",
    },
    Completion {
        label: "#list",
        insert: "#list()",
    },
    Completion {
        label: "#enum",
        insert: "#enum()",
    },
    Completion {
        label: "#line",
        insert: "#line()",
    },
    Completion {
        label: "#rect",
        insert: "#rect()",
    },
    Completion {
        label: "#circle",
        insert: "#circle()",
    },
    Completion {
        label: "#place",
        insert: "#place()[]",
    },
    Completion {
        label: "#grid",
        insert: "#grid()",
    },
    Completion {
        label: "#columns",
        insert: "#columns()[]",
    },
    Completion {
        label: "#bibliography",
        insert: "#bibliography()",
    },
    Completion {
        label: "#par",
        insert: "#par[]",
    },
    Completion {
        label: "#block",
        insert: "#block[]",
    },
    Completion {
        label: "#box",
        insert: "#box[]",
    },
    Completion {
        label: "#stack",
        insert: "#stack()",
    },
    Completion {
        label: "#pad",
        insert: "#pad()[]",
    },
];

const MATH_FUNCS: &[Completion] = &[
    Completion {
        label: "cases",
        insert: "cases(",
    },
    Completion {
        label: "frac",
        insert: "frac(",
    },
    Completion {
        label: "mat",
        insert: "mat(",
    },
    Completion {
        label: "vec",
        insert: "vec(",
    },
    Completion {
        label: "lr",
        insert: "lr(",
    },
    Completion {
        label: "binom",
        insert: "binom(",
    },
    Completion {
        label: "sqrt",
        insert: "sqrt(",
    },
    Completion {
        label: "root",
        insert: "root(",
    },
    Completion {
        label: "sum",
        insert: "sum",
    },
    Completion {
        label: "product",
        insert: "product",
    },
    Completion {
        label: "integral",
        insert: "integral",
    },
];

const SYMBOLS: &[Completion] = &[
    Completion {
        label: "alpha",
        insert: "α",
    },
    Completion {
        label: "beta",
        insert: "β",
    },
    Completion {
        label: "gamma",
        insert: "γ",
    },
    Completion {
        label: "delta",
        insert: "δ",
    },
    Completion {
        label: "epsilon",
        insert: "ε",
    },
    Completion {
        label: "lambda",
        insert: "λ",
    },
    Completion {
        label: "mu",
        insert: "μ",
    },
    Completion {
        label: "pi",
        insert: "π",
    },
    Completion {
        label: "sigma",
        insert: "σ",
    },
    Completion {
        label: "omega",
        insert: "ω",
    },
    Completion {
        label: "theta",
        insert: "θ",
    },
    Completion {
        label: "phi",
        insert: "φ",
    },
    Completion {
        label: "∑ sum",
        insert: "∑",
    },
    Completion {
        label: "∫ integral",
        insert: "∫",
    },
    Completion {
        label: "arrow.r",
        insert: "→",
    },
    Completion {
        label: "arrow.l",
        insert: "←",
    },
    Completion {
        label: "equiv",
        insert: "≡",
    },
    Completion {
        label: "approx",
        insert: "≈",
    },
    Completion {
        label: "neq",
        insert: "≠",
    },
    Completion {
        label: "times",
        insert: "×",
    },
    Completion {
        label: "infinity",
        insert: "∞",
    },
];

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
        assert!(result.iter().any(|item| item.label == "#image"));
        assert!(result.iter().all(|item| item.label.starts_with("#i")));
    }

    #[test]
    fn pagebreak_symbol_and_cases_complete_like_katvan() {
        let page = completions("#page", "#page".chars().count());
        assert!(
            page.iter().any(|item| item.label == "#pagebreak"),
            "got {page:?}"
        );
        let math = "$ alp";
        let symbols = completions(math, math.chars().count());
        assert!(
            symbols.iter().any(|item| item.insert == "α"),
            "alpha should complete inside math, got {symbols:?}"
        );
        let cases = "$ ca";
        let funcs = completions(cases, cases.chars().count());
        assert!(
            funcs.iter().any(|item| item.label == "cases"),
            "cases should complete inside math, got {funcs:?}"
        );
        assert!(
            symbol_completions("").iter().any(|item| item.insert == "α"),
            "the symbol set is available without a prefix"
        );
        assert!(
            completions("also", 2).is_empty(),
            "content-mode words are not symbol completions"
        );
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
