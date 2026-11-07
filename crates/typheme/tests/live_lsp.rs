//! A real Typst binary, the real `typheme --lsp-bridge` process, and `LspClient`.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use typheme::lsp::LspClient;

fn typst_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TYPST") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join("typst")));
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".local/bin/typst"));
    }
    candidates.push(PathBuf::from("/usr/local/bin/typst"));
    candidates.into_iter().find(|path| path.is_file())
}

#[test]
fn live_typst_returns_a_diagnostic_through_lsp_client() {
    let Some(typst) = typst_binary() else {
        eprintln!("live LSP skipped: no typst binary on PATH, $TYPST, or ~/.local/bin/typst");
        return;
    };
    let bridge = PathBuf::from(env!("CARGO_BIN_EXE_typheme"));
    let mut client = LspClient::start_with(&bridge, &typst, "live").expect("start LspClient");
    let source = "#let x =\n";
    client.sync_document(source, 7).expect("didOpen");

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = None;
    while Instant::now() < deadline {
        if let Some((version, diagnostics)) = client.diagnostics(source)
            && !diagnostics.is_empty()
        {
            seen = Some((version, diagnostics));
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let (version, diagnostics) = seen.expect("typst compile should publish a diagnostic");
    assert_eq!(version, 7);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("expected")),
        "diagnostic text: {diagnostics:?}"
    );
}
