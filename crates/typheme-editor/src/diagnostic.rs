use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range<usize>,
    pub severity: DiagnosticSeverity,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDiagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub line: usize,
    pub offset: usize,
}

/// Errors first, then warnings, keeping source order inside each severity.
pub fn list_diagnostics(text: &str, diagnostics: &[Diagnostic]) -> Vec<ListedDiagnostic> {
    let mut line_starts = vec![0usize];
    for (index, ch) in text.chars().enumerate() {
        if ch == '\n' {
            line_starts.push(index + 1);
        }
    }
    let line_of = |offset: usize| -> usize {
        match line_starts.binary_search(&offset) {
            Ok(index) => index + 1,
            Err(index) => index.max(1),
        }
    };
    let mut listed: Vec<ListedDiagnostic> = diagnostics
        .iter()
        .map(|diagnostic| ListedDiagnostic {
            severity: diagnostic.severity,
            message: diagnostic.message.clone(),
            line: line_of(diagnostic.range.start),
            offset: diagnostic.range.start,
        })
        .collect();
    listed.sort_by(|a, b| {
        severity_rank(a.severity)
            .cmp(&severity_rank(b.severity))
            .then(a.offset.cmp(&b.offset))
    });
    listed
}

fn severity_rank(severity: DiagnosticSeverity) -> u8 {
    match severity {
        DiagnosticSeverity::Error => 0,
        DiagnosticSeverity::Warning => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_sort_errors_first_and_keep_source_order() {
        let text = "one\ntwo\nthree\n";
        let listed = list_diagnostics(
            text,
            &[
                Diagnostic {
                    range: 4..7,
                    severity: DiagnosticSeverity::Warning,
                    message: "second warning".into(),
                },
                Diagnostic {
                    range: 8..13,
                    severity: DiagnosticSeverity::Error,
                    message: "later error".into(),
                },
                Diagnostic {
                    range: 0..3,
                    severity: DiagnosticSeverity::Warning,
                    message: "first warning".into(),
                },
                Diagnostic {
                    range: 4..5,
                    severity: DiagnosticSeverity::Error,
                    message: "early error".into(),
                },
            ],
        );
        let messages: Vec<_> = listed.iter().map(|row| row.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "early error",
                "later error",
                "first warning",
                "second warning"
            ]
        );
        assert_eq!(listed[0].line, 2);
        assert_eq!(listed[2].line, 1);
        assert_eq!(listed[3].line, 2);
    }
}
