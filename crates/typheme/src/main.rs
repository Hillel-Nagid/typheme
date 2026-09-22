use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::keyboard::{Key, Modifiers, key::Named};
use iced::window;
use iced::{Element, Size, Subscription, Task, Theme, clipboard, keyboard};
use iced::futures::StreamExt;

use iced::widget::Id;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use typheme_typst::{
    CompileReq, DiscoveryOptions, ExportReq, InProcessBackend, PreviewEvent, ProductionBackend,
    SidecarBackend, ToolchainSource, TypstBackend, TypstToolchain, discover, install_latest,
    latest_release_version, probe,
};

use typheme_ui::{
    Chrome, ChromeAction, ChromeMessage, DiagRow, DrawerMode, EDITOR_SCROLL_ID, EditorCanvas,
    EditorMessage, MenuId, Message as UiMessage, Mode, PANE_MIN, PREVIEW_SCROLL_ID, Palette,
    PreviewCanvas, PreviewMessage, SPACE_WINDOW_INSET, TypstUpdateUi, chrome_view, find_bar,
    first_command, iced_theme,
};

const SAMPLE: &str = include_str!("../../../samples/bilingual-article.typ");

static STARTUP_FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

mod document;
mod lsp;
mod prefs;
mod shell;

use document::Document;
use lsp::LspClient;
use prefs::{
    EditorFont, Preferences, PreferencesDialog, PrefsSection, ThemePreference,
};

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
    let startup_file = args
        .next()
        .map(std::path::PathBuf::from)
        .filter(|path| is_openable_document(path));
    if !shell::claim_or_forward(startup_file.clone()) {
        return Ok(());
    }
    shell::start_listener();
    STARTUP_FILE.set(startup_file).ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("typheme=info")),
        )
        .init();

    iced::daemon(boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .run()
}

fn boot() -> (App, Task<Message>) {
    let (mut app, task) = App::new();
    let (id, open) = window::open(main_window_settings());
    app.main_window = Some(id);
    (
        app,
        Task::batch([task, open.map(Message::MainWindowOpened)]),
    )
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1280.0, 800.0),
        min_size: Some(Size::new(PANE_MIN * 2.0, 480.0)),
        position: window::Position::Centered,
        icon: window_icon(),
        ..window::Settings::default()
    }
}

fn window_icon() -> Option<window::Icon> {
    window::icon::from_file_data(include_bytes!("../assets/typheme-32.png"), None).ok()
}

/// Open only real files — preferably `.typ`. Directories and missing paths are ignored.
fn is_openable_document(path: &std::path::Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
}

struct App {
    mode: Mode,
    documents: Vec<Document>,
    active_document: usize,
    editor: EditorCanvas,
    preview_canvas: PreviewCanvas,
    preview_visible: bool,
    drawer: Option<DrawerMode>,
    symbol_picker: bool,
    symbol_query: String,
    focus_mode: bool,
    pre_focus_preview: bool,
    pre_focus_drawer: Option<DrawerMode>,
    compile_error: Option<String>,
    export_path: Option<PathBuf>,
    maximized: bool,
    backend: Arc<Mutex<ProductionBackend>>,
    typst_version: String,
    latest_generation: Arc<AtomicU64>,
    lsp: Option<LspClient>,
    lsp_pair: String,
    draft_versions: Arc<Mutex<HashMap<String, u64>>>,
    editor_source: (usize, u64),
    menu: Option<MenuId>,
    recent: Vec<PathBuf>,
    command_palette: bool,
    command_query: String,
    diagnostics_open: bool,
    diagnostics_height: f32,
    diagnostic_filter: String,
    diagnostic_selected: usize,
    diagnostics_focused: bool,
    about: bool,
    diagnostics_drag: Option<(Option<f32>, f32)>,
    split: f32,
    drawer_width: f32,
    window_width: f32,
    split_drag: Option<(Option<f32>, f32)>,
    drawer_drag: Option<(Option<f32>, f32)>,
    preview_nav_lock: bool,
    preferences: Preferences,
    preferences_dialog: PreferencesDialog,
    main_window: Option<window::Id>,
    preferences_window: Option<window::Id>,
    typst_update: TypstUpdateState,
    /// Tab index to close after a successful Save / Save As from the dirty prompt.
    pending_close_tab: Option<usize>,
}

#[derive(Debug, Clone)]
enum Message {
    Ui(UiMessage),
    Shortcut(Key, Modifiers),
    Paste(ClipboardPayload),
    PreviewCompiled(Result<PreviewEvent, String>),
    PdfExported(Result<Option<PathBuf>, String>),
    DocumentOpened(Box<Result<Option<Document>, String>>),
    DocumentSaved(Result<Option<PathBuf>, String>),
    DirtyCloseChoice {
        tab: usize,
        choice: DirtyCloseChoice,
    },
    DocumentAutosaved(Result<PathBuf, String>),
    WindowTarget(WindowAction, Option<window::Id>),
    ToolchainReady(Result<TypstToolchain, String>),
    ToolchainChosen(Option<PathBuf>),
    PollDiagnostics,
    WritingChecked {
        draft_id: String,
        version: u64,
        issues: Vec<typheme_editor::SpellingIssue>,
    },
    DraftSaved(Result<(), String>),
    ClearFlash,
    PollExternalOpen,
    Resized(Size),
    MainWindowOpened(window::Id),
    PreferencesWindowOpened(window::Id),
    WindowClosed(window::Id),
    TypstUpdateChecked(Result<TypstUpdateOutcome, String>),
    TypstInstalled(Result<TypstToolchain, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirtyCloseChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TypstUpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable,
    Installing,
    Failed,
}

#[derive(Debug, Clone)]
struct TypstUpdateOutcome {
    #[allow(dead_code)]
    latest: String,
    newer: bool,
}

#[derive(Debug, Clone)]
enum ClipboardPayload {
    Image(Vec<u8>),
    Text(String),
    Empty,
}

#[derive(Debug, Clone, Copy)]
enum WindowAction {
    Drag,
    Minimize,
    Maximize(bool),
    Close,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let palette = Palette::for_mode(Mode::Light);
        let mut documents = Document::recover_drafts().unwrap_or_default();
        if let Some(path) = STARTUP_FILE.get().cloned().flatten()
            && let Ok(document) = Document::open(&path)
        {
            documents = vec![document];
        } else if documents.is_empty() {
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
        let editor_source = (0, documents[0].session.version());
        let mut app = Self {
            mode: Mode::Light,
            documents,
            active_document: 0,
            editor,
            preview_canvas: PreviewCanvas::new(),
            preview_visible: true,
            drawer: None,
            symbol_picker: false,
            symbol_query: String::new(),
            focus_mode: false,
            pre_focus_preview: true,
            pre_focus_drawer: None,
            compile_error: None,
            export_path: None,
            maximized: false,
            backend: Arc::new(Mutex::new(backend)),
            typst_version,
            latest_generation: Arc::new(AtomicU64::new(0)),
            lsp,
            lsp_pair,
            draft_versions: Arc::new(Mutex::new(HashMap::new())),
            editor_source,
            menu: None,
            recent: Vec::new(),
            command_palette: false,
            command_query: String::new(),
            diagnostics_open: false,
            diagnostics_height: 220.0,
            diagnostic_filter: String::new(),
            diagnostic_selected: 0,
            diagnostics_focused: false,
            about: false,
            diagnostics_drag: None,
            split: 0.55,
            drawer_width: 220.0,
            window_width: 1280.0,
            split_drag: None,
            drawer_drag: None,
            preview_nav_lock: false,
            preferences: Preferences::default(),
            preferences_dialog: PreferencesDialog::default(),
            main_window: None,
            preferences_window: None,
            typst_update: TypstUpdateState::Idle,
            pending_close_tab: None,
        };
        app.apply_preferences();
        if let Some(path) = app.document().path.clone() {
            app.record_recent(path);
        }
        app.sync_lsp();
        let task = app.schedule_compile(Duration::ZERO);
        (
            app,
            Task::batch([task, install_task, Self::poll_diagnostics_task()]),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Shortcut(key, modifiers) => {
                let command = modifiers.command();
                let alt = modifiers.alt();
                let shift = modifiers.shift();
                return match key.as_ref() {
                    Key::Named(Named::Escape) if self.document().find.open => {
                        self.document_mut().find.open = false;
                        self.sync_editor();
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.preferences_dialog.open => {
                        self.preferences_dialog.open = false;
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.command_palette => {
                        self.command_palette = false;
                        self.command_query.clear();
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.menu.is_some() => {
                        self.menu = None;
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.about => {
                        self.about = false;
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.diagnostics_focused => {
                        self.diagnostics_focused = false;
                        self.diagnostics_open = false;
                        Task::none()
                    }
                    Key::Named(Named::Escape) if self.focus_mode => {
                        self.toggle_focus();
                        Task::none()
                    }
                    Key::Named(Named::ArrowUp) if self.diagnostics_focused => {
                        self.diagnostic_selected = self.diagnostic_selected.saturating_sub(1);
                        Task::none()
                    }
                    Key::Named(Named::ArrowDown) if self.diagnostics_focused => {
                        let last = self
                            .document()
                            .session
                            .diagnostics()
                            .len()
                            .saturating_sub(1);
                        self.diagnostic_selected =
                            self.diagnostic_selected.saturating_add(1).min(last);
                        Task::none()
                    }
                    Key::Named(Named::Enter) if self.diagnostics_focused => {
                        self.jump_selected_diagnostic()
                    }
                    Key::Character(value)
                        if command && shift && !alt && value.eq_ignore_ascii_case("m") =>
                    {
                        self.toggle_diagnostics()
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("k") =>
                    {
                        self.command_palette = !self.command_palette;
                        if !self.command_palette {
                            self.command_query.clear();
                        }
                        Task::none()
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("p") =>
                    {
                        self.preview_visible = !self.preview_visible;
                        Task::none()
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("f") =>
                    {
                        return self.open_find(false);
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("h") =>
                    {
                        return self.open_find(true);
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value == "," =>
                    {
                        return self.open_preferences();
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("g") =>
                    {
                        return self.find_step(true);
                    }
                    Key::Named(Named::Enter) if self.document().find.open => {
                        return self.find_step(!shift);
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("w") =>
                    {
                        return self.close_tab(self.active_document);
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("n") =>
                    {
                        self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::NewDocument)))
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("o") =>
                    {
                        self.open_document()
                    }
                    Key::Character(value)
                        if command && !shift && !alt && value.eq_ignore_ascii_case("s") =>
                    {
                        self.save_document(false)
                    }
                    Key::Character(value)
                        if command && alt && !shift && value.eq_ignore_ascii_case("s") =>
                    {
                        self.save_document(true)
                    }
                    Key::Character(value)
                        if command && shift && !alt && value.eq_ignore_ascii_case("l") =>
                    {
                        self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleLabels)))
                    }
                    Key::Character(value)
                        if command && shift && !alt && value.eq_ignore_ascii_case("p") =>
                    {
                        self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleSymbols)))
                    }
                    Key::Character(value)
                        if command && shift && !alt && value.eq_ignore_ascii_case("f") =>
                    {
                        self.toggle_focus();
                        Task::none()
                    }
                    Key::Character("=" | "+") if command && !alt => {
                        self.preview_canvas.zoom_in();
                        self.preview_canvas.invalidate_layout();
                        self.ensure_preview_page_visible()
                    }
                    Key::Character("-") if command && !alt => {
                        self.preview_canvas.zoom_out();
                        self.preview_canvas.invalidate_layout();
                        self.ensure_preview_page_visible()
                    }
                    Key::Character("0") if command && !alt => {
                        self.preview_canvas.reset_zoom();
                        self.preview_canvas.invalidate_layout();
                        self.ensure_preview_page_visible()
                    }
                    _ => Task::none(),
                };
            }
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
                return self.save_document(false);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SaveDocumentAs)) => {
                return self.save_document(true);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleOutline)) => {
                self.drawer =
                    (self.drawer != Some(DrawerMode::Outline)).then_some(DrawerMode::Outline);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleLabels)) => {
                self.drawer =
                    (self.drawer != Some(DrawerMode::Labels)).then_some(DrawerMode::Labels);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::JumpToStructure(offset))) => {
                self.document_mut().session.move_to(offset, false);
                self.sync_editor();
                let caret = self.document().session.selection().caret_offset();
                self.document_mut().preview.follow_caret(caret);
                self.sync_preview();
                return Task::batch([
                    self.ensure_caret_visible(),
                    self.ensure_preview_highlight_visible(),
                ]);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleSymbols)) => {
                self.symbol_picker = !self.symbol_picker;
                if !self.symbol_picker {
                    self.symbol_query.clear();
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SymbolQueryChanged(query))) => {
                self.symbol_query = query;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::InsertSymbol(symbol))) => {
                self.symbol_picker = false;
                self.symbol_query.clear();
                return self.update(Message::Ui(UiMessage::Editor(EditorMessage::Insert(
                    symbol,
                ))));
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleFocus)) => {
                self.toggle_focus();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleTheme)) => {
                self.menu = None;
                self.preferences.theme = match self.preferences.theme {
                    ThemePreference::Light => ThemePreference::Dark,
                    ThemePreference::Dark | ThemePreference::System => ThemePreference::Light,
                };
                self.apply_theme_preference();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ChooseToolchain)) => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose Typst executable")
                            .pick_file()
                            .await
                            .map(|handle| handle.path().to_path_buf())
                    },
                    Message::ToolchainChosen,
                );
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DragWindow)) => {
                return self.window_target(WindowAction::Drag);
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
                self.preview_canvas.invalidate_layout();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomIn)) => {
                self.preview_canvas.zoom_in();
                self.preview_canvas.invalidate_layout();
                return self.ensure_preview_page_visible();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomOut)) => {
                self.preview_canvas.zoom_out();
                self.preview_canvas.invalidate_layout();
                return self.ensure_preview_page_visible();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ZoomReset)) => {
                self.preview_canvas.reset_zoom();
                self.preview_canvas.invalidate_layout();
                return self.ensure_preview_page_visible();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PrevPage)) => {
                if self.document_mut().preview.prev_page() {
                    self.preview_nav_lock = true;
                    self.sync_preview();
                    return self.ensure_preview_page_visible();
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::NextPage)) => {
                if self.document_mut().preview.next_page() {
                    self.preview_nav_lock = true;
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
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseTab(index))) => {
                return self.close_tab(index);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::FindChanged(query))) => {
                self.document_mut().update_find(query);
                if let Some(range) = self.document().current_match() {
                    self.document_mut().session.move_to(range.start, false);
                    self.document_mut().session.move_to(range.end, true);
                    self.sync_editor();
                    return self.ensure_caret_visible();
                }
                self.sync_editor();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ReplaceChanged(value))) => {
                self.document_mut().find.replacement = value;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::FindNext)) => {
                return self.find_step(true);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::FindPrev)) => {
                return self.find_step(false);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleFindCase)) => {
                self.document_mut().find.case_sensitive =
                    !self.document().find.case_sensitive;
                let query = self.document().find.query.clone();
                self.document_mut().update_find(query);
                if let Some(range) = self.document().current_match() {
                    self.document_mut().session.move_to(range.start, false);
                    self.document_mut().session.move_to(range.end, true);
                }
                self.sync_editor();
                return self.ensure_caret_visible();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ReplaceCurrent)) => {
                let replacement = self.document().find.replacement.clone();
                if self.document_mut().replace_current(&replacement) {
                    self.document_mut().refresh_settings();
                    self.sync_editor();
                    self.sync_lsp();
                    return Task::batch([
                        self.ensure_caret_visible(),
                        self.schedule_compile(Duration::from_millis(180)),
                        Self::poll_diagnostics_task(),
                        self.writing_check_task(),
                        self.autosave_task(),
                    ]);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseFind)) => {
                self.document_mut().find.open = false;
                self.sync_editor();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::Menu(id))) => {
                self.menu = Some(id);
                self.command_palette = false;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseMenu)) => {
                self.menu = None;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::MenuAction(action))) => {
                self.menu = None;
                self.command_palette = false;
                self.command_query.clear();
                return self.run_menu_action(action);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleDiagnostics)) => {
                return self.toggle_diagnostics();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseDiagnostics)) => {
                self.diagnostics_open = false;
                self.diagnostics_focused = false;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DiagnosticFilter(query))) => {
                self.diagnostic_filter = query;
                self.diagnostic_selected = 0;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::JumpDiagnostic(offset))) => {
                self.diagnostics_focused = false;
                if let Some(index) = self
                    .diagnostic_listing()
                    .iter()
                    .position(|row| row.offset == offset)
                {
                    self.diagnostic_selected = index;
                }
                return self.jump_diagnostic(offset);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::OpenPreferences)) => {
                return self.open_preferences();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesSection(index))) => {
                self.preferences_dialog.section = PrefsSection::ALL
                    .get(index)
                    .copied()
                    .unwrap_or(PrefsSection::Editor);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesFont(index))) => {
                self.preferences_dialog.draft.editor_font = EditorFont::ALL
                    .get(index)
                    .copied()
                    .unwrap_or(EditorFont::SegoeUi);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesFontSize(value))) => {
                self.preferences_dialog.font_size_text = value.clone();
                if let Ok(size) = value.parse::<f32>() {
                    self.preferences_dialog.draft.editor_font_size = size.clamp(10.0, 28.0);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesToggleSpellcheck)) => {
                self.preferences_dialog.draft.spellcheck =
                    !self.preferences_dialog.draft.spellcheck;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesToggleWordWrap)) => {
                self.preferences_dialog.draft.word_wrap =
                    !self.preferences_dialog.draft.word_wrap;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesToggleLineNumbers)) => {
                self.preferences_dialog.draft.show_line_numbers =
                    !self.preferences_dialog.draft.show_line_numbers;
                self.preferences.show_line_numbers =
                    self.preferences_dialog.draft.show_line_numbers;
                self.editor
                    .set_show_line_numbers(self.preferences.show_line_numbers);
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesTheme(index))) => {
                self.preferences_dialog.draft.theme = match index {
                    1 => ThemePreference::Light,
                    2 => ThemePreference::Dark,
                    _ => ThemePreference::System,
                };
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesTypstPath(value))) => {
                self.preferences_dialog.draft.typst_path_override = value;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesToggleAutosave)) => {
                self.preferences_dialog.draft.autosave =
                    !self.preferences_dialog.draft.autosave;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesToggleInstallUpdates)) => {
                self.preferences_dialog.draft.typst_install_updates =
                    !self.preferences_dialog.draft.typst_install_updates;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesCheckTypstUpdates)) => {
                self.preferences.typst_install_updates =
                    self.preferences_dialog.draft.typst_install_updates;
                return match self.typst_update {
                    TypstUpdateState::UpdateAvailable => self.install_typst_update(),
                    TypstUpdateState::Checking | TypstUpdateState::Installing => Task::none(),
                    _ => self.check_typst_updates(),
                };
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesCancel)) => {
                return self.close_preferences();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::PreferencesApply)) => {
                self.preferences = self.preferences_dialog.draft.clone();
                self.apply_preferences();
                return self.close_preferences();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DiagnosticsDragStart)) => {
                self.diagnostics_drag = Some((None, self.diagnostics_height));
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DiagnosticsDrag(y))) => {
                if let Some((anchor, start)) = self.diagnostics_drag {
                    let anchor = anchor.unwrap_or(y);
                    self.diagnostics_drag = Some((Some(anchor), start));
                    self.diagnostics_height = (start + anchor - y).clamp(160.0, 420.0);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DiagnosticsDragEnd)) => {
                self.diagnostics_drag = None;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CommandQuery(query))) => {
                self.command_query = query;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleCommandPalette)) => {
                self.command_palette = !self.command_palette;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::CloseCommandPalette)) => {
                self.command_palette = false;
                self.command_query.clear();
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::RunPalette)) => {
                if let Some(action) = first_command(&self.command_query) {
                    self.command_palette = false;
                    self.command_query.clear();
                    return self.run_menu_action(action);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DismissAbout)) => {
                self.about = false;
            }
            Message::Ui(UiMessage::Preview(PreviewMessage::Scrolled {
                offset_y,
                viewport_w,
                viewport_h,
            })) => {
                self.preview_canvas
                    .set_viewport(offset_y, viewport_w, viewport_h);
                let page = self.preview_canvas.active_page_for_offset(offset_y);
                if self.preview_nav_lock {
                    if page == self.document().preview.page {
                        self.preview_nav_lock = false;
                    }
                } else {
                    self.document_mut()
                        .preview
                        .set_active_page_from_viewport(page);
                }
                self.sync_preview();
            }
            Message::Ui(UiMessage::Preview(PreviewMessage::JumpToSource(offset))) => {
                self.document_mut().session.move_to(offset, false);
                self.sync_editor();
                return self.ensure_caret_visible();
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
                let text_changed = matches!(
                    &message,
                    EditorMessage::Insert(_)
                        | EditorMessage::Backspace
                        | EditorMessage::Delete
                        | EditorMessage::Cut
                        | EditorMessage::Undo
                        | EditorMessage::Redo
                        | EditorMessage::Complete
                );
                let task = self.update_editor(message);
                if text_changed {
                    self.document_mut().refresh_settings();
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
                        self.writing_check_task(),
                        self.autosave_task(),
                    ])
                } else {
                    Task::batch([task, scroll, preview_scroll])
                };
            }
            Message::Paste(payload) => {
                let text = match payload {
                    ClipboardPayload::Image(png) => {
                        let path = self.document_mut().add_image_asset(png);
                        format!("#image(\"{path}\")")
                    }
                    ClipboardPayload::Text(text) => text,
                    ClipboardPayload::Empty => return Task::none(),
                };
                self.document_mut().session.insert(&text);
                self.document_mut().refresh_settings();
                let query = self.document().find.query.clone();
                if !query.is_empty() {
                    self.document_mut().update_find(query);
                }
                self.sync_editor();
                self.sync_lsp();
                let caret = self.document().session.selection().caret_offset();
                self.document_mut().preview.follow_caret(caret);
                self.sync_preview();
                return Task::batch([
                    self.ensure_caret_visible(),
                    self.ensure_preview_highlight_visible(),
                    self.schedule_compile(Duration::from_millis(180)),
                    Self::poll_diagnostics_task(),
                    self.writing_check_task(),
                    self.autosave_task(),
                ]);
            }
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
                    if let Some(path) = document.path.clone() {
                        self.record_recent(path);
                    }
                    self.add_document(document);
                    return self.schedule_compile(Duration::ZERO);
                }
                Ok(None) => {}
                Err(error) => self.compile_error = Some(error),
            },
            Message::DocumentSaved(Ok(Some(path))) => {
                self.record_recent(path.clone());
                self.document_mut().saved(path);
                self.compile_error = None;
                if let Some(tab) = self.pending_close_tab.take() {
                    return self.finish_close_tab(tab);
                }
            }
            Message::DocumentSaved(Ok(None)) => {
                // Save As cancelled — abort pending close.
                self.pending_close_tab = None;
            }
            Message::DocumentSaved(Err(error)) => {
                self.pending_close_tab = None;
                self.compile_error = Some(error);
            }
            Message::DirtyCloseChoice { tab, choice } => {
                return match choice {
                    DirtyCloseChoice::Cancel => Task::none(),
                    DirtyCloseChoice::Discard => self.finish_close_tab(tab),
                    DirtyCloseChoice::Save => {
                        self.pending_close_tab = Some(tab);
                        if tab != self.active_document {
                            self.select_document(tab);
                        }
                        let force_dialog = self.document().path.is_none();
                        self.save_document(force_dialog)
                    }
                };
            }
            Message::DocumentAutosaved(Ok(path)) => {
                if !path.as_os_str().is_empty() && self.document().path.as_ref() == Some(&path) {
                    self.document_mut().session.mark_clean();
                }
            }
            Message::DocumentAutosaved(Err(error)) => {
                self.compile_error = Some(format!("Autosave failed: {error}"));
            }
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
                return self.apply_toolchain(toolchain);
            }
            Message::ToolchainReady(Err(error)) => {
                self.typst_version = "embedded fallback".into();
                self.compile_error = Some(error);
            }
            Message::ToolchainChosen(Some(path)) => {
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || probe(path, ToolchainSource::Explicit))
                            .await
                            .map_err(|error| format!("toolchain worker failed: {error}"))?
                            .map_err(|error| error.to_string())
                    },
                    Message::ToolchainReady,
                );
            }
            Message::ToolchainChosen(None) => {}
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
                return Self::poll_diagnostics_task();
            }
            Message::WritingChecked {
                draft_id,
                version,
                issues,
            } => {
                if self.document().draft_id == draft_id
                    && self.document().session.version() == version
                {
                    self.document_mut().spelling = issues;
                    self.sync_editor();
                }
            }
            Message::DraftSaved(Ok(())) => {}
            Message::DraftSaved(Err(error)) => {
                self.compile_error = Some(format!("Autosave error: {error}"));
            }
            Message::ClearFlash => self.editor.flash_range(None),
            Message::PollExternalOpen => {
                let paths = shell::take_incoming();
                if paths.is_empty() {
                    return Task::none();
                }
                let mut task = Task::none();
                for path in paths.into_iter().filter(|path| is_openable_document(path)) {
                    let open = Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || Document::open(path))
                                .await
                                .map_err(|error| format!("open worker failed: {error}"))?
                                .map(Some)
                                .map_err(|error| format!("could not open document: {error}"))
                        },
                        |result| Message::DocumentOpened(Box::new(result)),
                    );
                    task = Task::batch([task, open]);
                }
                return task;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SplitDragStart)) => {
                self.split_drag = Some((None, self.split));
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SplitDrag(x))) => {
                if let Some((anchor, start)) = self.split_drag {
                    let anchor = anchor.unwrap_or(x);
                    self.split_drag = Some((Some(anchor), start));
                    let width = self.split_content_width();
                    let delta = (x - anchor) / width;
                    self.split = self.clamp_split(start + delta);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::SplitDragEnd)) => {
                self.split_drag = None;
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DrawerEdgeStart)) => {
                self.drawer_drag = Some((None, self.drawer_width));
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DrawerEdge(x))) => {
                if let Some((anchor, start)) = self.drawer_drag {
                    let anchor = anchor.unwrap_or(x);
                    self.drawer_drag = Some((Some(anchor), start));
                    self.drawer_width = (start + (x - anchor)).clamp(160.0, 380.0);
                }
            }
            Message::Ui(UiMessage::Chrome(ChromeMessage::DrawerEdgeEnd)) => {
                self.drawer_drag = None;
            }
            Message::Resized(size) => {
                self.window_width = size.width.max(1.0);
                self.split = self.clamp_split(self.split);
            }
            Message::MainWindowOpened(id) => {
                self.main_window = Some(id);
            }
            Message::PreferencesWindowOpened(id) => {
                self.preferences_window = Some(id);
            }
            Message::WindowClosed(id) => {
                if self.preferences_window == Some(id) {
                    self.preferences_window = None;
                    self.preferences_dialog.open = false;
                    return Task::none();
                }
                return iced::exit();
            }
            Message::TypstUpdateChecked(Ok(outcome)) => {
                self.typst_update = if outcome.newer {
                    TypstUpdateState::UpdateAvailable
                } else {
                    TypstUpdateState::UpToDate
                };
                if outcome.newer && self.preferences.typst_install_updates {
                    return self.install_typst_update();
                }
            }
            Message::TypstUpdateChecked(Err(error)) => {
                self.typst_update = TypstUpdateState::Failed;
                self.compile_error = Some(error);
            }
            Message::TypstInstalled(Ok(toolchain)) => {
                self.typst_update = TypstUpdateState::Idle;
                return self.apply_toolchain(toolchain);
            }
            Message::TypstInstalled(Err(error)) => {
                self.typst_update = TypstUpdateState::Failed;
                self.compile_error = Some(error);
            }
        }
        Task::none()
    }

    fn update_editor(&mut self, message: EditorMessage) -> Task<Message> {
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
            EditorMessage::SelectNextOccurrence => {
                self.document_mut().session.select_next_occurrence();
            }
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
            EditorMessage::Paste => {
                return Task::perform(
                    async {
                        tokio::task::spawn_blocking(read_clipboard)
                            .await
                            .unwrap_or(ClipboardPayload::Empty)
                    },
                    Message::Paste,
                );
            }
            EditorMessage::Complete => {
                let text = self.document().session.buffer().as_text();
                let offset = self.document().session.selection().caret_offset();
                if let Some(completion) = typheme_editor::completions(&text, offset)
                    .into_iter()
                    .next()
                {
                    let chars: Vec<char> = text.chars().collect();
                    let mut start = offset.min(chars.len());
                    while start > 0
                        && (chars[start - 1].is_alphanumeric()
                            || matches!(chars[start - 1], '#' | '@' | '_'))
                    {
                        start -= 1;
                    }
                    self.document_mut().session.select(
                        start,
                        typheme_editor::Caret::new(offset, typheme_editor::Affinity::After),
                    );
                    self.document_mut().session.insert(completion.insert);
                }
            }
            EditorMessage::OpenFind => {
                return self.open_find(false);
            }
            EditorMessage::OpenDocument => {
                return self.open_document();
            }
            EditorMessage::SaveDocument => {
                return self.save_document(false);
            }
            EditorMessage::Scrolled { .. } => {}
        }
        Task::none()
    }

    fn sync_editor(&mut self) {
        let version = self.document().session.version();
        let source = (self.active_document, version);
        let selection = self.document().session.selection();
        let occurrence_ranges = self.document().session.occurrence_ranges();
        let diagnostics = self.document().session.diagnostics().to_vec();
        let spelling = self
            .document()
            .spelling
            .iter()
            .map(|issue| issue.range.clone())
            .collect::<Vec<_>>();
        let find_matches = self.document().find.matches.clone();
        if self.editor_source != source {
            let text = self.document().session.buffer().as_text();
            self.editor
                .set_document(text, selection, &diagnostics, &spelling, &find_matches);
            self.editor_source = source;
        } else {
            self.editor
                .set_overlays(selection, &diagnostics, &spelling, &find_matches);
        }
        self.editor.set_occurrence_ranges(&occurrence_ranges);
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
        if self.document().preview.mode.is_frozen() {
            return Task::none();
        }
        let Some(offset_y) = self
            .preview_canvas
            .scroll_offset_for_page(self.document().preview.page)
        else {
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

    fn writing_check_task(&self) -> Task<Message> {
        if !self.preferences.spellcheck {
            return Task::none();
        }
        let draft_id = self.document().draft_id.clone();
        let version = self.document().session.version();
        let text = self.document().session.buffer().as_text();
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(280)).await;
                let issues =
                    tokio::task::spawn_blocking(move || typheme_editor::spellcheck(&text).1)
                        .await
                        .unwrap_or_default();
                (draft_id, version, issues)
            },
            |(draft_id, version, issues)| Message::WritingChecked {
                draft_id,
                version,
                issues,
            },
        )
    }

    fn close_tab(&mut self, index: usize) -> Task<Message> {
        if index >= self.documents.len() {
            return Task::none();
        }
        let dirty = self.documents[index].session.buffer().is_dirty();
        if !dirty {
            return self.finish_close_tab(index);
        }
        let name = self.documents[index]
            .path
            .as_deref()
            .and_then(std::path::Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled.typ")
            .to_owned();
        Task::perform(
            async move {
                let result = rfd::AsyncMessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("Typheme")
                    .set_description(format!("Do you want to save changes to {name}?"))
                    .set_buttons(rfd::MessageButtons::YesNoCancel)
                    .show()
                    .await;
                map_dirty_close_result(result)
            },
            move |choice| Message::DirtyCloseChoice { tab: index, choice },
        )
    }

    fn finish_close_tab(&mut self, index: usize) -> Task<Message> {
        if index >= self.documents.len() {
            return Task::none();
        }
        let _ = self.documents[index].remove_draft();
        self.documents.remove(index);
        if self.documents.is_empty() {
            self.documents.push(Document::untitled());
            self.active_document = 0;
        } else if self.active_document >= self.documents.len() {
            self.active_document = self.documents.len() - 1;
        } else if index < self.active_document {
            self.active_document -= 1;
        }
        self.pending_close_tab = None;
        self.sync_editor();
        self.sync_preview();
        self.sync_lsp();
        self.schedule_compile(Duration::ZERO)
    }

    fn autosave_task(&self) -> Task<Message> {
        if !self.preferences.autosave {
            return Task::none();
        }
        let document = self.document();
        if !document.session.buffer().is_dirty() {
            return Task::none();
        }
        // Preferences autosave flushes existing on-disk files only.
        if should_autosave_to_disk(true, document.path.is_some())
            && let Some(path) = document.path.clone()
        {
            let text = document.session.buffer().as_text();
            let assets = document.assets.clone();
            let version = document.session.version();
            let id = document.draft_id.clone();
            let versions = Arc::clone(&self.draft_versions);
            if let Ok(mut latest) = versions.lock() {
                latest.insert(id.clone(), version);
            }
            return Task::perform(
                async move {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let is_latest = versions
                        .lock()
                        .ok()
                        .and_then(|latest| latest.get(&id).copied())
                        == Some(version);
                    if !is_latest {
                        return Err("superseded".into());
                    }
                    let payload = document::SavePayload { path, text, assets };
                    tokio::task::spawn_blocking(move || payload.write())
                        .await
                        .map_err(|error| format!("autosave worker failed: {error}"))?
                        .map_err(|error| error.to_string())
                },
                |result| match result {
                    Ok(path) => Message::DocumentAutosaved(Ok(path)),
                    Err(error) if error == "superseded" => {
                        Message::DocumentAutosaved(Ok(PathBuf::new()))
                    }
                    Err(error) => Message::DocumentAutosaved(Err(error)),
                },
            );
        }
        // Untitled: never flush to a user path; keep a crash-recovery draft only.
        let payload = document.draft_payload();
        let version = document.session.version();
        let id = payload.id.clone();
        let versions = Arc::clone(&self.draft_versions);
        if let Ok(mut latest) = versions.lock() {
            latest.insert(id.clone(), version);
        }
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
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
        let assets = self.document().assets.clone();
        let backend = Arc::clone(&self.backend);
        let latest_generation = Arc::clone(&self.latest_generation);
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        tokio::task::spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if latest_generation.load(Ordering::Acquire) != generation {
                let _ = tx.unbounded_send(Ok(PreviewEvent {
                    generation,
                    pages: Vec::new(),
                    diagnostics: Vec::new(),
                    source_regions: Vec::new(),
                }));
                return;
            }
            let tx_partial = tx.clone();
            let result = tokio::task::spawn_blocking(move || {
                let mut guard = backend
                    .lock()
                    .map_err(|_| "Typst backend lock was poisoned".to_owned())?;
                guard
                    .compile_preview_progressive(
                        CompileReq {
                            source,
                            generation,
                            assets,
                        },
                        |partial| {
                            if latest_generation.load(Ordering::Acquire) == generation {
                                let _ = tx_partial.unbounded_send(Ok(partial));
                            }
                        },
                    )
                    .map_err(|error| error.to_string())
            })
            .await
            .map_err(|error| format!("preview worker failed: {error}"));
            match result {
                Ok(Ok(event)) => {
                    let _ = tx.unbounded_send(Ok(event));
                }
                Ok(Err(error)) | Err(error) => {
                    let _ = tx.unbounded_send(Err(error));
                }
            }
        });
        Task::run(
            rx.map(Message::PreviewCompiled),
            |message| message,
        )
    }

    fn export_pdf(&self) -> Task<Message> {
        let source = self.document().session.buffer().as_text();
        let assets = self.document().assets.clone();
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
                        .export_pdf(ExportReq {
                            source,
                            dest,
                            assets,
                        })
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

    fn save_document(&self, force_dialog: bool) -> Task<Message> {
        let current_path = (!force_dialog)
            .then(|| self.document().path.clone())
            .flatten();
        let text = self.document().session.buffer().as_text();
        let assets = self.document().assets.clone();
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
                let payload = document::SavePayload { path, text, assets };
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

    fn toggle_focus(&mut self) {
        if self.focus_mode {
            self.focus_mode = false;
            self.preview_visible = self.pre_focus_preview;
            self.drawer = self.pre_focus_drawer;
        } else {
            self.pre_focus_preview = self.preview_visible;
            self.pre_focus_drawer = self.drawer;
            self.focus_mode = true;
            self.preview_visible = false;
            self.drawer = None;
            self.symbol_picker = false;
            self.command_palette = false;
            self.diagnostics_open = false;
            self.diagnostics_focused = false;
            self.menu = None;
        }
    }

    fn toggle_diagnostics(&mut self) -> Task<Message> {
        self.diagnostics_open = !self.diagnostics_open;
        // Keep editor keyboard live while the drawer is open; only arrow/Enter
        // routing uses diagnostics_focused after the user focuses the list.
        if !self.diagnostics_open {
            self.diagnostics_focused = false;
        }
        self.menu = None;
        Task::none()
    }

    fn split_content_width(&self) -> f32 {
        let inset = SPACE_WINDOW_INSET * 2.0;
        let drawer = if self.drawer.is_some() && !self.focus_mode {
            self.drawer_width + 6.0
        } else {
            0.0
        };
        (self.window_width - inset - drawer).max(PANE_MIN * 2.0)
    }

    fn clamp_split(&self, split: f32) -> f32 {
        let width = self.split_content_width();
        let min_ratio = (PANE_MIN / width).clamp(0.2, 0.45);
        let max_ratio = (1.0 - min_ratio).clamp(0.55, 0.8);
        split.clamp(min_ratio, max_ratio)
    }

    fn apply_toolchain(&mut self, toolchain: TypstToolchain) -> Task<Message> {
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
                Task::batch([
                    self.schedule_compile(Duration::ZERO),
                    Self::poll_diagnostics_task(),
                ])
            }
            Err(error) => {
                self.compile_error = Some(error.to_string());
                Task::none()
            }
        }
    }

    fn check_typst_updates(&mut self) -> Task<Message> {
        self.typst_update = TypstUpdateState::Checking;
        let current = self.typst_version.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    latest_release_version().map(|latest| {
                        let newer = version_is_newer(&latest, &current);
                        TypstUpdateOutcome { latest, newer }
                    })
                })
                .await
                .map_err(|error| format!("update check worker failed: {error}"))?
                .map_err(|error| error.to_string())
            },
            Message::TypstUpdateChecked,
        )
    }

    fn install_typst_update(&mut self) -> Task<Message> {
        self.typst_update = TypstUpdateState::Installing;
        let root = DiscoveryOptions::default().managed_root;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || install_latest(&root))
                    .await
                    .map_err(|error| format!("install worker failed: {error}"))?
                    .map_err(|error| error.to_string())
            },
            Message::TypstInstalled,
        )
    }

    fn jump_selected_diagnostic(&mut self) -> Task<Message> {
        let rows = self.diagnostic_listing();
        let Some(row) = rows.get(self.diagnostic_selected) else {
            return Task::none();
        };
        let offset = row.offset;
        self.jump_diagnostic(offset)
    }

    fn jump_diagnostic(&mut self, offset: usize) -> Task<Message> {
        let text = self.document().session.buffer().as_text();
        let chars: Vec<char> = text.chars().collect();
        let offset = offset.min(chars.len());
        let range = self
            .document()
            .session
            .diagnostics()
            .iter()
            .find(|diagnostic| diagnostic.range.start == offset || diagnostic.range.contains(&offset))
            .map(|diagnostic| {
                let start = diagnostic.range.start.min(chars.len());
                let end = diagnostic.range.end.min(chars.len()).max(start + 1);
                start..end
            })
            .unwrap_or_else(|| {
                let mut start = offset;
                while start > 0 && chars[start - 1] != '\n' {
                    start -= 1;
                }
                let mut end = offset;
                while end < chars.len() && chars[end] != '\n' {
                    end += 1;
                }
                start..end.max(start + 1)
            });
        self.document_mut().session.move_to(range.start, false);
        self.sync_editor();
        self.editor.flash_range(Some((range.start, range.end)));
        let caret = self.document().session.selection().caret_offset();
        if !self.document().preview.mode.is_frozen() {
            self.document_mut().preview.follow_caret(caret);
            self.sync_preview();
        }
        self.diagnostics_focused = false;
        let scroll = self
            .editor
            .scroll_offset_for_flash(range.clone())
            .map(|offset_y| {
                operation::scroll_to(
                    Id::new(EDITOR_SCROLL_ID),
                    AbsoluteOffset {
                        x: None,
                        y: Some(offset_y),
                    },
                )
            })
            .unwrap_or_else(Task::none);
        Task::batch([
            scroll,
            self.ensure_caret_visible(),
            self.ensure_preview_highlight_visible(),
            Task::perform(
                async {
                    tokio::time::sleep(Duration::from_millis(450)).await;
                },
                |()| Message::ClearFlash,
            ),
        ])
    }

    fn diagnostic_listing(&self) -> Vec<DiagRow> {
        let text = self.document().session.buffer().as_text();
        let file = self
            .document()
            .path
            .as_deref()
            .and_then(std::path::Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled.typ");
        typheme_editor::list_diagnostics(text.as_str(), self.document().session.diagnostics())
            .into_iter()
            .map(|row| DiagRow {
                error: row.severity == typheme_editor::DiagnosticSeverity::Error,
                message: row.message,
                location: format!("{file}:{}", row.line),
                offset: row.offset,
            })
            .collect()
    }

    fn open_find(&mut self, replace: bool) -> Task<Message> {
        self.document_mut().find.open = true;
        if replace && self.document().find.replacement.is_empty() {
            // Keep replacement empty; bar shows both fields.
        }
        let selected = self.document().session.selection().range();
        if selected.start != selected.end {
            let text = self.document().session.buffer().as_text();
            let chars: Vec<char> = text.chars().collect();
            if selected.end <= chars.len() {
                let query: String = chars[selected.start..selected.end].iter().collect();
                if !query.contains('\n') {
                    self.document_mut().update_find(query);
                }
            }
        }
        self.sync_editor();
        operation::focus(Id::new("typheme-find-input"))
    }

    fn open_preferences(&mut self) -> Task<Message> {
        self.menu = None;
        self.command_palette = false;
        self.preferences_dialog.open_with(&self.preferences);
        if let Some(id) = self.preferences_window {
            return window::gain_focus(id);
        }
        let (id, open) = window::open(window::Settings {
            size: Size::new(880.0, 640.0),
            min_size: Some(Size::new(720.0, 480.0)),
            position: window::Position::Centered,
            decorations: true,
            icon: window_icon(),
            ..window::Settings::default()
        });
        self.preferences_window = Some(id);
        open.map(Message::PreferencesWindowOpened)
    }

    fn close_preferences(&mut self) -> Task<Message> {
        self.preferences_dialog.open = false;
        let Some(id) = self.preferences_window.take() else {
            return Task::none();
        };
        window::close(id)
    }

    fn find_step(&mut self, forward: bool) -> Task<Message> {
        if !self.document().find.open {
            self.document_mut().find.open = true;
        }
        let range = if forward {
            self.document_mut().next_match()
        } else {
            self.document_mut().prev_match()
        };
        let Some(range) = range else {
            self.sync_editor();
            return Task::none();
        };
        self.document_mut().session.move_to(range.start, false);
        self.document_mut().session.move_to(range.end, true);
        self.sync_editor();
        self.ensure_caret_visible()
    }

    fn apply_theme_preference(&mut self) {
        self.mode = match self.preferences.theme {
            ThemePreference::Light => Mode::Light,
            ThemePreference::Dark => Mode::Dark,
            ThemePreference::System => {
                // Session default: prefer light until an OS probe lands.
                Mode::Light
            }
        };
        self.editor
            .set_color(Palette::for_mode(self.mode).text_primary);
        self.editor.set_palette(Palette::for_mode(self.mode));
    }

    fn apply_preferences(&mut self) {
        self.apply_theme_preference();
        self.editor
            .set_font_family(self.preferences.editor_font.family_name());
        self.editor
            .set_font_size(self.preferences.editor_font_size);
        self.editor
            .set_line_height_ratio(self.preferences.line_height);
        self.editor
            .set_show_line_numbers(self.preferences.show_line_numbers);
        if self.preferences.preview_fit_width {
            self.preview_canvas.reset_zoom();
            self.preview_canvas.invalidate_layout();
        }
        if !self.preferences.spellcheck {
            self.document_mut().spelling.clear();
            self.sync_editor();
        }
    }

    fn record_recent(&mut self, path: PathBuf) {
        self.recent.retain(|existing| existing != &path);
        shell::note_recent(&path);
        self.recent.insert(0, path);
        self.recent.truncate(8);
    }

    fn run_menu_action(&mut self, action: ChromeAction) -> Task<Message> {
        match action {
            ChromeAction::New => {
                self.add_document(Document::untitled());
                self.schedule_compile(Duration::ZERO)
            }
            ChromeAction::Open => self.open_document(),
            ChromeAction::OpenRecent(index) => {
                let Some(path) = self.recent.get(index).cloned() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || Document::open(path))
                            .await
                            .map_err(|error| format!("open worker failed: {error}"))?
                            .map(Some)
                            .map_err(|error| format!("could not open document: {error}"))
                    },
                    |result| Message::DocumentOpened(Box::new(result)),
                )
            }
            ChromeAction::Save => self.save_document(false),
            ChromeAction::SaveAs => self.save_document(true),
            ChromeAction::Close => self.close_tab(self.active_document),
            ChromeAction::ExportPdf => self.export_pdf(),
            ChromeAction::Exit => self.window_target(WindowAction::Close),
            ChromeAction::Undo => self.update(Message::Ui(UiMessage::Editor(EditorMessage::Undo))),
            ChromeAction::Redo => self.update(Message::Ui(UiMessage::Editor(EditorMessage::Redo))),
            ChromeAction::Cut => self.update(Message::Ui(UiMessage::Editor(EditorMessage::Cut))),
            ChromeAction::Copy => self.update(Message::Ui(UiMessage::Editor(EditorMessage::Copy))),
            ChromeAction::Paste => {
                self.update(Message::Ui(UiMessage::Editor(EditorMessage::Paste)))
            }
            ChromeAction::Find | ChromeAction::Replace => self.open_find(matches!(
                action,
                ChromeAction::Replace
            )),
            ChromeAction::Preferences => self.open_preferences(),
            ChromeAction::SelectAll => {
                self.update(Message::Ui(UiMessage::Editor(EditorMessage::SelectAll)))
            }
            ChromeAction::TogglePreview => {
                self.preview_visible = !self.preview_visible;
                Task::none()
            }
            ChromeAction::ToggleOutline => {
                self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleOutline)))
            }
            ChromeAction::ToggleLabels => {
                self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleLabels)))
            }
            ChromeAction::ToggleDiagnostics => self.toggle_diagnostics(),
            ChromeAction::ToggleLineNumbers => {
                self.preferences.show_line_numbers = !self.preferences.show_line_numbers;
                self.preferences_dialog.draft.show_line_numbers =
                    self.preferences.show_line_numbers;
                self.editor
                    .set_show_line_numbers(self.preferences.show_line_numbers);
                Task::none()
            }
            ChromeAction::ZoomIn => {
                self.preview_canvas.zoom_in();
                self.preview_canvas.invalidate_layout();
                self.ensure_preview_page_visible()
            }
            ChromeAction::ZoomOut => {
                self.preview_canvas.zoom_out();
                self.preview_canvas.invalidate_layout();
                self.ensure_preview_page_visible()
            }
            ChromeAction::ZoomFit => {
                self.preview_canvas.reset_zoom();
                self.preview_canvas.invalidate_layout();
                self.ensure_preview_page_visible()
            }
            ChromeAction::ZoomActual => {
                self.preview_canvas.zoom_actual_size();
                self.preview_canvas.invalidate_layout();
                self.ensure_preview_page_visible()
            }
            ChromeAction::ToggleFocus => {
                self.toggle_focus();
                Task::none()
            }
            ChromeAction::InsertSymbol => {
                self.update(Message::Ui(UiMessage::Chrome(ChromeMessage::ToggleSymbols)))
            }
            ChromeAction::TypstDocs => {
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", "https://typst.app/docs"])
                    .spawn();
                Task::none()
            }
            ChromeAction::About => {
                self.about = true;
                Task::none()
            }
        }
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

    fn window_target(&self, action: WindowAction) -> Task<Message> {
        window::oldest().map(move |id| Message::WindowTarget(action, id))
    }

    fn view(&self, window: window::Id) -> Element<'_, Message> {
        if self.preferences_window == Some(window) {
            return typheme_ui::preferences_window(&self.preferences_chrome()).map(Message::Ui);
        }
        self.editor_view()
    }

    fn editor_view(&self) -> Element<'_, Message> {
        let find_state = &self.document().find;
        let find = find_state.open.then(|| {
            find_bar(
                &find_state.query,
                &find_state.replacement,
                find_state.current,
                find_state.matches.len(),
                find_state.case_sensitive,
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
            let settings = &self.document().settings;
            let lang = settings.language.as_deref().unwrap_or("HE/EN");
            let direction = match settings.direction {
                typheme_editor::TextDirection::Ltr => "ltr",
                typheme_editor::TextDirection::Rtl => "rtl",
                typheme_editor::TextDirection::Auto => "auto",
            };
            format!(
                "{lang} · {direction} · Typst {} · {}",
                self.typst_version, self.lsp_pair
            )
        };
        let rows = self.diagnostic_listing();
        let error_count = rows.iter().filter(|row| row.error).count();
        let warning_count = rows.len() - error_count;
        self.editor
            .set_keyboard_enabled(!self.diagnostics_focused && !self.command_palette);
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
                drawer: self.drawer,
                headings: self
                    .document()
                    .structure
                    .headings
                    .iter()
                    .map(|heading| (heading.level, heading.title.clone(), heading.offset))
                    .collect(),
                labels: self
                    .document()
                    .structure
                    .labels
                    .iter()
                    .map(|label| (label.name.clone(), label.offset))
                    .collect(),
                symbol_picker: self.symbol_picker,
                symbol_query: self.symbol_query.clone(),
                focus_mode: self.focus_mode,
                document_title: self.document().title(),
                menu: self.menu,
                recent: self
                    .recent
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
                command_palette: self.command_palette,
                command_query: self.command_query.clone(),
                diagnostics_open: self.diagnostics_open,
                diagnostics_height: self.diagnostics_height,
                diagnostic_rows: rows,
                diagnostic_filter: self.diagnostic_filter.clone(),
                diagnostic_selected: self.diagnostic_selected,
                error_count,
                warning_count,
                about: self.about,
                split: self.split,
                drawer_width: self.drawer_width,
                preferences_open: self.preferences_dialog.open,
                preferences_section: PrefsSection::ALL
                    .iter()
                    .position(|section| *section == self.preferences_dialog.section)
                    .unwrap_or(0),
                preferences_font: EditorFont::ALL
                    .iter()
                    .position(|font| *font == self.preferences_dialog.draft.editor_font)
                    .unwrap_or(0),
                preferences_font_size: self.preferences_dialog.font_size_text.clone(),
                preferences_spellcheck: self.preferences_dialog.draft.spellcheck,
                preferences_word_wrap: self.preferences_dialog.draft.word_wrap,
                preferences_show_line_numbers: self.preferences.show_line_numbers,
                preferences_theme: match self.preferences_dialog.draft.theme {
                    ThemePreference::System => 0,
                    ThemePreference::Light => 1,
                    ThemePreference::Dark => 2,
                },
                preferences_typst_path: self
                    .preferences_dialog
                    .draft
                    .typst_path_override
                    .clone(),
                preferences_autosave: self.preferences_dialog.draft.autosave,
                preferences_typst_version: self.typst_version.clone(),
                preferences_install_updates: self.preferences_dialog.draft.typst_install_updates,
                preferences_typst_update: match self.typst_update {
                    TypstUpdateState::Idle => TypstUpdateUi::Idle,
                    TypstUpdateState::Checking => TypstUpdateUi::Checking,
                    TypstUpdateState::UpToDate => TypstUpdateUi::UpToDate,
                    TypstUpdateState::UpdateAvailable => TypstUpdateUi::UpdateAvailable,
                    TypstUpdateState::Installing => TypstUpdateUi::Installing,
                    TypstUpdateState::Failed => TypstUpdateUi::Failed,
                },
                find_case_sensitive: self.document().find.case_sensitive,
            },
            self.editor.view(),
            self.preview_canvas.view(),
            find,
        )
        .map(Message::Ui)
    }

    fn preferences_chrome(&self) -> Chrome {
        use typheme_preview::FollowMode;
        Chrome {
            palette: Palette::for_mode(self.mode),
            tabs: Vec::new(),
            active_tab: 0,
            preview_visible: false,
            follow: FollowMode::Live,
            page: 1,
            page_count: 1,
            zoom_percent: 100,
            status: String::new(),
            drawer: None,
            headings: Vec::new(),
            labels: Vec::new(),
            symbol_picker: false,
            symbol_query: String::new(),
            focus_mode: false,
            document_title: "Preferences".into(),
            menu: None,
            recent: Vec::new(),
            command_palette: false,
            command_query: String::new(),
            diagnostics_open: false,
            diagnostics_height: 220.0,
            diagnostic_rows: Vec::new(),
            diagnostic_filter: String::new(),
            diagnostic_selected: 0,
            error_count: 0,
            warning_count: 0,
            about: false,
            split: 0.55,
            drawer_width: 220.0,
            preferences_open: true,
            preferences_section: PrefsSection::ALL
                .iter()
                .position(|section| *section == self.preferences_dialog.section)
                .unwrap_or(0),
            preferences_font: EditorFont::ALL
                .iter()
                .position(|font| *font == self.preferences_dialog.draft.editor_font)
                .unwrap_or(0),
            preferences_font_size: self.preferences_dialog.font_size_text.clone(),
            preferences_spellcheck: self.preferences_dialog.draft.spellcheck,
            preferences_word_wrap: self.preferences_dialog.draft.word_wrap,
            preferences_show_line_numbers: self.preferences_dialog.draft.show_line_numbers,
            preferences_theme: match self.preferences_dialog.draft.theme {
                ThemePreference::System => 0,
                ThemePreference::Light => 1,
                ThemePreference::Dark => 2,
            },
            preferences_typst_path: self
                .preferences_dialog
                .draft
                .typst_path_override
                .clone(),
            preferences_autosave: self.preferences_dialog.draft.autosave,
            preferences_typst_version: self.typst_version.clone(),
            preferences_install_updates: self.preferences_dialog.draft.typst_install_updates,
            preferences_typst_update: match self.typst_update {
                TypstUpdateState::Idle => TypstUpdateUi::Idle,
                TypstUpdateState::Checking => TypstUpdateUi::Checking,
                TypstUpdateState::UpToDate => TypstUpdateUi::UpToDate,
                TypstUpdateState::UpdateAvailable => TypstUpdateUi::UpdateAvailable,
                TypstUpdateState::Installing => TypstUpdateUi::Installing,
                TypstUpdateState::Failed => TypstUpdateUi::Failed,
            },
            find_case_sensitive: false,
        }
    }

    fn title(&self, window: window::Id) -> String {
        if self.preferences_window == Some(window) {
            "Preferences — Typheme".into()
        } else {
            format!("Typheme — {}", self.document().title())
        }
    }

    fn theme(&self, _window: window::Id) -> Option<Theme> {
        Some(iced_theme(self.mode))
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::event::listen_with(|event, _status, _window| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                    Some(Message::Shortcut(key, modifiers))
                }
                iced::Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
                _ => None,
            }),
            window::close_requests().map(Message::WindowClosed),
            iced::time::every(Duration::from_millis(250)).map(|_| Message::PollExternalOpen),
        ])
    }
}

fn map_dirty_close_result(result: rfd::MessageDialogResult) -> DirtyCloseChoice {
    match result {
        rfd::MessageDialogResult::Yes => DirtyCloseChoice::Save,
        rfd::MessageDialogResult::No => DirtyCloseChoice::Discard,
        _ => DirtyCloseChoice::Cancel,
    }
}

fn should_autosave_to_disk(autosave_enabled: bool, has_path: bool) -> bool {
    autosave_enabled && has_path
}

fn version_is_newer(latest: &str, current: &str) -> bool {
    let parse = |value: &str| -> Vec<u64> {
        value
            .trim()
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    let latest = parse(latest);
    let current = parse(current);
    latest > current
}

fn read_clipboard() -> ClipboardPayload {
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return ClipboardPayload::Empty;
    };
    if let Ok(image) = clipboard.get_image() {
        let mut png = Vec::new();
        let encoded = (|| -> Result<(), png::EncodingError> {
            let mut encoder = png::Encoder::new(&mut png, image.width as u32, image.height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(image.bytes.as_ref())
        })();
        if encoded.is_ok() {
            return ClipboardPayload::Image(png);
        }
    }
    clipboard
        .get_text()
        .map(ClipboardPayload::Text)
        .unwrap_or(ClipboardPayload::Empty)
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
                assets: Vec::new(),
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
                assets: Vec::new(),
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
                assets: Vec::new(),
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
                assets: Vec::new(),
            })
            .expect("second preview");
        assert!(!state.apply_compile(second));
        assert_eq!(state.pages[0].png, held);

        let dest = std::env::temp_dir().join(format!("typheme-m1-real-{}.pdf", std::process::id()));
        backend
            .export_pdf(ExportReq {
                source: "= PDF\nשלום".into(),
                dest: dest.clone(),
                assets: Vec::new(),
            })
            .expect("real PDF");
        assert!(
            std::fs::read(&dest)
                .expect("read PDF")
                .starts_with(b"%PDF-")
        );
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn directory_paths_are_not_openable_documents() {
        let cwd = std::env::current_dir().expect("cwd");
        assert!(!is_openable_document(&cwd));
        assert!(!is_openable_document(std::path::Path::new(".")));
        assert!(!is_openable_document(std::path::Path::new("readme.md")));
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/bilingual-article.typ");
        assert!(
            is_openable_document(&sample),
            "expected sample typ file to be openable: {}",
            sample.display()
        );
    }

    #[test]
    fn dirty_close_maps_dialog_buttons() {
        assert_eq!(
            map_dirty_close_result(rfd::MessageDialogResult::Yes),
            DirtyCloseChoice::Save
        );
        assert_eq!(
            map_dirty_close_result(rfd::MessageDialogResult::No),
            DirtyCloseChoice::Discard
        );
        assert_eq!(
            map_dirty_close_result(rfd::MessageDialogResult::Cancel),
            DirtyCloseChoice::Cancel
        );
    }

    #[test]
    fn autosave_targets_existing_paths_only() {
        assert!(should_autosave_to_disk(true, true));
        assert!(!should_autosave_to_disk(true, false));
        assert!(!should_autosave_to_disk(false, true));
        assert!(!should_autosave_to_disk(false, false));
    }

    #[test]
    fn embedded_preview_resolves_pasted_image_assets() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("PNG header");
            writer
                .write_image_data(&[0x0f, 0x5c, 0x61, 0xff])
                .expect("PNG pixel");
        }
        let mut backend = InProcessBackend::default();
        let event = backend
            .compile_preview(CompileReq {
                source: "#image(\"assets/pixel.png\", width: 12pt)".into(),
                generation: 1,
                assets: vec![typheme_typst::AssetFile {
                    path: "assets/pixel.png".into(),
                    bytes: png_bytes,
                }],
            })
            .expect("embedded asset preview");
        assert!(!event.pages.is_empty());
    }
}
