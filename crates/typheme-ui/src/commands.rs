//! Command palette catalog. Labels match the iced shell so muscle memory holds.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    ToggleDiagnostics,
    ToggleLineNumbers,
    New,
    Open,
    Save,
    SaveAs,
    Close,
    ExportPdf,
    Undo,
    Redo,
    Find,
    Replace,
    Preferences,
    TogglePreview,
    ToggleOutline,
    ToggleLabels,
    ToggleFocus,
    ZoomFit,
    ZoomIn,
    ZoomOut,
    ZoomActual,
    InsertSymbol,
    TypstDocs,
    About,
}

pub fn first_command(query: &str) -> Option<Command> {
    let query = query.to_lowercase();
    catalog().into_iter().find_map(|(label, command)| {
        (query.is_empty() || label.to_lowercase().contains(&query)).then_some(command)
    })
}

pub fn matching_commands(query: &str) -> Vec<(&'static str, Command)> {
    let query = query.to_lowercase();
    catalog()
        .into_iter()
        .filter(|(label, _)| query.is_empty() || label.to_lowercase().contains(&query))
        .collect()
}

fn catalog() -> Vec<(&'static str, Command)> {
    vec![
        ("Toggle Diagnostics", Command::ToggleDiagnostics),
        ("Toggle Line numbers", Command::ToggleLineNumbers),
        ("New", Command::New),
        ("Open", Command::Open),
        ("Save", Command::Save),
        ("Save As", Command::SaveAs),
        ("Close", Command::Close),
        ("Export PDF", Command::ExportPdf),
        ("Undo", Command::Undo),
        ("Redo", Command::Redo),
        ("Find", Command::Find),
        ("Replace", Command::Replace),
        ("Preferences", Command::Preferences),
        ("Preview", Command::TogglePreview),
        ("Outline", Command::ToggleOutline),
        ("Labels", Command::ToggleLabels),
        ("Focus mode", Command::ToggleFocus),
        ("Fit width", Command::ZoomFit),
        ("Zoom in", Command::ZoomIn),
        ("Zoom out", Command::ZoomOut),
        ("Actual size", Command::ZoomActual),
        ("Insert symbol", Command::InsertSymbol),
        ("Typst docs", Command::TypstDocs),
        ("About Typheme", Command::About),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_runs_the_first_command() {
        assert_eq!(first_command(""), Some(Command::ToggleDiagnostics));
    }

    #[test]
    fn query_matches_a_label() {
        assert_eq!(first_command("fit"), Some(Command::ZoomFit));
    }
}
