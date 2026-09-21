use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::event::{self, Event};
use iced::mouse;
use iced::window;
use iced::{Element, Point, Size, Subscription, Task, Theme, clipboard};

use iced::widget::Id;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use typheme_typst::{
    CompileReq, DiscoveryOptions, ExportReq, InProcessBackend, PreviewEvent, ProductionBackend,
    SidecarBackend, TypstBackend, TypstToolchain, discover, install_latest,
};

use typheme_ui::{
    Chrome, ChromeMessage, EDITOR_SCROLL_ID, EditorCanvas, EditorMessage, Message as UiMessage,
    Mode, PANE_MIN, PREVIEW_SCROLL_ID, Palette, PreviewCanvas, PreviewMessage, chrome_view,
    find_bar, iced_theme,
};

const SAMPLE: &str = include_str!("../../../samples/bilingual-article.typ");

mod document;
mod lsp;

use document::Document;
use lsp::LspClient;

fn main() -> iced::Result {
    let mut args = std::env::args_os();
    let _ = args.next();
    if args.next().as_deref() == Some(std::ffi::OsStr::new("--lsp-bridge")) {
        if let Some(typst) = args.next()
            && let Err(error) = lsp::run_bridge(std::path::Path::new(&typst))
        {
            eprintln!("Typheme LSP bridge failed: {error}");
        }
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("typheme=info")),
        )
        .init();

    iced::application(App::new, App::update, App::view)
        .title("Typheme")
        .subscription(App::subscription)
        .theme(App::theme)
        .window(window::Settings {
            size: Size::new(1280.0, 800.0),
            min_size: Some(Size::new(PANE_MIN * 2.0, 480.0)),
            position: window::Position::Centered,
            decorations: false,
            ..window::Settings::default()
        })
        .run()
}

struct App {
    mode: Mode,
    documents: Vec<Document>,
    active_document: usize,
    editor: EditorCanvas,
    preview_canvas: PreviewCanvas,
    preview_visible: bool,
    compile_error: Option<String>,
    export_path: Option<PathBuf>,
    maximized: bool,
    editor_ratio: f32,
    split_dragging: bool,
    body_width: f32,
    pointer: Point,
    resize: Option<ResizeDrag>,
    backend: Arc<Mutex<ProductionBackend>>,
    typst_version: String,
    latest_generation: Arc<AtomicU64>,
    lsp: Option<LspClient>,
    lsp_pair: String,
    draft_versions: Arc<Mutex<HashMap<String, u64>>>,
}

#[derive(Debug, Clone)]
enum Message {
    Ui(UiMessage),
    Paste(Option<String>),
    PreviewCompiled(Result<PreviewEvent, String>),
    PdfExported(Result<Option<PathBuf>, String>),
    DocumentOpened(Box<Result<Option<Document>, String>>),
    DocumentSaved(Result<Option<PathBuf>, String>),
    WindowTarget(WindowAction, Option<window::Id>),
    ToolchainReady(Result<TypstToolchain, String>),
    PollDiagnostics,
    DraftSaved(Result<(), String>),
    CursorAt(Point),
    MouseReleased,
    ResizeSize(Size),
    ResizePosition(Option<Point>),
}

#[derive(Debug, Clone, Copy)]
enum WindowAction {
    Drag,
    Minimize,
    Maximize(bool),
    Close,
}

#[derive(Clone, Copy)]
struct ResizeDrag {
    direction: window::Direction,
    origin: Option<Point>,
    origin_size: Option<Size>,
    origin_position: Option<Point>,
    released: bool,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let palette = Palette::for_mode(Mode::Light);
        let mut documents = Document::recover_drafts().unwrap_or_default();
        if documents.is_empty() {
            documents.push(Document::from_text(SAMPLE, None));
        }
        let editor = EditorCanvas::new(
            documents[0].session.buffer().as_text(),
            palette.text_primary,
        );
        let discovery = DiscoveryOptions::default();
        let (backend, typst_version, install_task, lsp) = match discover(&discovery) {
            Ok(Some(toolchain)) => {
                let version = toolchain.version.clone();
                let lsp = LspClient::start(&toolchain.executable, &version).ok();
                match SidecarBackend::new(toolchain) {
                    Ok(sidecar) => (
                        ProductionBackend::Sidecar(sidecar),
                        version,
                        Task::none(),
                        lsp,
                    ),
                    Err(error) => (
                        ProductionBackend::InProcess(InProcessBackend::default()),
                        "embedded fallback".into(),
                        Task::done(Message::PreviewCompiled(Err(error.to_string()))),
                        None,
                    ),
                }
            }
            Ok(None) => {
                let root = discovery.managed_root;
                let task = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || install_latest(&root))
                            .await
                            .map_err(|error| format!("toolchain worker failed: {error}"))?
                            .map_err(|error| error.to_string())
                    },
                    Message::ToolchainReady,
                );
                (
                    ProductionBackend::InProcess(InProcessBackend::default()),
                    "installing latest…".into(),
                    task,
                    None,
                )
            }
            Err(error) => (
                ProductionBackend::InProcess(InProcessBackend::default()),
                "embedded fallback".into(),
                Task::done(Message::PreviewCompiled(Err(error.to_string()))),
                None,
            ),
        };
        let lsp_pair = lsp.as_ref().map_or_else(
            || "LSP unavailable".into(),
            |client| client.pair_identity.clone(),
        );
        let mut app = Self {
            mode: Mode::Light,
            documents,
            active_document: 0,
            editor,
            preview_canvas: PreviewCanvas::new(),
            preview_visible: true,
            compile_error: None,
            export_path: None,
            maximized: false,
            editor_ratio: 0.55,
            split_dragging: false,
            body_width: 0.0,
            pointer: Point::ORIGIN,
            resize: None,
            backend: Arc::new(Mutex::new(backend)),
            typst_version,
            latest_generation: Arc::new(AtomicU64::new(0)),
            lsp,
            lsp_pair,
            draft_versions: Arc::new(Mutex::new(HashMap::new())),
        };
        app.sync_lsp();
        let task = app.schedule_compile(Duration::ZERO);
        (
            app,
            Task::batch([task, install_task, Self::poll_diagnostics_task()]),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Ui(UiMessage::Chrome(ChromeMessage::TogglePreview)) => {
                self.preview_visible = !self.preview_visible;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::NewDocument)) => {
                self.add_document(Document::untitled());
                return self.schedule_compile(Duration::ZERO);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::OpenDocument)) => {
                return self.open_document();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SaveDocument)) => {
                return self.save_document();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DragWindow)) => {
                return self.window_target(WindowAction::Drag);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ResizeWindow(direction))) => {
                if !self.maximized {
                    self.resize = Some(ResizeDrag {
                        direction,
                        origin: Some(self.pointer),
                        origin_size: None,
                        origin_position: None,
                        released: false,
                    });
                    return self.probe_window();
                }
            }
            Message::CursorAt(point) => {
                self.pointer = point;
                if self.resize.is_some() {
                    return self.apply_resize(point);
                }
            }
            Message::MouseReleased => {
                self.split_dragging = false;
                let finished = self.resize.is_some_and(|drag| {
                    drag.origin_size.is_some() && drag.origin_position.is_some()
                });
                if finished {
                    let task = self.apply_resize(self.pointer);
                    self.resize = None;
                    return task;
                } else if let Some(drag) = &mut self.resize {
                    drag.released = true;
                }
            }
            Message::ResizeSize(size) => {
                if let Some(drag) = &mut self.resize {
                    drag.origin_size = Some(size);
                    if drag.origin.is_none() {
                        drag.origin = Some(self.pointer);
                    }
                    let released = drag.released;
                    let task = self.apply_resize(self.pointer);
                    if released {
                        self.resize = None;
                    }
                    return task;
                }
            }
            Message::ResizePosition(position) => {
                if let Some(drag) = &mut self.resize {
                    drag.origin_position = Some(position.unwrap_or(Point::ORIGIN));
                    if drag.origin.is_none() {
                        drag.origin = Some(self.pointer);
                    }
                    let released = drag.released;
                    let task = self.apply_resize(self.pointer);
                    if released {
                        self.resize = None;
                    }
                    return task;
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::BeginSplitDrag)) => {
                self.split_dragging = true;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SplitDragged(x))) => {
                if self.body_width > 1.0 {
                    self.editor_ratio = (x / self.body_width).clamp(0.05, 0.95);
                    self.split_dragging = true;
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::EndSplitDrag)) => {
                self.split_dragging = false;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::BodyResized(width))) => {
                self.body_width = width;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::MinimizeWindow)) => {
                return self.window_target(WindowAction::Minimize);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleMaximizeWindow)) => {
                self.maximized = !self.maximized;
                return self.window_target(WindowAction::Maximize(self.maximized));
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseWindow)) => {
                return self.window_target(WindowAction::Close);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleFrozen)) => {
                self.document_mut().preview.toggle_frozen();
                self.sync_preview();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomIn)) => {
                self.preview_canvas.zoom_in();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomOut)) => {
                self.preview_canvas.zoom_out();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomReset)) => {
                self.preview_canvas.reset_zoom();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PrevPage)) => {
                if self.document_mut().preview.prev_page() {
                    self.sync_preview();
                    return self.ensure_preview_page_visible();
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::NextPage)) => {
                if self.document_mut().preview.next_page() {
                    self.sync_preview();
                    return self.ensure_preview_page_visible();
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ExportPdf)) => {
                return self.export_pdf();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SelectTab(index))) => {
                self.select_document(index);
                return Task::batch([
                    self.schedule_compile(Duration::ZERO),
                    Self::poll_diagnostics_task(),
                ]);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::FindChanged(query))) => {
                self.document_mut().update_find(query);
                self.sync_editor();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ReplaceChanged(value))) => {
                self.document_mut().find.replacement = value;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::FindNext)) => {
                if let Some(range) = self.document_mut().next_match() {
                    self.document_mut().session.move_to(range.start, false);
                    self.document_mut().session.move_to(range.end, true);
                    self.sync_editor();
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ReplaceCurrent)) => {
                let replacement = self.document().find.replacement.clone();
                if self.document_mut().replace_current(&replacement) {
                    self.sync_editor();
                    self.sync_lsp();
                    return Task::batch([
                        self.schedule_compile(Duration::from_millis(180)),
                        Self::poll_diagnostics_task(),
                        self.autosave_task(),
                    ]);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseFind)) => {
                self.document_mut().find.open = false;
                self.sync_editor();
            }
            Message::Ui(UiMessage::Preview(PreviewMessage::Scrolled {
                offset_y,
                viewport_w,
                viewport_h,
            })) => {
                self.preview_canvas
                    .set_viewport(offset_y, viewport_w, viewport_h);
            }
            Message::Ui(UiMessage::Editor(message)) => {
                if let EditorMessage::Scrolled {
                    offset_y,
                    viewport_h,
                } = message
                {
                    self.editor.set_viewport(offset_y, viewport_h);
                    return Task::none();
                }
                if let EditorMessage::Viewport { width, height } = message {
                    self.editor.set_layout_viewport(width, height);
                    return Task::none();
                }
                let text_changed = matches!(
                    &message,
                    EditorMessage::Insert(_)
                        | EditorMessage::Backspace
                        | EditorMessage::Delete
                        | EditorMessage::Cut
                        | EditorMessage::Undo
                        | EditorMessage::Redo
                );
                let task = self.update_editor(message);
                if text_changed {
                    let query = self.document().find.query.clone();
                    if !query.is_empty() {
                        self.document_mut().update_find(query);
                    }
                }
                self.sync_editor();
                if text_changed {
                    self.sync_lsp();
                }
                let caret = self.document().session.selection().caret_offset();
                self.document_mut().preview.follow_caret(caret);
                self.sync_preview();
                let scroll = self.ensure_caret_visible();
                let preview_scroll = self.ensure_preview_highlight_visible();
                return if text_changed {
                    Task::batch([
                        task,
                        scroll,
                        preview_scroll,
                        self.schedule_compile(Duration::from_millis(180)),
                        Self::poll_diagnostics_task(),
                        self.autosave_task(),
                    ])
                } else {
                    Task::batch([task, scroll, preview_scroll])
                };
            }
            Message::Paste(Some(text)) => {
                self.document_mut().session.insert(&text);
                let query = self.document().find.query.clone();
                if !query.is_empty() {
                    self.document_mut().update_find(query);
                }
                self.sync_editor();
                self.sync_lsp();
                return Task::batch([
                    self.schedule_compile(Duration::from_millis(180)),
                    Self::poll_diagnostics_task(),
                    self.autosave_task(),
                ]);
            }
            Message::Paste(None) => {}
            Message::PreviewCompiled(Ok(event)) => {
                self.compile_error = None;
                self.document_mut().preview.apply_compile(event);
                let caret = self.document().session.selection().caret_offset();
                self.document_mut().preview.follow_caret(caret);
                self.sync_preview();
                return self.ensure_preview_highlight_visible();
            }
            Message::PreviewCompiled(Err(error)) => {
                self.compile_error = Some(error);
            }
            Message::PdfExported(Ok(Some(path))) => {
                self.export_path = Some(path);
            }
            Message::PdfExported(Ok(None)) => {}
            Message::PdfExported(Err(error)) => {
                self.compile_error = Some(error);
            }
            Message::DocumentOpened(result) => match *result {
                Ok(Some(document)) => {
                    self.add_document(document);
                    return self.schedule_compile(Duration::ZERO);
                }
                Ok(None) => {}
                Err(error) => self.compile_error = Some(error),
            },
            Message::DocumentSaved(Ok(Some(path))) => {
                self.document_mut().saved(path);
                self.compile_error = None;
            }
            Message::DocumentSaved(Ok(None)) => {}
            Message::DocumentSaved(Err(error)) => self.compile_error = Some(error),
            Message::WindowTarget(action, Some(id)) => {
                return match action {
                    WindowAction::Drag => window::drag(id),
                    WindowAction::Minimize => window::minimize(id, true),
                    WindowAction::Maximize(maximized) => window::maximize(id, maximized),
                    WindowAction::Close => window::close(id),
                };
            }
            Message::WindowTarget(_, None) => {}
            Message::ToolchainReady(Ok(toolchain)) => {
                self.typst_version = toolchain.version.clone();
                self.lsp = LspClient::start(&toolchain.executable, &toolchain.version).ok();
                self.lsp_pair = self.lsp.as_ref().map_or_else(
                    || "LSP unavailable".into(),
                    |client| client.pair_identity.clone(),
                );
                match SidecarBackend::new(toolchain) {
                    Ok(sidecar) => {
                        self.backend = Arc::new(Mutex::new(ProductionBackend::Sidecar(sidecar)));
                        self.sync_lsp();
                        return Task::batch([
                            self.schedule_compile(Duration::ZERO),
                            Self::poll_diagnostics_task(),
                        ]);
                    }
                    Err(error) => self.compile_error = Some(error.to_string()),
                }
            }
            Message::ToolchainReady(Err(error)) => {
                self.typst_version = "embedded fallback".into();
                self.compile_error = Some(error);
            }
            Message::PollDiagnostics => {
                if let Some(client) = &self.lsp
                    && let Some((version, diagnostics)) =
                        client.diagnostics(&self.document().session.buffer().as_text())
                    && self
                        .document_mut()
                        .session
                        .set_diagnostics(version, diagnostics)
                {
                    self.sync_editor();
                }
            }
            Message::DraftSaved(Ok(())) => {}
            Message::DraftSaved(Err(error)) => {
                self.compile_error = Some(format!("Autosave error: {error}"));
            }
        }
        Task::none()
    }

    fn update_editor(&mut self, message: EditorMessage) -> Task<Message> {
        if !matches!(
            message,
            EditorMessage::MoveVertical { .. }
                | EditorMessage::MoveTo { .. }
                | EditorMessage::Select { .. }
                | EditorMessage::Scrolled { .. }
                | EditorMessage::Viewport { .. }
        ) {
            self.editor.clear_sticky_x();
        }
        match message {
            EditorMessage::MoveTo { caret, extend } => {
                self.document_mut().session.move_caret_to(caret, extend);
            }
            EditorMessage::MoveVisual { direction, extend } => {
                let caret = self
                    .editor
                    .move_visual(self.document().session.selection().head_caret(), direction);
                self.document_mut().session.move_caret_to(caret, extend);
            }
            EditorMessage::MoveVertical { lines, extend } => {
                let caret = self
                    .editor
                    .move_vertical(self.document().session.selection().head_caret(), lines);
                self.document_mut().session.move_caret_to(caret, extend);
            }
            EditorMessage::Select { anchor, caret } => {
                self.document_mut().session.select(anchor, caret);
            }
            EditorMessage::MoveWord { direction, extend } => {
                self.document_mut().session.move_word(direction, extend);
            }
            EditorMessage::MoveLineBoundary { end, extend } => {
                self.document_mut().session.move_line_boundary(end, extend);
            }
            EditorMessage::MoveDocumentBoundary { end, extend } => {
                self.document_mut()
                    .session
                    .move_document_boundary(end, extend);
            }
            EditorMessage::Insert(text) => {
                self.document_mut().session.insert(&text);
            }
            EditorMessage::Backspace => {
                self.document_mut().session.delete_backward();
            }
            EditorMessage::Delete => {
                self.document_mut().session.delete_forward();
            }
            EditorMessage::Undo => {
                self.document_mut().session.undo();
            }
            EditorMessage::Redo => {
                self.document_mut().session.redo();
            }
            EditorMessage::SelectAll => self.document_mut().session.select_all(),
            EditorMessage::Copy => {
                let selected = self.document().session.selected_text();
                if !selected.is_empty() {
                    return clipboard::write(selected);
                }
            }
            EditorMessage::Cut => {
                let selected = self.document().session.selected_text();
                if !selected.is_empty() {
                    self.document_mut().session.insert("");
                    return clipboard::write(selected);
                }
            }
            EditorMessage::Paste => return clipboard::read().map(Message::Paste),
            EditorMessage::OpenFind => {
                self.document_mut().find.open = true;
            }
            EditorMessage::Scrolled { .. } | EditorMessage::Viewport { .. } => {}
        }
        Task::none()
    }

    fn sync_editor(&mut self) {
        let text = self.document().session.buffer().as_text();
        let selection = self.document().session.selection();
        let diagnostics = self.document().session.diagnostics().to_vec();
        let find_matches = self.document().find.matches.clone();
        self.editor
            .set_document(text, selection, &diagnostics, &find_matches);
    }

    fn ensure_caret_visible(&self) -> Task<Message> {
        let caret = self.document().session.selection().head_caret();
        let Some(offset_y) = self.editor.scroll_offset_for_caret(caret) else {
            return Task::none();
        };
        operation::scroll_to(
            Id::new(EDITOR_SCROLL_ID),
            AbsoluteOffset {
                x: None,
                y: Some(offset_y),
            },
        )
    }

    fn ensure_preview_highlight_visible(&self) -> Task<Message> {
        let Some(offset_y) = self.preview_canvas.scroll_offset_for_highlight() else {
            return Task::none();
        };
        operation::scroll_to(
            Id::new(PREVIEW_SCROLL_ID),
            AbsoluteOffset {
                x: None,
                y: Some(offset_y),
            },
        )
    }

    fn ensure_preview_page_visible(&self) -> Task<Message> {
        // New page: snap preview scroll to top (unless Frozen — no scrollable).
        if self.document().preview.mode.is_frozen() {
            return Task::none();
        }
        operation::scroll_to(
            Id::new(PREVIEW_SCROLL_ID),
            AbsoluteOffset {
                x: None,
                y: Some(0.0),
            },
        )
    }

    fn sync_preview(&mut self) {
        let preview = self.document().preview.clone();
        self.preview_canvas.set_preview(&preview);
    }

    fn sync_lsp(&mut self) {
        let text = self.document().session.buffer().as_text();
        let version = self.document().session.version();
        let needs_restart = self
            .lsp
            .as_mut()
            .is_none_or(|client| client.sync_document(&text, version).is_err());
        if !needs_restart {
            return;
        }
        let toolchain = self
            .backend
            .lock()
            .ok()
            .and_then(|backend| backend.active_toolchain().cloned());
        let Some(toolchain) = toolchain else {
            self.lsp = None;
            self.lsp_pair = "LSP unavailable".into();
            return;
        };
        self.lsp = LspClient::start(&toolchain.executable, &toolchain.version).ok();
        self.lsp_pair = self.lsp.as_ref().map_or_else(
            || "LSP unavailable".into(),
            |client| client.pair_identity.clone(),
        );
        if let Some(client) = &mut self.lsp {
            let _ = client.sync_document(&text, version);
        }
    }

    fn poll_diagnostics_task() -> Task<Message> {
        Task::perform(
            async {
                tokio::time::sleep(Duration::from_millis(350)).await;
            },
            |()| Message::PollDiagnostics,
        )
    }

    fn autosave_task(&self) -> Task<Message> {
        let payload = self.document().draft_payload();
        let version = self.document().session.version();
        let id = payload.id.clone();
        let versions = Arc::clone(&self.draft_versions);
        if let Ok(mut latest) = versions.lock() {
            latest.insert(id.clone(), version);
        }
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(750)).await;
                let is_latest = versions
                    .lock()
                    .ok()
                    .and_then(|latest| latest.get(&id).copied())
                    == Some(version);
                if !is_latest {
                    return Ok(());
                }
                tokio::task::spawn_blocking(move || payload.write())
                    .await
                    .map_err(|error| format!("autosave worker failed: {error}"))?
                    .map_err(|error| error.to_string())
            },
            Message::DraftSaved,
        )
    }

    fn schedule_compile(&mut self, delay: Duration) -> Task<Message> {
        let generation = self.document_mut().preview.request_compile().0;
        self.latest_generation.store(generation, Ordering::Release);
        let source = self.document().session.buffer().as_text();
        let backend = Arc::clone(&self.backend);
        let latest_generation = Arc::clone(&self.latest_generation);
        Task::perform(
            async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                if latest_generation.load(Ordering::Acquire) != generation {
                    return Ok(PreviewEvent {
                        generation,
                        pages: Vec::new(),
                        diagnostics: Vec::new(),
                        source_regions: Vec::new(),
                    });
                }
                tokio::task::spawn_blocking(move || {
                    backend
                        .lock()
                        .map_err(|_| "Typst backend lock was poisoned".to_owned())?
                        .compile_preview(CompileReq { source, generation })
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| format!("preview worker failed: {error}"))?
            },
            Message::PreviewCompiled,
        )
    }

    fn export_pdf(&self) -> Task<Message> {
        let source = self.document().session.buffer().as_text();
        let suggested = self
            .document()
            .path
            .as_deref()
            .and_then(std::path::Path::file_stem)
            .and_then(|stem| stem.to_str())
            .map_or_else(|| "Untitled.pdf".into(), |stem| format!("{stem}.pdf"));
        let backend = Arc::clone(&self.backend);
        Task::perform(
            async move {
                let Some(handle) = rfd::AsyncFileDialog::new()
                    .add_filter("PDF document", &["pdf"])
                    .set_file_name(suggested)
                    .save_file()
                    .await
                else {
                    return Ok(None);
                };
                let dest = handle.path().to_path_buf();
                tokio::task::spawn_blocking(move || {
                    backend
                        .lock()
                        .map_err(|_| "Typst backend lock was poisoned".to_owned())?
                        .export_pdf(ExportReq { source, dest })
                        .map(Some)
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| format!("PDF worker failed: {error}"))?
            },
            Message::PdfExported,
        )
    }

    fn open_document(&self) -> Task<Message> {
        Task::perform(
            async {
                let Some(handle) = rfd::AsyncFileDialog::new()
                    .add_filter("Typst document", &["typ"])
                    .pick_file()
                    .await
                else {
                    return Ok(None);
                };
                let path = handle.path().to_path_buf();
                tokio::task::spawn_blocking(move || Document::open(path))
                    .await
                    .map_err(|error| format!("open worker failed: {error}"))?
                    .map(Some)
                    .map_err(|error| format!("could not open document: {error}"))
            },
            |result| Message::DocumentOpened(Box::new(result)),
        )
    }

    fn save_document(&self) -> Task<Message> {
        let current_path = self.document().path.clone();
        let text = self.document().session.buffer().as_text();
        Task::perform(
            async move {
                let path = if let Some(path) = current_path {
                    path
                } else {
                    let Some(handle) = rfd::AsyncFileDialog::new()
                        .add_filter("Typst document", &["typ"])
                        .set_file_name("Untitled.typ")
                        .save_file()
                        .await
                    else {
                        return Ok(None);
                    };
                    handle.path().to_path_buf()
                };
                let payload = document::SavePayload { path, text };
                tokio::task::spawn_blocking(move || payload.write())
                    .await
                    .map_err(|error| format!("save worker failed: {error}"))?
                    .map(Some)
                    .map_err(|error| format!("could not save document: {error}"))
            },
            Message::DocumentSaved,
        )
    }

    fn document(&self) -> &Document {
        &self.documents[self.active_document]
    }

    fn document_mut(&mut self) -> &mut Document {
        &mut self.documents[self.active_document]
    }

    fn add_document(&mut self, document: Document) {
        self.documents.push(document);
        self.active_document = self.documents.len() - 1;
        self.sync_editor();
        self.sync_preview();
        self.sync_lsp();
        self.compile_error = None;
    }

    fn select_document(&mut self, index: usize) {
        if index >= self.documents.len() || index == self.active_document {
            return;
        }
        self.active_document = index;
        self.sync_editor();
        self.sync_preview();
        self.sync_lsp();
        self.compile_error = None;
    }

    fn subscription(_app: &Self) -> Subscription<Message> {
        event::listen_with(|event, _status, _window| match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                Some(Message::CursorAt(position))
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                Some(Message::MouseReleased)
            }
            _ => None,
        })
    }

    fn probe_window(&self) -> Task<Message> {
        window::oldest().then(|id| {
            let Some(id) = id else {
                return Task::none();
            };
            Task::batch([
                window::size(id).map(Message::ResizeSize),
                window::position(id).map(Message::ResizePosition),
            ])
        })
    }

    fn apply_resize(&self, cursor: Point) -> Task<Message> {
        let Some(drag) = &self.resize else {
            return Task::none();
        };
        let (Some(origin), Some(size), Some(pos)) =
            (drag.origin, drag.origin_size, drag.origin_position)
        else {
            return Task::none();
        };
        let dx = cursor.x - origin.x;
        let dy = cursor.y - origin.y;
        let min_w = PANE_MIN * 2.0;
        let min_h = 480.0;
        let mut width = size.width;
        let mut height = size.height;
        let mut x = pos.x;
        let mut y = pos.y;
        match drag.direction {
            window::Direction::East
            | window::Direction::NorthEast
            | window::Direction::SouthEast => width = (size.width + dx).max(min_w),
            window::Direction::West
            | window::Direction::NorthWest
            | window::Direction::SouthWest => {
                width = (size.width - dx).max(min_w);
                x = pos.x + size.width - width;
            }
            window::Direction::North | window::Direction::South => {}
        }
        match drag.direction {
            window::Direction::South
            | window::Direction::SouthEast
            | window::Direction::SouthWest => height = (size.height + dy).max(min_h),
            window::Direction::North
            | window::Direction::NorthEast
            | window::Direction::NorthWest => {
                height = (size.height - dy).max(min_h);
                y = pos.y + size.height - height;
            }
            window::Direction::East | window::Direction::West => {}
        }
        let moved = (x - pos.x).abs() > 0.5 || (y - pos.y).abs() > 0.5;
        window::oldest().then(move |id| {
            let Some(id) = id else {
                return Task::none();
            };
            let resize = window::resize(id, Size::new(width, height));
            if moved {
                Task::batch([resize, window::move_to(id, Point::new(x, y))])
            } else {
                resize
            }
        })
    }

    fn window_target(&self, action: WindowAction) -> Task<Message> {
        window::oldest().map(move |id| Message::WindowTarget(action, id))
    }

    fn view(&self) -> Element<'_, Message> {
        let find_state = &self.document().find;
        let find = find_state.open.then(|| {
            find_bar(
                &find_state.query,
                &find_state.replacement,
                find_state.current,
                find_state.matches.len(),
                Palette::for_mode(self.mode),
            )
        });
        let status = if let Some(error) = &self.compile_error {
            format!("Preview error · {error}")
        } else if let Some(path) = &self.export_path {
            format!(
                "HE/EN · {} diagnostics · PDF: {}",
                self.document().session.diagnostics().len(),
                path.display()
            )
        } else {
            format!(
                "HE/EN · {} diagnostics · Typst {} · {}",
                self.document().session.diagnostics().len(),
                self.typst_version,
                self.lsp_pair
            )
        };
        chrome_view(
            Chrome {
                palette: Palette::for_mode(self.mode),
                tabs: self.documents.iter().map(Document::title).collect(),
                active_tab: self.active_document,
                preview_visible: self.preview_visible,
                follow: self.document().preview.mode,
                page: self.document().preview.page,
                page_count: self.document().preview.page_count,
                zoom_percent: self.preview_canvas.zoom_percent(),
                status,
                editor_ratio: self.editor_ratio,
                split_dragging: self.split_dragging,
                body_width: self.body_width,
            },
            self.editor.view(),
            self.preview_canvas.view(),
            find,
        )
        .map(Message::Ui)
    }

    fn theme(&self) -> Theme {
        iced_theme(self.mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typheme_preview::PreviewState;

    #[test]
    fn m0_exit_bilingual_edit_preview_freeze_pdf() {
        let mut document = Document::from_text(SAMPLE, None);
        let end = document.session.buffer().len_chars();
        document.session.move_to(end, false);
        document.session.insert("\nעברית + English + $x<2$");

        let mut backend = InProcessBackend::default();
        let preview = backend
            .compile_preview(CompileReq {
                source: document.session.buffer().as_text(),
                generation: 1,
            })
            .expect("preview");
        let mut state = PreviewState::new();
        assert!(state.apply_compile(preview));
        assert!(!state.pages.is_empty());
        state.toggle_frozen();
        assert!(state.mode.is_frozen());

        let dest = std::env::temp_dir().join(format!("typheme-m0-exit-{}.pdf", std::process::id()));
        backend
            .export_pdf(ExportReq {
                source: document.session.buffer().as_text(),
                dest: dest.clone(),
            })
            .expect("PDF");
        assert!(std::fs::metadata(&dest).expect("PDF metadata").len() > 100);
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn m1_real_toolchain_preview_frozen_and_pdf() {
        let Some(toolchain) = discover(&DiscoveryOptions::default()).expect("discovery") else {
            return;
        };
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let first = backend
            .compile_preview(CompileReq {
                source: "= First\nשלום".into(),
                generation: 1,
            })
            .expect("first preview");
        let mut state = PreviewState::new();
        state.apply_compile(first);
        let held = state.pages[0].png.clone();
        state.toggle_frozen();
        let second = backend
            .compile_preview(CompileReq {
                source: "= Second\nעברית English".into(),
                generation: 2,
            })
            .expect("second preview");
        assert!(!state.apply_compile(second));
        assert_eq!(state.pages[0].png, held);

        let dest = std::env::temp_dir().join(format!("typheme-m1-real-{}.pdf", std::process::id()));
        backend
            .export_pdf(ExportReq {
                source: "= PDF\nשלום".into(),
                dest: dest.clone(),
            })
            .expect("real PDF");
        assert!(
            std::fs::read(&dest)
                .expect("read PDF")
                .starts_with(b"%PDF-")
        );
        let _ = std::fs::remove_file(dest);
    }
}
