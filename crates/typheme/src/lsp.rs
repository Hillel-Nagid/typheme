use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use typheme_editor::{Diagnostic, DiagnosticSeverity};

const URI: &str = "file:///typheme/main.typ";

#[derive(Debug)]
pub struct LspClient {
    child: Child,
    outbound: Arc<Outbound>,
    snapshot: Arc<Mutex<Option<DiagnosticSnapshot>>>,
    pub pair_identity: String,
}

struct Outbound {
    pending: Mutex<Option<(String, u64)>>,
    cv: Condvar,
    stop: AtomicBool,
}

impl std::fmt::Debug for Outbound {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Outbound")
    }
}

impl LspClient {
    #[allow(dead_code)]
    pub fn start(typst: &Path, typst_version: &str) -> io::Result<Self> {
        Self::start_with(std::env::current_exe()?, typst, typst_version)
    }

    /// `bridge` is the Typheme executable that serves `--lsp-bridge`. The app passes
    /// its own path; tests pass the built binary because the test harness is not that.
    #[allow(dead_code)]
    pub fn start_with(
        bridge: impl AsRef<Path>,
        typst: &Path,
        typst_version: &str,
    ) -> io::Result<Self> {
        Self::start_watching(bridge, typst, typst_version, || {})
    }

    /// Like [`Self::start_with`], and calls `on_diagnostics` when a diagnostic
    /// snapshot arrives so the UI thread does not have to poll.
    pub fn start_watching<F>(
        bridge: impl AsRef<Path>,
        typst: &Path,
        typst_version: &str,
        on_diagnostics: F,
    ) -> io::Result<Self>
    where
        F: Fn() + Send + 'static,
    {
        let mut child = Command::new(bridge.as_ref())
            .arg("--lsp-bridge")
            .arg(typst)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = BufWriter::new(
            child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("LSP bridge stdin unavailable"))?,
        );
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("LSP bridge stdout unavailable"))?;
        let snapshot = Arc::new(Mutex::new(None));
        let reader_snapshot = Arc::clone(&snapshot);
        std::thread::spawn(move || read_bridge_output(stdout, reader_snapshot, on_diagnostics));

        let mut startup = stdin;
        let mut next_id = 1u64;
        write_message(
            &mut startup,
            &json!({
                "jsonrpc":"2.0",
                "id": next_id,
                "method": "initialize",
                "params": {
                    "processId": std::process::id(),
                    "rootUri": "file:///typheme",
                    "capabilities": {}
                }
            }),
        )?;
        next_id += 1;
        let _ = next_id;
        write_message(
            &mut startup,
            &json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        )?;
        let outbound = Arc::new(Outbound {
            pending: Mutex::new(None),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let writer_outbound = Arc::clone(&outbound);
        std::thread::spawn(move || lsp_writer(startup, writer_outbound));
        Ok(Self {
            child,
            outbound,
            snapshot,
            pair_identity: format!("typst-{typst_version}/typheme-bridge-1"),
        })
    }

    pub fn sync_document(&mut self, text: &str, version: u64) -> io::Result<()> {
        if self.child.try_wait()?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "LSP bridge exited",
            ));
        }
        if let Ok(mut pending) = self.outbound.pending.lock() {
            *pending = Some((text.to_owned(), version));
        }
        self.outbound.cv.notify_one();
        Ok(())
    }

    pub fn diagnostics(&self, text: &str) -> Option<(u64, Vec<Diagnostic>)> {
        let snapshot = self.snapshot.lock().ok()?.clone()?;
        let diagnostics = snapshot
            .diagnostics
            .into_iter()
            .map(|diagnostic| {
                let start = utf16_position_to_char(
                    text,
                    diagnostic.range.start.line,
                    diagnostic.range.start.character,
                );
                let mut end = utf16_position_to_char(
                    text,
                    diagnostic.range.end.line,
                    diagnostic.range.end.character,
                );
                if end <= start {
                    end = (start + 1).min(text.chars().count());
                }
                Diagnostic {
                    range: start..end,
                    severity: if diagnostic.severity == Some(2) {
                        DiagnosticSeverity::Warning
                    } else {
                        DiagnosticSeverity::Error
                    },
                    message: diagnostic.message,
                }
            })
            .collect();
        Some((snapshot.version, diagnostics))
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.outbound.stop.store(true, Ordering::Relaxed);
        self.outbound.cv.notify_one();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lsp_writer(mut stdin: BufWriter<ChildStdin>, outbound: Arc<Outbound>) {
    let mut opened = false;
    loop {
        let job = {
            let Ok(mut pending) = outbound.pending.lock() else {
                return;
            };
            loop {
                if let Some(job) = pending.take() {
                    break job;
                }
                if outbound.stop.load(Ordering::Relaxed) {
                    return;
                }
                pending = outbound
                    .cv
                    .wait(pending)
                    .unwrap_or_else(|error| error.into_inner());
            }
        };
        let (text, version) = job;
        let message = if opened {
            json!({
                "jsonrpc":"2.0",
                "method":"textDocument/didChange",
                "params":{
                    "textDocument": {"uri": URI, "version": version},
                    "contentChanges": [{"text": text}]
                }
            })
        } else {
            opened = true;
            json!({
                "jsonrpc":"2.0",
                "method":"textDocument/didOpen",
                "params":{
                    "textDocument": {
                        "uri": URI,
                        "languageId": "typst",
                        "version": version,
                        "text": text
                    }
                }
            })
        };
        if write_message(&mut stdin, &message).is_err() {
            return;
        }
    }
}

pub fn run_bridge(typst: &Path) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let root = std::env::temp_dir().join(format!("typheme-lsp-{}", std::process::id()));
    fs::create_dir_all(&root)?;

    while let Some(message) = read_message(&mut reader)? {
        let method = message.get("method").and_then(Value::as_str);
        match method {
            Some("initialize") => {
                write_message(
                    &mut writer,
                    &json!({
                        "jsonrpc":"2.0",
                        "id":message.get("id").cloned().unwrap_or(Value::Null),
                        "result":{"capabilities":{"textDocumentSync":1}}
                    }),
                )?;
            }
            Some("textDocument/didOpen") => {
                let text = message
                    .pointer("/params/textDocument/text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let version = message
                    .pointer("/params/textDocument/version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                publish_diagnostics(typst, &root, text, version, &mut writer)?;
            }
            Some("textDocument/didChange") => {
                let text = message
                    .pointer("/params/contentChanges/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let version = message
                    .pointer("/params/textDocument/version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                publish_diagnostics(typst, &root, text, version, &mut writer)?;
            }
            Some("shutdown") => {
                write_message(
                    &mut writer,
                    &json!({
                        "jsonrpc":"2.0",
                        "id":message.get("id").cloned().unwrap_or(Value::Null),
                        "result":Value::Null
                    }),
                )?;
            }
            Some("exit") => break,
            _ => {}
        }
    }
    let _ = fs::remove_dir_all(root);
    Ok(())
}

fn publish_diagnostics(
    typst: &Path,
    root: &Path,
    text: &str,
    version: u64,
    writer: &mut impl Write,
) -> io::Result<()> {
    let source = root.join("main.typ");
    let output_path = root.join("diagnostic.pdf");
    fs::write(&source, text.as_bytes())?;
    let output = Command::new(typst)
        .current_dir(root)
        .args([
            "compile",
            "main.typ",
            "diagnostic.pdf",
            "--diagnostic-format",
            "short",
        ])
        .output()?;
    let mut diagnostics = parse_short_diagnostics(&String::from_utf8_lossy(&output.stderr));
    if !output.status.success() && diagnostics.is_empty() {
        diagnostics.push(WireDiagnostic {
            range: WireRange::point(0, 0),
            severity: Some(1),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    let _ = fs::remove_file(output_path);
    write_message(
        writer,
        &json!({
            "jsonrpc":"2.0",
            "method":"textDocument/publishDiagnostics",
            "params":{"uri":URI,"version":version,"diagnostics":diagnostics}
        }),
    )
}

fn parse_short_diagnostics(stderr: &str) -> Vec<WireDiagnostic> {
    stderr
        .lines()
        .filter_map(|line| {
            let (prefix, severity, message) =
                if let Some((prefix, message)) = line.split_once(": error: ") {
                    (prefix, 1, message)
                } else if let Some((prefix, message)) = line.split_once(": warning: ") {
                    (prefix, 2, message)
                } else if let Some((prefix, message)) = line.split_once(": hint: ") {
                    (prefix, 2, message)
                } else {
                    return None;
                };
            let (prefix, column) = prefix.rsplit_once(':')?;
            let (_, line_no) = prefix.rsplit_once(':')?;
            let line = line_no.parse::<u32>().ok()?.saturating_sub(1);
            let column = column.parse::<u32>().ok()?.saturating_sub(1);
            Some(WireDiagnostic {
                range: WireRange::point(line, column),
                severity: Some(severity),
                message: message.to_owned(),
            })
        })
        .collect()
}

fn read_bridge_output(
    stdout: impl Read,
    snapshot: Arc<Mutex<Option<DiagnosticSnapshot>>>,
    on_diagnostics: impl Fn(),
) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(message)) = read_message(&mut reader) {
        if message.get("method").and_then(Value::as_str) != Some("textDocument/publishDiagnostics")
        {
            continue;
        }
        if let Ok(params) = serde_json::from_value::<PublishDiagnostics>(
            message.get("params").cloned().unwrap_or(Value::Null),
        ) && let Ok(mut slot) = snapshot.lock()
        {
            *slot = Some(DiagnosticSnapshot {
                version: params.version.unwrap_or(0),
                diagnostics: params.diagnostics,
            });
            drop(slot);
            on_diagnostics();
        }
    }
}

fn write_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    write!(writer, "Content-Length: {}\r\n\r\n", bytes.len())?;
    writer.write_all(&bytes)?;
    writer.flush()
}

fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut content_length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(value) = line
            .strip_prefix("Content-Length:")
            .and_then(|value| value.trim().parse::<usize>().ok())
        {
            content_length = Some(value);
        }
    }
    let length =
        content_length.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no length"))?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}

fn utf16_position_to_char(text: &str, line: u32, character: u32) -> usize {
    let mut absolute = 0usize;
    for (line_index, text_line) in text.split_inclusive('\n').enumerate() {
        if line_index == line as usize {
            let mut utf16 = 0u32;
            for (char_index, ch) in text_line.chars().enumerate() {
                if utf16 >= character {
                    return absolute + char_index;
                }
                utf16 += ch.len_utf16() as u32;
            }
            return absolute + text_line.chars().count();
        }
        absolute += text_line.chars().count();
    }
    text.chars().count()
}

#[derive(Debug, Clone)]
struct DiagnosticSnapshot {
    version: u64,
    diagnostics: Vec<WireDiagnostic>,
}

#[derive(Debug, Deserialize)]
struct PublishDiagnostics {
    version: Option<u64>,
    diagnostics: Vec<WireDiagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WireDiagnostic {
    range: WireRange,
    severity: Option<u8>,
    message: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct WireRange {
    start: WirePosition,
    end: WirePosition,
}

impl WireRange {
    fn point(line: u32, character: u32) -> Self {
        Self {
            start: WirePosition { line, character },
            end: WirePosition {
                line,
                character: character + 1,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct WirePosition {
    line: u32,
    character: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_utf16_positions_to_rope_chars() {
        let text = "a😀b\nשלום";
        assert_eq!(utf16_position_to_char(text, 0, 0), 0);
        assert_eq!(utf16_position_to_char(text, 0, 1), 1);
        assert_eq!(utf16_position_to_char(text, 0, 3), 2);
        assert_eq!(utf16_position_to_char(text, 1, 2), 6);
    }

    #[test]
    fn parses_warning_and_hint_diagnostics() {
        let diagnostics = parse_short_diagnostics(
            "main.typ:12:1: warning: `plus.circle` is deprecated; prefer `plus.o`\n\
             main.typ:20:3: hint: use a space\n",
        );
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].severity, Some(2));
        assert!(diagnostics[0].message.contains("plus.circle"));
        assert_eq!(diagnostics[1].severity, Some(2));
    }

    #[test]
    fn parses_windows_short_diagnostic() {
        let diagnostics =
            parse_short_diagnostics("C:\\work\\main.typ:2:4: error: expected expression\n");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].range.start.line, 1);
        assert_eq!(diagnostics[0].range.start.character, 3);
    }

    #[test]
    fn json_rpc_framing_round_trips() {
        let message = json!({"jsonrpc":"2.0","id":1,"result":null});
        let mut bytes = Vec::new();
        write_message(&mut bytes, &message).expect("write");
        assert_eq!(
            read_message(&mut BufReader::new(bytes.as_slice())).expect("read"),
            Some(message)
        );
    }
}
