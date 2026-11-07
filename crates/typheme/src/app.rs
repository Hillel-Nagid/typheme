//! Document session and commands. The Rune view in `view` paints this state.
//!
//! Async work (compile, save, toolchain) posts [`Note`]s that `poll` applies on
//! the UI thread. The editor buffer itself stays on ropey + cosmic-text.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rune::{Drag, FileDialogOptions, Key, KeyEvent, Phase, Pixels, TextEdit, Tx, Waker};
use typheme_editor::{Caret, Completion, StructureIndex, VisualDirection};
use typheme_preview::SourceRegion;
use typheme_typst::{
    CompileReq, DiscoveryOptions, ExportReq, InProcessBackend, PreviewEvent, ProductionBackend,
    SidecarBackend, ToolchainSource, TypstBackend, TypstToolchain, discover, install_latest,
    latest_release_version, probe,
};
use typheme_ui::{
    Command, EditorSurface, Mode, Palette, PreviewModel, line_range_at, word_range_at,
};

use crate::document::{Document, DraftPayload, SavePayload};
use crate::lsp::LspClient;
use crate::prefs::{Preferences, resolve_dark, system_prefers_dark};
use crate::prefs_window::{self, PrefsCommand, PrefsSnapshot};
use crate::shell;

pub const SAMPLE_TEXT: &str = include_str!("../../../samples/bilingual-article.typ");

pub struct App {
    pub mode: Mode,
    pub documents: Vec<Document>,
    pub active: usize,
    pub editor: Rc<EditorSurface>,
    pub window_mark: Pixels,
    pub preview: Rc<std::cell::RefCell<PreviewModel>>,
    pub pages: Vec<PageImage>,
    pub preview_visible: bool,
    pub drawer: Option<Drawer>,
    /// Typst and symbol completions for the caret. Empty hides the popup.
    pub completions: Vec<Completion>,
    pub completion_index: usize,
    /// True from the moment a compile is requested until a result arrives.
    pub preview_busy: bool,
    pub focus_mode: bool,
    pre_focus_preview: bool,
    pre_focus_drawer: Option<Drawer>,
    pub compile_error: Option<String>,
    pub export_path: Option<PathBuf>,
    backend: Arc<Mutex<ProductionBackend>>,
    pub typst_version: String,
    latest_generation: Arc<AtomicU64>,
    /// Newest unsaved buffer a live compile should write. An in-flight
    /// snapshot must not stay on a partial `#p` once this moves on.
    pending_compile: Arc<Mutex<Option<PendingCompile>>>,
    lsp: Arc<Mutex<Option<LspClient>>>,
    /// LSP, preview follow, and compile scheduling. The key handler only enqueues.
    side: Arc<SideQueue>,
    lsp_starting: bool,
    pub lsp_pair: String,
    pub menu: Option<MenuId>,
    pub recent: Vec<PathBuf>,
    pub command_palette: bool,
    pub diagnostics_open: bool,
    pub diagnostics_height: f32,
    pub about: bool,
    pub split: f32,
    split_origin: f32,
    pub content_width: f32,
    pub drawer_width: f32,
    drawer_origin: f32,
    diag_origin: f32,
    pub preferences: Preferences,
    pub typst_update: UpdateState,
    pub pending_close: Option<usize>,
    pub find_query: TextEdit,
    pub find_replace: TextEdit,
    pub command_query: TextEdit,
    pub diag_filter: TextEdit,
    preview_nav_lock: bool,
    /// OS dark bit reported by the window, combined with the registry/gsettings read.
    pub(crate) os_dark: Cell<bool>,
    pub(crate) painted_dark: Cell<bool>,
    /// Page indexes still waiting to be rasterized, one per frame.
    raster_todo: Vec<usize>,
    raster_fingerprint: u64,
    bus: Bus,
    last_title: String,
    /// Rasterized preview pages kept per draft so a tab switch does not redraw SVG.
    /// The fingerprint covers the page bytes, because a progressive compile
    /// publishes the same generation twice and the second result must replace the first.
    preview_rasters: HashMap<String, (u64, Vec<PageImage>)>,
}

#[derive(Clone)]
pub struct PageImage {
    pub pixels: Pixels,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    Outline,
    Labels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuId {
    File,
    Edit,
    View,
    Recent,
    Zoom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available,
    Installing,
    Failed,
}

enum Note {
    Compiled(Result<PreviewEvent, String>),
    Saved(Result<Option<PathBuf>, String>),
    Opened(Box<Result<Option<Document>, String>>),
    Toolchain(Result<TypstToolchain, String>),
    Autosaved {
        result: Result<PathBuf, String>,
        version: u64,
    },
    Spell {
        draft_id: String,
        version: u64,
        issues: Vec<typheme_editor::SpellingIssue>,
    },
    Structure {
        draft_id: String,
        version: u64,
        index: StructureIndex,
    },
    Update(Result<(String, bool), String>),
    PollLsp,
    #[cfg(windows)]
    PollOpen,
    LspReady(Result<LspClient, String>),
    /// Caret follow computed off the UI thread.
    Follow {
        caret: usize,
        page: u32,
        highlight: SourceRegion,
    },
    Completions {
        version: u64,
        items: Vec<Completion>,
    },
    ClearFlash,
    DirtyClose {
        tab: usize,
        choice: DirtyCloseChoice,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirtyCloseChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Clone)]
struct Bus {
    notes: Arc<Mutex<Vec<Note>>>,
    waker: Arc<Mutex<Option<Waker>>>,
}

struct SideJob {
    rope: ropey::Rope,
    version: u64,
    caret: usize,
    draft_id: String,
    assets: Vec<typheme_typst::AssetFile>,
    regions: Vec<SourceRegion>,
    follow: bool,
    compile: bool,
    page: u32,
    highlight: Option<SourceRegion>,
    spell: bool,
    autosave: bool,
    path: Option<PathBuf>,
}

#[derive(Clone)]
struct PendingCompile {
    generation: u64,
    source: String,
    assets: Vec<typheme_typst::AssetFile>,
}

struct SideQueue {
    job: Mutex<Option<SideJob>>,
    cv: Condvar,
}

impl SideQueue {
    fn new() -> Self {
        Self {
            job: Mutex::new(None),
            cv: Condvar::new(),
        }
    }

    fn push(&self, job: SideJob) {
        if let Ok(mut slot) = self.job.lock() {
            *slot = Some(job);
            self.cv.notify_one();
        }
    }
}

impl Bus {
    fn new() -> Self {
        Self {
            notes: Arc::new(Mutex::new(Vec::new())),
            waker: Arc::new(Mutex::new(None)),
        }
    }

    fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    fn push(&self, note: Note) {
        self.notes.lock().unwrap().push(note);
        if let Some(wake) = self.waker.lock().unwrap().as_ref() {
            wake();
        }
    }

    fn take(&self) -> Vec<Note> {
        std::mem::take(&mut *self.notes.lock().unwrap())
    }
}

impl App {
    pub fn boot() -> Self {
        Self::start(true)
    }

    /// Embedded preview, no toolchain install. Used by the headless editor test.
    #[cfg(test)]
    pub fn fixture() -> Self {
        Self::start(false)
    }

    fn start(install_missing: bool) -> Self {
        let mut documents = Document::recover_drafts().unwrap_or_default();
        if let Some(path) = startup_file()
            && let Ok(document) = Document::open(&path)
        {
            documents = vec![document];
        } else if documents.is_empty() {
            documents.push(Document::from_text(SAMPLE_TEXT, None));
        }
        let palette = Palette::for_mode(Mode::Light);
        let editor = Rc::new(EditorSurface::new(
            documents[0].session.buffer().as_text(),
            palette,
        ));
        let discovery = DiscoveryOptions::default();
        let bus = Bus::new();
        let (backend, typst_version, lsp, launch_install) = match discover(&discovery) {
            Ok(Some(toolchain)) => {
                let version = toolchain.version.clone();
                let notify = bus.clone();
                let lsp = LspClient::start_watching(
                    std::env::current_exe().unwrap_or(toolchain.executable.clone()),
                    &toolchain.executable,
                    &version,
                    move || notify.push(Note::PollLsp),
                )
                .ok();
                match SidecarBackend::new(toolchain) {
                    Ok(sidecar) => (ProductionBackend::Sidecar(sidecar), version, lsp, false),
                    Err(_) => (
                        ProductionBackend::InProcess(InProcessBackend::default()),
                        "embedded fallback".into(),
                        None,
                        false,
                    ),
                }
            }
            Ok(None) if install_missing => (
                ProductionBackend::InProcess(InProcessBackend::default()),
                "installing latest…".into(),
                None,
                true,
            ),
            _ => (
                ProductionBackend::InProcess(InProcessBackend::default()),
                "embedded fallback".into(),
                None,
                false,
            ),
        };
        let lsp_pair = lsp
            .as_ref()
            .map(|client| client.pair_identity.clone())
            .unwrap_or_else(|| "LSP unavailable".into());
        let lsp = Arc::new(Mutex::new(lsp));
        let backend = Arc::new(Mutex::new(backend));
        let latest_generation = Arc::new(AtomicU64::new(0));
        let pending_compile = Arc::new(Mutex::new(None));
        let side = Arc::new(SideQueue::new());
        let save_versions = Arc::new(Mutex::new(HashMap::new()));
        spawn_side_worker(
            Arc::clone(&side),
            Arc::clone(&lsp),
            Arc::clone(&backend),
            Arc::clone(&latest_generation),
            Arc::clone(&pending_compile),
            Arc::clone(&save_versions),
            bus.clone(),
        );
        let mut app = Self {
            mode: Mode::Light,
            documents,
            active: 0,
            editor,
            window_mark: crate::icon::mark(),
            preview: Rc::new(std::cell::RefCell::new(PreviewModel::new())),
            pages: Vec::new(),
            preview_visible: true,
            drawer: None,
            completions: Vec::new(),
            completion_index: 0,
            preview_busy: false,
            focus_mode: false,
            pre_focus_preview: true,
            pre_focus_drawer: None,
            compile_error: None,
            export_path: None,
            backend,
            typst_version,
            latest_generation,
            pending_compile,
            lsp,
            side,
            lsp_starting: false,
            lsp_pair,
            menu: None,
            recent: Vec::new(),
            command_palette: false,
            diagnostics_open: false,
            diagnostics_height: 220.0,
            about: false,
            split: 0.55,
            split_origin: 0.55,
            content_width: 1280.0,
            drawer_width: 220.0,
            drawer_origin: 220.0,
            diag_origin: 220.0,
            preferences: Preferences::default(),
            typst_update: UpdateState::Idle,
            pending_close: None,
            find_query: TextEdit::new(""),
            find_replace: TextEdit::new(""),
            command_query: TextEdit::new(""),
            diag_filter: TextEdit::new(""),
            preview_nav_lock: false,
            os_dark: Cell::new(system_prefers_dark()),
            painted_dark: Cell::new(false),
            raster_todo: Vec::new(),
            raster_fingerprint: 0,
            bus,
            last_title: String::new(),
            preview_rasters: HashMap::new(),
        };
        app.apply_preferences();
        if let Some(path) = app.doc().path.clone() {
            app.record_recent(path);
        }
        app.sync_editor();
        app.sync_lsp();
        if launch_install {
            let root = discovery.managed_root;
            let bus = app.bus.clone();
            std::thread::spawn(move || {
                let result = install_latest(&root).map_err(|error| error.to_string());
                bus.push(Note::Toolchain(result));
            });
        }
        app.schedule_compile(Duration::ZERO);
        app
    }

    pub fn setup(&mut self, waker: Waker) {
        self.bus.set_waker(waker.clone());
        // Diagnostics wake the UI themselves. Open-file handoff is a Windows pipe.
        #[cfg(windows)]
        {
            let bus = self.bus.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(400));
                    bus.push(Note::PollOpen);
                }
            });
        }
        let _ = waker;
    }

    /// Repaint triggers. `poll` returns true only when something on screen changed:
    /// - a note that actually changed state (`apply_note`)
    /// - a preferences command
    /// - the preview page index moving because the user scrolled
    /// - one deferred preview raster (large documents, one page per frame)
    ///
    /// Keystrokes do not come through here. `after_edit` paints the editor and
    /// uses `live_only` so the chrome, preview, and outline stay off that path.
    /// Unchanged diagnostics, an unchanged outline, and an idle poll return false
    /// and do not present a frame.
    pub fn poll(&mut self, _time: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        for note in self.bus.take() {
            changed |= self.apply_note(note, tx);
        }
        for command in prefs_window::take_prefs_commands() {
            changed |= self.apply_prefs_command(command, tx);
        }
        let offset = self.preview.borrow().scroll_y();
        let detected = self.preview.borrow().active_page_for_offset(offset);
        let count = self.doc().preview.page_count;
        let page = if count > 0 {
            detected.clamp(1, count)
        } else {
            self.doc().preview.page
        };
        if !self.preview_nav_lock
            && !self.doc().preview.mode.is_frozen()
            && count > 0
            && self.doc().preview.page != page
        {
            self.doc_mut().preview.set_active_page_from_viewport(page);
            changed = true;
        } else if self.preview_nav_lock && page == self.doc().preview.page {
            self.preview_nav_lock = false;
        }
        if self.raster_one_pending() {
            changed = true;
        }
        changed
    }

    pub fn on_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.handle_global(event, tx) {
            return true;
        }
        match tx.focused() {
            Some(key) if key != "editor-paper" => false,
            _ => self.handle_editor_key(event, tx),
        }
    }

    pub fn on_ime(&mut self, ime: &rune::Ime, tx: &mut Tx) -> bool {
        match ime {
            rune::Ime::Commit(text) if !text.is_empty() => {
                self.insert(text, tx);
                true
            }
            rune::Ime::Preedit(_, _) | rune::Ime::Enabled | rune::Ime::Disabled => true,
            rune::Ime::Commit(_) => true,
        }
    }

    pub fn editor_keys(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        self.handle_editor_key(event, tx)
    }

    pub fn note_width(&mut self, width: f32) {
        self.content_width = width.max(1.0);
    }

    pub fn drag_split(&mut self, drag: &Drag) {
        if drag.phase == Phase::Down {
            self.split_origin = self.split;
        } else {
            self.split = (self.split_origin + drag.dx / self.content_width).clamp(0.28, 0.72);
        }
    }

    pub fn drag_drawer(&mut self, drag: &Drag) {
        if drag.phase == Phase::Down {
            self.drawer_origin = self.drawer_width;
        } else {
            self.drawer_width = (self.drawer_origin + drag.dx).clamp(160.0, 380.0);
        }
    }

    pub fn drag_diagnostics(&mut self, drag: &Drag) {
        if drag.phase == Phase::Down {
            self.diag_origin = self.diagnostics_height;
        } else {
            self.diagnostics_height = (self.diag_origin - drag.dy).clamp(160.0, 420.0);
        }
    }

    pub fn editor_drag(&mut self, drag: &mut Drag, tx: &mut Tx) {
        let caret = self.editor.hit(drag.x, self.editor.scroll_y() + drag.y);
        match drag.phase {
            Phase::Down => {
                self.editor.clear_goal_x();
                let text = self.doc().session.buffer().as_text();
                match drag.clicks {
                    2 => {
                        let range = word_range_at(&text, caret.offset);
                        self.doc_mut()
                            .session
                            .select(range.start, Caret::new(range.end, caret.affinity));
                    }
                    n if n >= 3 => {
                        let range = line_range_at(&text, caret.offset);
                        self.doc_mut()
                            .session
                            .select(range.start, Caret::new(range.end, caret.affinity));
                    }
                    _ => self.doc_mut().session.move_caret_to(caret, false),
                }
                self.sync_editor();
            }
            Phase::Move => {
                self.doc_mut().session.move_caret_to(caret, true);
                self.sync_editor();
                self.reveal_caret(tx);
            }
            Phase::Up => {}
        }
    }

    pub fn palette(&self) -> Palette {
        Palette::for_mode(self.mode)
    }

    pub fn effective_dark(&self) -> bool {
        resolve_dark(
            self.preferences.theme,
            self.os_dark.get() || system_prefers_dark(),
        )
    }

    /// Remember a dark-mode bit from the window. A `true` report sticks; a light
    /// window does not override a dark registry or `TYPHEME_DARK` read.
    pub fn observe_system_dark(&self, reported: bool) {
        if reported {
            self.os_dark.set(true);
        }
        let dark = self.effective_dark();
        if self.painted_dark.get() != dark {
            self.painted_dark.set(dark);
            let mode = if dark { Mode::Dark } else { Mode::Light };
            self.editor.set_palette(Palette::for_mode(mode));
        }
    }

    pub fn sync_os_theme(&mut self) {
        let dark = self.effective_dark();
        self.mode = if dark { Mode::Dark } else { Mode::Light };
    }

    pub fn doc(&self) -> &Document {
        &self.documents[self.active]
    }

    #[allow(dead_code)]
    pub fn status_line(&self) -> String {
        if let Some(error) = &self.compile_error {
            return format!("Preview error · {error}");
        }
        if let Some(path) = &self.export_path {
            return format!(
                "HE/EN · {} diagnostics · PDF: {}",
                self.doc().session.diagnostics().len(),
                path.display()
            );
        }
        let settings = &self.doc().settings;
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
    }

    pub fn run_command(&mut self, command: Command, tx: &mut Tx) {
        self.menu = None;
        self.command_palette = false;
        self.command_query.replace_text("");
        match command {
            Command::ToggleDiagnostics => self.diagnostics_open = !self.diagnostics_open,
            Command::ToggleLineNumbers => {
                self.preferences.show_line_numbers = !self.preferences.show_line_numbers;
                self.editor
                    .set_show_line_numbers(self.preferences.show_line_numbers);
            }
            Command::New => {
                self.add_document(Document::untitled());
                self.schedule_compile(Duration::ZERO);
            }
            Command::Open => self.open_dialog(tx),
            Command::Save => self.save_dialog(false, tx),
            Command::SaveAs => self.save_dialog(true, tx),
            Command::Close => self.close_tab(self.active),
            Command::ExportPdf => self.export_pdf(tx),
            Command::Undo => {
                if self.doc_mut().session.undo() {
                    self.after_edit(tx);
                }
            }
            Command::Redo => {
                if self.doc_mut().session.redo() {
                    self.after_edit(tx);
                }
            }
            Command::Find => self.open_find(false),
            Command::Replace => self.open_find(true),
            Command::Preferences => self.open_preferences(),
            Command::TogglePreview => self.preview_visible = !self.preview_visible,
            Command::ToggleOutline => self.toggle_drawer(Drawer::Outline),
            Command::ToggleLabels => self.toggle_drawer(Drawer::Labels),
            Command::ToggleFocus => self.toggle_focus(),
            Command::ZoomFit => self.zoom_reset(),
            Command::ZoomIn => self.zoom_in(),
            Command::ZoomOut => self.zoom_out(),
            Command::ZoomActual => self.zoom_actual(),
            Command::TypstDocs => {
                let _ = tx.open_url("https://typst.app/docs/");
            }
            Command::About => self.about = !self.about,
        }
        tx.set_title(self.doc().title());
    }

    pub fn find_changed(&mut self, tx: &mut Tx) {
        let query = self.find_query.text.clone();
        self.doc_mut().update_find(query);
        if let Some(range) = self.doc().current_match() {
            self.doc_mut().session.move_to(range.start, false);
            self.doc_mut().session.move_to(range.end, true);
        }
        self.sync_editor();
        self.reveal_caret(tx);
    }

    pub fn replace_changed(&mut self) {
        self.doc_mut().find.replacement = self.find_replace.text.clone();
    }

    pub fn toggle_find_case(&mut self, tx: &mut Tx) {
        self.doc_mut().find.case_sensitive = !self.doc().find.case_sensitive;
        let query = self.doc().find.query.clone();
        self.doc_mut().update_find(query);
        self.sync_editor();
        self.reveal_caret(tx);
    }

    pub fn find_step(&mut self, forward: bool, tx: &mut Tx) {
        let range = if forward {
            self.doc_mut().next_match()
        } else {
            self.doc_mut().prev_match()
        };
        if let Some(range) = range {
            self.doc_mut().session.move_to(range.start, false);
            self.doc_mut().session.move_to(range.end, true);
            self.sync_editor();
            self.reveal_caret(tx);
        }
    }

    pub fn replace_current(&mut self, tx: &mut Tx) {
        let replacement = self.find_replace.text.clone();
        self.doc_mut().find.replacement = replacement.clone();
        if self.doc_mut().replace_current(&replacement) {
            self.after_edit(tx);
        }
    }

    pub fn jump_diagnostic(&mut self, offset: usize, tx: &mut Tx) {
        let chars: Vec<char> = self.doc().session.buffer().as_text().chars().collect();
        let offset = offset.min(chars.len());
        let range = self
            .doc()
            .session
            .diagnostics()
            .iter()
            .find(|diagnostic| {
                diagnostic.range.start == offset || diagnostic.range.contains(&offset)
            })
            .map(|diagnostic| diagnostic.range.clone())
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
        self.doc_mut().session.move_to(range.start, false);
        self.sync_editor();
        self.editor.flash_range(Some((range.start, range.end)));
        self.follow_preview();
        if let Some(y) = self.editor.scroll_for_range(range) {
            tx.scroll_to_y("editor-scroll", y);
        }
        self.reveal_caret(tx);
        self.reveal_preview(tx);
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(450));
            bus.push(Note::ClearFlash);
        });
    }

    pub fn jump_structure(&mut self, offset: usize, tx: &mut Tx) {
        self.doc_mut().session.move_to(offset, false);
        self.sync_editor();
        self.follow_preview();
        self.reveal_caret(tx);
        self.reveal_preview(tx);
    }

    pub fn accept_completion(&mut self, index: usize, tx: &mut Tx) {
        let Some(completion) = self.completions.get(index).cloned() else {
            return;
        };
        let text = self.doc().session.buffer().as_text();
        let offset = self.doc().session.selection().caret_offset();
        let chars: Vec<char> = text.chars().collect();
        let mut start = offset.min(chars.len());
        while start > 0
            && (chars[start - 1].is_alphanumeric() || matches!(chars[start - 1], '#' | '@' | '_'))
        {
            start -= 1;
        }
        self.doc_mut()
            .session
            .select(start, Caret::new(offset, typheme_editor::Affinity::After));
        let prefix: String = chars[start..offset.min(chars.len())].iter().collect();
        let insert = typheme_editor::accepted_insert(&prefix, &completion);
        self.completions.clear();
        self.doc_mut().session.insert(&insert);
        self.after_edit(tx);
    }

    pub fn choose_toolchain(&mut self, tx: &mut Tx) {
        self.menu = None;
        let options = FileDialogOptions {
            title: "Choose Typst executable".into(),
            ..FileDialogOptions::default()
        };
        let bus = self.bus.clone();
        tx.open_file(options, move |_app: &mut App, result, _tx| {
            if let Ok(Some(path)) = result {
                std::thread::spawn(move || {
                    let probed =
                        probe(path, ToolchainSource::Explicit).map_err(|error| error.to_string());
                    bus.push(Note::Toolchain(probed));
                });
            }
        });
    }

    pub fn check_updates(&mut self) {
        if matches!(
            self.typst_update,
            UpdateState::Checking | UpdateState::Installing
        ) {
            return;
        }
        if self.typst_update == UpdateState::Available {
            self.install_update();
            return;
        }
        self.typst_update = UpdateState::Checking;
        self.mirror_prefs_status();
        let current = self.typst_version.clone();
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let result = latest_release_version()
                .map(|latest| {
                    let newer = version_is_newer(&latest, &current);
                    (latest, newer)
                })
                .map_err(|error| error.to_string());
            bus.push(Note::Update(result));
        });
    }

    fn handle_global(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let shift = event.mods.shift;
        let alt = event.mods.alt;
        if matches!(event.key, Key::Escape) {
            if self.doc().find.open {
                self.close_find();
                tx.blur();
                return true;
            }
            if self.command_palette {
                self.command_palette = false;
                self.command_query.replace_text("");
                return true;
            }
            if self.menu.take().is_some() || self.about {
                self.about = false;
                return true;
            }
            if self.focus_mode {
                self.toggle_focus();
                return true;
            }
        }
        let Some(ch) = command_char(event) else {
            if matches!(event.key, Key::Enter)
                && self.doc().find.open
                && tx.focused() != Some("find-query")
            {
                self.find_step(!shift, tx);
                return true;
            }
            return false;
        };
        if !shift && !alt && ch == 'k' {
            self.command_palette = !self.command_palette;
            if self.command_palette {
                self.command_query.replace_text("");
            }
            return true;
        }
        if !shift && !alt && ch == '`' {
            self.diagnostics_open = !self.diagnostics_open;
            return true;
        }
        if !shift && !alt && ch == 'p' {
            self.preview_visible = !self.preview_visible;
            return true;
        }
        if !shift && !alt && ch == 'f' {
            self.open_find(false);
            return true;
        }
        if !shift && !alt && ch == 'h' {
            self.open_find(true);
            return true;
        }
        if !shift && !alt && ch == ',' {
            self.open_preferences();
            return true;
        }
        if !shift && !alt && ch == 'g' {
            self.find_step(true, tx);
            return true;
        }
        if !shift && !alt && ch == 'w' {
            self.close_tab(self.active);
            return true;
        }
        if !shift && !alt && ch == 'n' {
            self.run_command(Command::New, tx);
            return true;
        }
        if !shift && !alt && ch == 'o' {
            self.open_dialog(tx);
            return true;
        }
        if !shift && !alt && ch == 's' {
            self.save_dialog(false, tx);
            return true;
        }
        if alt && !shift && ch == 's' {
            self.save_dialog(true, tx);
            return true;
        }
        if !shift && !alt && ch == 'l' {
            self.toggle_drawer(Drawer::Labels);
            return true;
        }
        if shift && !alt && ch == 'f' {
            self.toggle_focus();
            return true;
        }
        if !alt && (ch == '=' || ch == '+') {
            self.zoom_in();
            return true;
        }
        if !alt && ch == '-' {
            self.zoom_out();
            return true;
        }
        if !alt && ch == '0' {
            self.zoom_reset();
            return true;
        }
        false
    }

    fn handle_editor_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.command_palette || self.pending_close.is_some() {
            return false;
        }
        let shift = event.mods.shift;
        let alt = event.mods.alt;
        let vertical = matches!(event.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        if !vertical {
            self.editor.clear_goal_x();
        }
        match &event.key {
            Key::Left if event.mods.cmd => self.move_word(-1, shift, tx),
            Key::Right if event.mods.cmd => self.move_word(1, shift, tx),
            Key::Left => self.move_visual(VisualDirection::Left, shift, tx),
            Key::Right => self.move_visual(VisualDirection::Right, shift, tx),
            Key::Up if !shift && !self.completions.is_empty() => {
                self.completion_index = self.completion_index.saturating_sub(1);
                true
            }
            Key::Down if !shift && !self.completions.is_empty() => {
                let last = self.completions.len().saturating_sub(1);
                self.completion_index = (self.completion_index + 1).min(last);
                true
            }
            Key::Escape if !self.completions.is_empty() => {
                self.completions.clear();
                true
            }
            Key::Up => self.move_vertical(-1, shift, tx),
            Key::Down => self.move_vertical(1, shift, tx),
            Key::PageUp => self.move_vertical(-self.editor.page_lines(), shift, tx),
            Key::PageDown => self.move_vertical(self.editor.page_lines(), shift, tx),
            Key::Home if event.mods.cmd => {
                self.doc_mut().session.move_document_boundary(false, shift);
                self.sync_editor();
                self.reveal_caret(tx);
                true
            }
            Key::End if event.mods.cmd => {
                self.doc_mut().session.move_document_boundary(true, shift);
                self.sync_editor();
                self.reveal_caret(tx);
                true
            }
            Key::Home => {
                self.doc_mut().session.move_line_boundary(false, shift);
                self.sync_editor();
                self.reveal_caret(tx);
                true
            }
            Key::End => {
                self.doc_mut().session.move_line_boundary(true, shift);
                self.sync_editor();
                self.reveal_caret(tx);
                true
            }
            Key::Backspace => {
                self.doc_mut().session.delete_backward();
                self.after_edit(tx);
                true
            }
            Key::Delete => {
                self.doc_mut().session.delete_forward();
                self.after_edit(tx);
                true
            }
            Key::Enter => {
                if self.completions.is_empty() {
                    self.insert("\n", tx);
                } else {
                    self.accept_completion(self.completion_index, tx);
                }
                true
            }
            Key::Tab => {
                if self.completions.is_empty() {
                    self.insert("\t", tx);
                } else {
                    self.accept_completion(self.completion_index, tx);
                }
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'a' => {
                self.doc_mut().session.select_all();
                self.sync_editor();
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'd' => {
                self.doc_mut().session.select_next_occurrence();
                self.sync_editor();
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'c' => {
                self.copy(tx);
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'x' => {
                self.cut(tx);
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'v' => {
                self.paste(tx);
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == 'z' => {
                if self.doc_mut().session.undo() {
                    self.after_edit(tx);
                }
                true
            }
            Key::Command(ch) if shift && *ch == 'z' => {
                if self.doc_mut().session.redo() {
                    self.after_edit(tx);
                }
                true
            }
            Key::Command(ch) if !alt && *ch == 'y' => {
                if self.doc_mut().session.redo() {
                    self.after_edit(tx);
                }
                true
            }
            Key::Command(ch) if !shift && !alt && *ch == ' ' => {
                self.complete(tx);
                true
            }
            Key::Text(text) if !event.mods.cmd && !alt && !text.chars().any(char::is_control) => {
                self.insert(text, tx);
                true
            }
            _ => false,
        }
    }

    fn move_word(&mut self, direction: i32, extend: bool, tx: &mut Tx) -> bool {
        self.doc_mut().session.move_word(direction, extend);
        self.sync_editor();
        self.reveal_caret(tx);
        true
    }

    fn move_visual(&mut self, direction: VisualDirection, extend: bool, tx: &mut Tx) -> bool {
        let caret = self
            .editor
            .move_visual(self.doc().session.selection().head_caret(), direction);
        self.doc_mut().session.move_caret_to(caret, extend);
        self.sync_editor();
        self.reveal_caret(tx);
        true
    }

    fn move_vertical(&mut self, lines: i32, extend: bool, tx: &mut Tx) -> bool {
        let caret = self
            .editor
            .move_vertical(self.doc().session.selection().head_caret(), lines);
        self.doc_mut().session.move_caret_to(caret, extend);
        self.sync_editor();
        self.reveal_caret(tx);
        true
    }

    fn insert(&mut self, text: &str, tx: &mut Tx) {
        if let Some(ch) = text.chars().next().filter(|_| text.chars().count() == 1) {
            let caret = self.doc().session.selection().caret_offset();
            let range = self.doc().session.selection().range();
            let selected =
                (range.end > range.start).then(|| self.doc().session.buffer().slice(range));
            match typheme_editor::pair_action(
                &self.doc().session.buffer().as_text(),
                caret,
                selected.as_deref(),
                ch,
            ) {
                Some(typheme_editor::PairAction::Skip) => {
                    self.doc_mut().session.move_to(caret + 1, false);
                    self.sync_editor();
                    self.reveal_caret(tx);
                    tx.instant();
                    tx.live_only();
                    return;
                }
                Some(typheme_editor::PairAction::Insert { text, retreat }) => {
                    self.doc_mut().session.insert(&text);
                    if retreat > 0 {
                        let caret = self.doc().session.selection().caret_offset();
                        self.doc_mut()
                            .session
                            .move_to(caret.saturating_sub(retreat), false);
                    }
                    self.after_edit(tx);
                    return;
                }
                None => {}
            }
        }
        self.doc_mut().session.insert(text);
        self.after_edit(tx);
    }

    pub fn close_find(&mut self) {
        self.doc_mut().find.open = false;
        self.find_query.focused = false;
        self.find_replace.focused = false;
        self.sync_editor();
    }

    pub fn menu_copy(&mut self, tx: &mut Tx) {
        self.copy(tx);
    }

    pub fn menu_cut(&mut self, tx: &mut Tx) {
        self.cut(tx);
    }

    pub fn menu_paste(&mut self, tx: &mut Tx) {
        self.paste(tx);
    }

    pub fn menu_select_all(&mut self) {
        self.doc_mut().session.select_all();
        self.sync_editor();
    }

    fn copy(&mut self, tx: &mut Tx) {
        let selected = self.doc().session.selected_text();
        if !selected.is_empty() {
            tx.copy(selected);
        }
    }

    fn cut(&mut self, tx: &mut Tx) {
        let selected = self.doc().session.selected_text();
        if !selected.is_empty() {
            tx.copy(selected);
            self.doc_mut().session.insert("");
            self.after_edit(tx);
        }
    }

    fn paste(&mut self, tx: &mut Tx) {
        tx.read_clipboard(|app: &mut App, content, tx| {
            if let Some(image) = content.image() {
                let path = app.doc_mut().add_image_asset(image.png().to_vec());
                app.doc_mut().session.insert(&format!("#image(\"{path}\")"));
                app.after_edit(tx);
            } else if !content.text().is_empty() {
                let text = content.text().to_owned();
                app.doc_mut().session.insert(&text);
                app.after_edit(tx);
            }
        });
    }

    fn complete(&mut self, tx: &mut Tx) {
        if self.completions.is_empty() {
            self.refresh_completions();
        }
        if !self.completions.is_empty() {
            self.accept_completion(self.completion_index, tx);
        }
    }

    fn refresh_completions(&mut self) {
        let text = self.doc().session.buffer().as_text();
        let offset = self.doc().session.selection().caret_offset();
        let next = typheme_editor::completions(&text, offset);
        if next != self.completions {
            self.completions = next;
            self.completion_index = 0;
        }
    }

    fn after_edit(&mut self, tx: &mut Tx) {
        // Rope is already updated. Paint the glyphs, then hand LSP, preview
        // follow, and compile scheduling to the side thread.
        self.sync_editor();
        self.reveal_caret(tx);
        self.enqueue_side_work();
        let title = self.doc().title();
        let title_changed = self.last_title != title;
        if title_changed {
            self.last_title = title.clone();
            tx.set_title(title);
        }
        tx.instant();
        if !title_changed {
            tx.live_only();
        }
    }

    fn enqueue_side_work(&self) {
        let doc = self.doc();
        self.side.push(SideJob {
            rope: doc.session.buffer().clone_rope(),
            version: doc.session.version(),
            caret: doc.session.selection().caret_offset(),
            draft_id: doc.draft_id.clone(),
            assets: doc.assets.clone(),
            regions: doc.preview.source_regions().to_vec(),
            follow: self.preferences.follow_caret && !doc.preview.mode.is_frozen(),
            compile: !doc.preview.mode.is_frozen(),
            page: doc.preview.page,
            highlight: doc.preview.highlight,
            spell: self.preferences.spellcheck,
            autosave: self.preferences.autosave && doc.session.buffer().is_dirty(),
            path: doc.path.clone(),
        });
    }

    fn sync_editor(&self) {
        let (text, selection, diagnostics, spelling, matches, occurrences) = {
            let doc = self.doc();
            (
                doc.session.buffer().as_text(),
                doc.session.selection(),
                doc.session.diagnostics().to_vec(),
                doc.spelling
                    .iter()
                    .map(|issue| issue.range.clone())
                    .collect::<Vec<_>>(),
                doc.find.matches.clone(),
                doc.session.occurrence_ranges(),
            )
        };
        self.editor.sync(
            &text,
            selection,
            &diagnostics,
            &spelling,
            &matches,
            &occurrences,
        );
    }

    fn reveal_caret(&self, tx: &mut Tx) {
        if let Some(y) = self.editor.scroll_for_caret() {
            tx.scroll_to_y("editor-scroll", y);
        }
    }

    fn reveal_preview(&self, tx: &mut Tx) {
        if let Some(y) = self.preview.borrow().scroll_for_highlight() {
            tx.scroll_to_y("preview-scroll", y);
        }
    }

    fn follow_preview(&mut self) {
        if self.doc().preview.mode.is_frozen() || !self.preferences.follow_caret {
            return;
        }
        let caret = self.doc().session.selection().caret_offset();
        let before_page = self.doc().preview.page;
        let before_highlight = self.doc().preview.highlight;
        self.doc_mut().preview.follow_caret(caret);
        if self.doc().preview.page != before_page
            || self.doc().preview.highlight != before_highlight
        {
            self.push_preview_model();
        }
    }

    fn sync_lsp(&mut self) {
        let text = self.doc().session.buffer().as_text();
        let version = self.doc().session.version();
        if let Ok(mut lsp) = self.lsp.lock()
            && let Some(client) = lsp.as_mut()
            && client.sync_document(&text, version).is_ok()
        {
            return;
        }
        if let Ok(mut lsp) = self.lsp.lock() {
            *lsp = None;
        }
        if self.lsp_starting {
            return;
        }
        let toolchain = self
            .backend
            .lock()
            .ok()
            .and_then(|backend| backend.active_toolchain().cloned());
        let Some(toolchain) = toolchain else {
            self.lsp_pair = "LSP unavailable".into();
            return;
        };
        self.lsp_starting = true;
        let bus = self.bus.clone();
        let notify = bus.clone();
        std::thread::spawn(move || {
            let started = LspClient::start_watching(
                std::env::current_exe().unwrap_or(toolchain.executable.clone()),
                &toolchain.executable,
                &toolchain.version,
                move || notify.push(Note::PollLsp),
            )
            .map_err(|error| error.to_string());
            bus.push(Note::LspReady(started));
        });
    }

    fn schedule_compile(&mut self, delay: Duration) {
        self.preview_busy = true;
        let generation = self.doc_mut().preview.request_compile().0;
        self.latest_generation.store(generation, Ordering::Release);
        let source = self.doc().session.buffer().as_text();
        let assets = self.doc().assets.clone();
        let draft_id = self.doc().draft_id.clone();
        let version = self.doc().session.version();
        publish_pending(
            &self.pending_compile,
            PendingCompile {
                generation,
                source: source.clone(),
                assets: assets.clone(),
            },
        );
        launch_compile(CompileLaunch {
            generation,
            source,
            assets,
            draft_id,
            version,
            backend: Arc::clone(&self.backend),
            latest: Arc::clone(&self.latest_generation),
            pending: Arc::clone(&self.pending_compile),
            bus: self.bus.clone(),
            delay,
        });
    }

    fn open_dialog(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Open Typst document".into(),
            ..FileDialogOptions::default()
        }
        .filter("Typst document", &["typ"]);
        tx.open_file(options, |app: &mut App, result, _| {
            if let Ok(Some(path)) = result {
                app.open_path_later(path);
            }
        });
    }

    pub fn open_path_later(&self, path: PathBuf) {
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let result = Document::open(&path)
                .map(Some)
                .map_err(|error| format!("could not open document: {error}"));
            bus.push(Note::Opened(Box::new(result)));
        });
    }

    fn save_dialog(&mut self, force_dialog: bool, tx: &mut Tx) {
        let current = (!force_dialog).then(|| self.doc().path.clone()).flatten();
        let text = self.doc().session.buffer().as_text();
        let assets = self.doc().assets.clone();
        let bus = self.bus.clone();
        if let Some(path) = current {
            std::thread::spawn(move || {
                let result = SavePayload { path, text, assets }
                    .write()
                    .map(Some)
                    .map_err(|error| error.to_string());
                bus.push(Note::Saved(result));
            });
            return;
        }
        let options = FileDialogOptions {
            title: "Save Typst document".into(),
            file_name: Some("Untitled.typ".into()),
            ..FileDialogOptions::default()
        }
        .filter("Typst document", &["typ"]);
        tx.save_file(options, move |_app: &mut App, result, _tx| {
            let Ok(Some(path)) = result else {
                bus.push(Note::Saved(Ok(None)));
                return;
            };
            let text = text.clone();
            let assets = assets.clone();
            std::thread::spawn(move || {
                let result = SavePayload { path, text, assets }
                    .write()
                    .map(Some)
                    .map_err(|error| error.to_string());
                bus.push(Note::Saved(result));
            });
        });
    }

    fn export_pdf(&mut self, tx: &mut Tx) {
        let source = self.doc().session.buffer().as_text();
        let assets = self.doc().assets.clone();
        let suggested = self
            .doc()
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|stem| stem.to_str())
            .map_or_else(|| "Untitled.pdf".into(), |stem| format!("{stem}.pdf"));
        let backend = Arc::clone(&self.backend);
        let bus = self.bus.clone();
        let options = FileDialogOptions {
            title: "Export PDF".into(),
            file_name: Some(suggested),
            ..FileDialogOptions::default()
        }
        .filter("PDF document", &["pdf"]);
        tx.save_file(options, move |_app: &mut App, result, _tx| {
            let Ok(Some(dest)) = result else {
                return;
            };
            std::thread::spawn(move || {
                let result = backend
                    .lock()
                    .map_err(|_| "Typst backend lock was poisoned".to_owned())
                    .and_then(|mut guard| {
                        guard
                            .export_pdf(ExportReq {
                                source,
                                dest,
                                assets,
                            })
                            .map(Some)
                            .map_err(|error| error.to_string())
                    });
                bus.push(Note::Saved(result));
            });
        });
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.documents.len() {
            return;
        }
        if !self.documents[index].session.buffer().is_dirty() {
            self.finish_close(index);
            return;
        }
        let name = self.documents[index]
            .path
            .as_deref()
            .and_then(std::path::Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled.typ")
            .to_owned();
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let result = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title("Typheme")
                .set_description(format!("Do you want to save changes to {name}?"))
                .set_buttons(rfd::MessageButtons::YesNoCancel)
                .show();
            bus.push(Note::DirtyClose {
                tab: index,
                choice: map_dirty_close(result),
            });
        });
    }

    fn finish_close(&mut self, index: usize) {
        if index >= self.documents.len() {
            return;
        }
        let _ = self.documents[index].remove_draft();
        self.documents.remove(index);
        if self.documents.is_empty() {
            self.documents.push(Document::untitled());
            self.active = 0;
        } else if self.active >= self.documents.len() {
            self.active = self.documents.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        self.pending_close = None;
        let text = self.doc().session.buffer().as_text();
        let selection = self.doc().session.selection();
        let arriving = self.doc().draft_id.clone();
        if !self.editor.restore_draft(&arriving, &text, selection) {
            self.sync_editor();
        }
        self.sync_lsp();
        self.schedule_compile(Duration::ZERO);
        self.reload_preview_from_document();
    }

    fn add_document(&mut self, document: Document) {
        let leaving = self.doc().draft_id.clone();
        self.editor.retain_draft(&leaving);
        self.documents.push(document);
        self.active = self.documents.len() - 1;
        self.sync_editor();
        self.sync_lsp();
        self.reload_preview_from_document();
    }

    fn select_document(&mut self, index: usize) {
        if index >= self.documents.len() || index == self.active {
            return;
        }
        let leaving = self.doc().draft_id.clone();
        self.editor.retain_draft(&leaving);
        self.active = index;
        let text = self.doc().session.buffer().as_text();
        let selection = self.doc().session.selection();
        let arriving = self.doc().draft_id.clone();
        if !self.editor.restore_draft(&arriving, &text, selection) {
            self.sync_editor();
        }
        self.sync_lsp();
        self.reload_preview_from_document();
    }

    pub fn select_tab(&mut self, index: usize) {
        self.select_document(index);
        self.schedule_compile(Duration::ZERO);
    }

    fn open_find(&mut self, replace: bool) {
        // Find and replace share one bar. Iced focused the query either way.
        let _ = replace;
        self.doc_mut().find.open = true;
        let selected = self.doc().session.selection().range();
        if selected.start != selected.end {
            let text = self.doc().session.buffer().as_text();
            let chars: Vec<char> = text.chars().collect();
            if selected.end <= chars.len() {
                let query: String = chars[selected.start..selected.end].iter().collect();
                if !query.contains('\n') {
                    self.doc_mut().update_find(query);
                }
            }
        }
        let query = self.doc().find.query.clone();
        let replacement = self.doc().find.replacement.clone();
        self.find_query.replace_text(query);
        self.find_replace.replace_text(replacement);
        self.find_replace.focused = false;
        self.find_query.focused = true;
        self.sync_editor();
    }

    fn open_preferences(&mut self) {
        self.menu = None;
        self.command_palette = false;
        let Some(link) = prefs_window::prefs_link() else {
            return;
        };
        let snapshot = PrefsSnapshot {
            draft: self.preferences.clone(),
            typst_version: self.typst_version.clone(),
            update: self.typst_update,
            mode: self.mode,
        };
        link.handle.update(move |window, _| window.load(snapshot));
        link.window.open();
    }

    fn apply_prefs_command(&mut self, command: PrefsCommand, tx: &mut Tx) -> bool {
        match command {
            PrefsCommand::Apply(preferences) => {
                self.preferences = preferences;
                self.apply_preferences();
                true
            }
            PrefsCommand::LineNumbers(show) => {
                self.preferences.show_line_numbers = show;
                self.editor.set_show_line_numbers(show);
                true
            }
            PrefsCommand::CheckUpdates => {
                self.check_updates();
                true
            }
            PrefsCommand::Toolchain(path) => {
                let bus = self.bus.clone();
                std::thread::spawn(move || {
                    let probed =
                        probe(path, ToolchainSource::Explicit).map_err(|error| error.to_string());
                    bus.push(Note::Toolchain(probed));
                });
                let _ = tx;
                true
            }
        }
    }

    fn mirror_prefs_status(&self) {
        let Some(link) = prefs_window::prefs_link() else {
            return;
        };
        let version = self.typst_version.clone();
        let update = self.typst_update;
        link.handle
            .update(move |window, _| window.set_status(version, update));
    }

    fn apply_preferences(&mut self) {
        let dark = resolve_dark(
            self.preferences.theme,
            self.os_dark.get() || system_prefers_dark(),
        );
        self.mode = if dark { Mode::Dark } else { Mode::Light };
        self.painted_dark.set(dark);
        self.editor.set_palette(self.palette());
        self.editor
            .set_font_family(self.preferences.editor_font.family_name());
        self.editor.set_font_size(self.preferences.editor_font_size);
        self.editor
            .set_line_height_ratio(self.preferences.line_height);
        self.editor
            .set_show_line_numbers(self.preferences.show_line_numbers);
        // `word_wrap` is stored and shown in Preferences. The iced editor never
        // passed it to LayoutEngine; lines wrap to the pane width.
        if self.preferences.preview_fit_width {
            self.preview.borrow_mut().reset_zoom();
            self.refresh_pages();
        }
        if !self.preferences.spellcheck {
            self.doc_mut().spelling.clear();
            self.sync_editor();
        }
    }

    fn toggle_focus(&mut self) {
        self.focus_mode = !self.focus_mode;
        if self.focus_mode {
            self.pre_focus_preview = self.preview_visible;
            self.pre_focus_drawer = self.drawer;
            self.preview_visible = false;
            self.drawer = None;
        } else {
            self.preview_visible = self.pre_focus_preview;
            self.drawer = self.pre_focus_drawer;
        }
    }

    fn toggle_drawer(&mut self, drawer: Drawer) {
        self.drawer = (self.drawer != Some(drawer)).then_some(drawer);
    }

    pub fn preview_wheel(&mut self, wheel: &rune::WheelEvent) -> bool {
        if !(wheel.mods.ctrl || wheel.mods.cmd) {
            return false;
        }
        let factor = if wheel.dy > 0.0 {
            1.1
        } else if wheel.dy < 0.0 {
            1.0 / 1.1
        } else {
            return true;
        };
        self.preview.borrow_mut().zoom_by(factor);
        self.refresh_pages();
        true
    }

    pub fn preview_pinch(&mut self, magnify: &rune::MagnifyEvent) -> bool {
        let factor = (1.0 + magnify.delta).clamp(0.85, 1.15);
        if (factor - 1.0).abs() < 0.001 {
            return true;
        }
        self.preview.borrow_mut().zoom_by(factor);
        self.refresh_pages();
        true
    }

    fn zoom_in(&mut self) {
        self.preview.borrow_mut().zoom_in();
        self.refresh_pages();
    }

    fn zoom_out(&mut self) {
        self.preview.borrow_mut().zoom_out();
        self.refresh_pages();
    }

    fn zoom_reset(&mut self) {
        self.preview.borrow_mut().reset_zoom();
        self.refresh_pages();
    }

    fn zoom_actual(&mut self) {
        self.preview.borrow_mut().zoom_actual();
        self.refresh_pages();
    }

    pub fn toggle_frozen(&mut self) {
        self.doc_mut().preview.toggle_frozen();
        self.push_preview_model();
        if !self.doc().preview.mode.is_frozen() {
            self.schedule_compile(Duration::ZERO);
        }
    }

    pub fn prev_page(&mut self, tx: &mut Tx) {
        if self.doc_mut().preview.prev_page() {
            self.preview_nav_lock = true;
            self.push_preview_model();
            self.reveal_page(tx);
        }
    }

    pub fn next_page(&mut self, tx: &mut Tx) {
        if self.doc_mut().preview.next_page() {
            self.preview_nav_lock = true;
            self.push_preview_model();
            self.reveal_page(tx);
        }
    }

    fn reveal_page(&self, tx: &mut Tx) {
        if let Some(y) = self
            .preview
            .borrow()
            .scroll_for_page(self.doc().preview.page)
        {
            tx.scroll_to_y("preview-scroll", y);
        }
    }

    pub fn preview_click(&mut self, x: f32, y: f32, tx: &mut Tx) {
        let Some(offset) = self.preview.borrow().source_offset_at(x, y) else {
            return;
        };
        self.doc_mut().session.move_to(offset, false);
        self.sync_editor();
        self.reveal_caret(tx);
    }

    fn record_recent(&mut self, path: PathBuf) {
        self.recent.retain(|existing| existing != &path);
        shell::note_recent(&path);
        self.recent.insert(0, path);
        self.recent.truncate(self.preferences.recent_count.max(1));
    }

    fn reload_preview_from_document(&mut self) {
        self.push_preview_model();
        self.refresh_pages();
    }

    fn push_preview_model(&self) {
        let (generation, pages, regions, highlight, mode) = {
            let doc = self.doc();
            (
                doc.preview.generation.0,
                doc.preview
                    .pages
                    .iter()
                    .map(|page| {
                        (
                            page.width,
                            page.height,
                            Arc::clone(&page.png),
                            page.svg.clone(),
                        )
                    })
                    .collect::<Vec<_>>(),
                doc.preview.source_regions().to_vec(),
                doc.preview.highlight,
                doc.preview.mode,
            )
        };
        self.preview
            .borrow_mut()
            .set_pages(generation, &pages, &regions, highlight, mode);
    }

    fn refresh_pages(&mut self) {
        let fingerprint = self.preview_fingerprint();
        let draft = self.doc().draft_id.clone();
        let count = self.preview.borrow().page_count();
        if let Some((cached, pages)) = self.preview_rasters.get(&draft)
            && *cached == fingerprint
            && pages.len() == count
            && !pages.is_empty()
        {
            self.pages = pages.clone();
            self.raster_todo.clear();
            self.raster_fingerprint = fingerprint;
            return;
        }
        self.raster_fingerprint = fingerprint;
        let current =
            (self.doc().preview.page.saturating_sub(1) as usize).min(count.saturating_sub(1));
        // Two pages (a `#pagebreak()`) raster now. A long document shows the
        // current page on this frame and the rest one page per poll, so open
        // does not sit on "Compiling preview…" while every SVG is drawn.
        let now: Vec<usize> = if count <= 2 {
            (0..count).collect()
        } else {
            vec![current]
        };
        self.raster_todo = (0..count).filter(|index| !now.contains(index)).collect();
        let mut pages = Vec::with_capacity(count);
        for index in 0..count {
            if now.contains(&index)
                && let Some(image) = self.raster_page(index)
            {
                pages.push(image);
                continue;
            }
            let frame = self.preview.borrow().page_frames().get(index).copied();
            let (width, height) = frame.map_or((1.0, 1.0), |(_, _, w, h)| (w, h));
            pages.push(PageImage {
                pixels: Pixels::new(),
                width,
                height,
            });
        }
        self.pages = pages;
        if self.raster_todo.is_empty() && !self.pages.is_empty() {
            self.preview_rasters
                .insert(draft, (fingerprint, self.pages.clone()));
        }
    }

    fn raster_page(&self, index: usize) -> Option<PageImage> {
        let (width, height, rgba) = self.preview.borrow().page_rgba(index)?;
        let frame = self.preview.borrow().page_frames().get(index).copied();
        let pixels = Pixels::new();
        pixels.set(width, height, rgba);
        let (width, height) = frame.map_or((width as f32, height as f32), |(_, _, w, h)| (w, h));
        Some(PageImage {
            pixels,
            width,
            height,
        })
    }

    fn raster_one_pending(&mut self) -> bool {
        let Some(index) = self.raster_todo.first().copied() else {
            return false;
        };
        self.raster_todo.remove(0);
        let Some(image) = self.raster_page(index) else {
            return !self.raster_todo.is_empty();
        };
        if index < self.pages.len() {
            self.pages[index] = image;
        }
        if self.raster_todo.is_empty() {
            let draft = self.doc().draft_id.clone();
            self.preview_rasters
                .insert(draft, (self.raster_fingerprint, self.pages.clone()));
        }
        true
    }

    /// Changes when the compiled page bytes change, even within one generation.
    fn preview_fingerprint(&self) -> u64 {
        let preview = &self.doc().preview;
        let zoom = self.preview.borrow().zoom_percent() as u64;
        let scale = self.preview.borrow().device_scale_bits();
        let mut hash = preview.generation.0
            ^ ((preview.pages.len() as u64) << 32)
            ^ zoom.wrapping_shl(16)
            ^ scale;
        for page in &preview.pages {
            hash = hash
                .wrapping_mul(0x9E37_79B1_85EB_CA87)
                .wrapping_add(page.width as u64)
                .wrapping_mul(0x9E37_79B1_85EB_CA87)
                .wrapping_add(page.height as u64)
                .wrapping_mul(0x9E37_79B1_85EB_CA87)
                .wrapping_add(page.png.len() as u64)
                .wrapping_mul(0x9E37_79B1_85EB_CA87)
                .wrapping_add(page.svg.as_ref().map(|svg| svg.len() as u64).unwrap_or(0));
        }
        hash
    }

    fn apply_note(&mut self, note: Note, tx: &mut Tx) -> bool {
        match note {
            Note::Compiled(Ok(event)) => {
                self.preview_busy = false;
                self.compile_error = None;
                self.doc_mut().preview.apply_compile(event);
                let caret = self.doc().session.selection().caret_offset();
                self.doc_mut().preview.follow_caret(caret);
                self.push_preview_model();
                self.refresh_pages();
                self.reveal_preview(tx);
                true
            }
            Note::Compiled(Err(error)) => {
                self.preview_busy = false;
                self.compile_error = Some(error);
                true
            }
            Note::Structure {
                draft_id,
                version,
                index,
            } => {
                if self.doc().draft_id != draft_id || version != self.doc().session.version() {
                    return false;
                }
                if self.doc().structure == index {
                    return false;
                }
                self.doc_mut().structure = index;
                // The outline is the only surface that reads this. A closed
                // drawer does not need a frame.
                self.drawer == Some(Drawer::Outline)
            }
            Note::Saved(Ok(Some(path))) => {
                if path.extension().and_then(|ext| ext.to_str()) == Some("pdf") {
                    self.export_path = Some(path);
                } else {
                    self.record_recent(path.clone());
                    self.doc_mut().saved(path);
                    self.compile_error = None;
                    if let Some(index) = self.pending_close.take() {
                        self.finish_close(index);
                    }
                }
                true
            }
            Note::Saved(Ok(None)) => {
                self.pending_close = None;
                true
            }
            Note::Saved(Err(error)) => {
                self.pending_close = None;
                self.compile_error = Some(error);
                true
            }
            Note::Opened(opened) => match *opened {
                Ok(Some(document)) => {
                    if let Some(path) = document.path.clone() {
                        self.record_recent(path);
                    }
                    self.add_document(document);
                    self.schedule_compile(Duration::ZERO);
                    true
                }
                Ok(None) => false,
                Err(error) => {
                    self.compile_error = Some(error);
                    true
                }
            },
            Note::Toolchain(Ok(toolchain)) => {
                self.apply_toolchain(toolchain);
                true
            }
            Note::Toolchain(Err(error)) => {
                self.typst_version = "embedded fallback".into();
                self.compile_error = Some(error);
                true
            }
            Note::Autosaved {
                result: Ok(path),
                version,
            } => {
                if !path.as_os_str().is_empty()
                    && self.doc().path.as_ref() == Some(&path)
                    && self.doc().session.version() == version
                {
                    self.doc_mut().session.mark_clean();
                }
                true
            }
            Note::Autosaved {
                result: Err(error), ..
            } => {
                self.compile_error = Some(format!("Autosave failed: {error}"));
                true
            }
            Note::Spell {
                draft_id,
                version,
                issues,
            } => {
                if self.doc().draft_id == draft_id && self.doc().session.version() == version {
                    self.doc_mut().spelling = issues;
                    self.sync_editor();
                    true
                } else {
                    false
                }
            }
            Note::Update(Ok((_latest, newer))) => {
                self.typst_update = if newer {
                    UpdateState::Available
                } else {
                    UpdateState::UpToDate
                };
                self.mirror_prefs_status();
                if newer && self.preferences.typst_install_updates {
                    self.install_update();
                }
                true
            }
            Note::Update(Err(error)) => {
                self.typst_update = UpdateState::Failed;
                self.compile_error = Some(error);
                self.mirror_prefs_status();
                true
            }
            Note::LspReady(result) => {
                self.lsp_starting = false;
                match result {
                    Ok(mut client) => {
                        let text = self.doc().session.buffer().as_text();
                        let version = self.doc().session.version();
                        let _ = client.sync_document(&text, version);
                        self.lsp_pair = client.pair_identity.clone();
                        if let Ok(mut lsp) = self.lsp.lock() {
                            *lsp = Some(client);
                        }
                    }
                    Err(_) => {
                        if let Ok(mut lsp) = self.lsp.lock() {
                            *lsp = None;
                        }
                        self.lsp_pair = "LSP unavailable".into();
                    }
                }
                true
            }
            Note::Follow {
                caret,
                page,
                highlight,
            } => {
                if self.doc().session.selection().caret_offset() != caret
                    || self.doc().preview.mode.is_frozen()
                    || !self.preferences.follow_caret
                {
                    return false;
                }
                let changed = self.doc().preview.page != page
                    || self.doc().preview.highlight != Some(highlight);
                if !changed {
                    return false;
                }
                self.doc_mut().preview.page = page;
                self.doc_mut().preview.highlight = Some(highlight);
                self.push_preview_model();
                self.reveal_preview(tx);
                true
            }
            Note::Completions { version, items } => {
                if version != self.doc().session.version() || items == self.completions {
                    return false;
                }
                self.completions = items;
                self.completion_index = 0;
                true
            }
            Note::PollLsp => self.poll_lsp(),
            #[cfg(windows)]
            Note::PollOpen => self.poll_open(),
            Note::ClearFlash => {
                self.editor.flash_range(None);
                true
            }
            Note::DirtyClose { tab, choice } => match choice {
                DirtyCloseChoice::Cancel => false,
                DirtyCloseChoice::Discard => {
                    self.finish_close(tab);
                    true
                }
                DirtyCloseChoice::Save => {
                    self.pending_close = Some(tab);
                    if tab != self.active {
                        self.select_document(tab);
                    }
                    let force = self.doc().path.is_none();
                    self.save_dialog(force, tx);
                    true
                }
            },
        }
    }

    fn poll_lsp(&mut self) -> bool {
        let diagnostics = {
            let Ok(lsp) = self.lsp.lock() else {
                return false;
            };
            let Some(client) = lsp.as_ref() else {
                return false;
            };
            let Some(found) = client.diagnostics(&self.doc().session.buffer().as_text()) else {
                return false;
            };
            found
        };
        let (version, diagnostics) = diagnostics;
        if self.doc_mut().session.set_diagnostics(version, diagnostics) {
            self.sync_editor();
            true
        } else {
            false
        }
    }

    #[cfg(windows)]
    fn poll_open(&mut self) -> bool {
        let paths = shell::take_incoming();
        if paths.is_empty() {
            return false;
        }
        for path in paths.into_iter().filter(|path| is_openable_document(path)) {
            self.open_path_later(path);
        }
        false
    }

    fn apply_toolchain(&mut self, toolchain: TypstToolchain) {
        self.typst_version = toolchain.version.clone();
        let notify = self.bus.clone();
        let started = LspClient::start_watching(
            std::env::current_exe().unwrap_or(toolchain.executable.clone()),
            &toolchain.executable,
            &toolchain.version,
            move || notify.push(Note::PollLsp),
        )
        .ok();
        self.lsp_pair = started
            .as_ref()
            .map(|client| client.pair_identity.clone())
            .unwrap_or_else(|| "LSP unavailable".into());
        if let Ok(mut lsp) = self.lsp.lock() {
            *lsp = started;
        }
        match SidecarBackend::new(toolchain) {
            Ok(sidecar) => {
                self.backend = Arc::new(Mutex::new(ProductionBackend::Sidecar(sidecar)));
                self.sync_lsp();
                self.schedule_compile(Duration::ZERO);
            }
            Err(error) => self.compile_error = Some(error.to_string()),
        }
    }

    fn install_update(&mut self) {
        self.typst_update = UpdateState::Installing;
        self.mirror_prefs_status();
        let root = DiscoveryOptions::default().managed_root;
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let result = install_latest(&root).map_err(|error| error.to_string());
            bus.push(Note::Toolchain(result));
        });
    }

    fn doc_mut(&mut self) -> &mut Document {
        &mut self.documents[self.active]
    }
}

fn spawn_side_worker(
    side: Arc<SideQueue>,
    lsp: Arc<Mutex<Option<LspClient>>>,
    backend: Arc<Mutex<ProductionBackend>>,
    latest: Arc<AtomicU64>,
    pending: Arc<Mutex<Option<PendingCompile>>>,
    save_versions: Arc<Mutex<HashMap<String, u64>>>,
    bus: Bus,
) {
    std::thread::spawn(move || {
        loop {
            {
                let Ok(slot) = side.job.lock() else {
                    return;
                };
                let mut slot = slot;
                while slot.is_none() {
                    let Ok(next) = side.cv.wait(slot) else {
                        return;
                    };
                    slot = next;
                }
            }
            // Collapse a burst onto the newest key, off the UI thread.
            std::thread::sleep(Duration::from_millis(40));
            let Some(job) = side.job.lock().ok().and_then(|mut slot| slot.take()) else {
                continue;
            };
            let text = job.rope.to_string();
            if job.compile {
                let generation = latest.fetch_add(1, Ordering::AcqRel) + 1;
                publish_pending(
                    &pending,
                    PendingCompile {
                        generation,
                        source: text.clone(),
                        assets: job.assets.clone(),
                    },
                );
                launch_compile(CompileLaunch {
                    generation,
                    source: text.clone(),
                    assets: job.assets.clone(),
                    draft_id: job.draft_id.clone(),
                    version: job.version,
                    backend: Arc::clone(&backend),
                    latest: Arc::clone(&latest),
                    pending: Arc::clone(&pending),
                    bus: bus.clone(),
                    delay: Duration::ZERO,
                });
            }
            if let Ok(mut lsp) = lsp.lock()
                && let Some(client) = lsp.as_mut()
            {
                let _ = client.sync_document(&text, job.version);
            }
            if job.follow
                && let Some((page, highlight)) =
                    typheme_preview::PreviewState::caret_target(&job.regions, job.caret)
                && (page != job.page || Some(highlight) != job.highlight)
            {
                bus.push(Note::Follow {
                    caret: job.caret,
                    page,
                    highlight,
                });
            }
            let items = typheme_editor::completions(&text, job.caret);
            bus.push(Note::Completions {
                version: job.version,
                items,
            });
            if job.spell {
                let draft_id = job.draft_id.clone();
                let version = job.version;
                let spell_text = text.clone();
                let spell_bus = bus.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(280));
                    let issues = typheme_editor::spellcheck(&spell_text).1;
                    spell_bus.push(Note::Spell {
                        draft_id,
                        version,
                        issues,
                    });
                });
            }
            if job.autosave {
                if let Ok(mut versions) = save_versions.lock() {
                    versions.insert(job.draft_id.clone(), job.version);
                }
                let version = job.version;
                let draft_id = job.draft_id.clone();
                let versions = Arc::clone(&save_versions);
                let save_bus = bus.clone();
                let save_text = text.clone();
                let save_assets = job.assets.clone();
                let save_path = job.path.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    let current = save_versions_current(&versions, &draft_id, version);
                    if !current {
                        return;
                    }
                    if let Some(path) = save_path {
                        let result = SavePayload {
                            path,
                            text: save_text,
                            assets: save_assets,
                        }
                        .write()
                        .map_err(|error| error.to_string());
                        save_bus.push(Note::Autosaved { result, version });
                    } else {
                        let result = DraftPayload {
                            id: draft_id,
                            path: None,
                            text: save_text,
                            assets: save_assets,
                        }
                        .write()
                        .map(|_| PathBuf::new())
                        .map_err(|error| error.to_string());
                        save_bus.push(Note::Autosaved { result, version });
                    }
                });
            }
        }
    });
}

fn save_versions_current(
    versions: &Mutex<HashMap<String, u64>>,
    draft_id: &str,
    version: u64,
) -> bool {
    autosave_version_is_current(
        versions
            .lock()
            .ok()
            .and_then(|latest| latest.get(draft_id).copied()),
        version,
    )
}

struct CompileLaunch {
    generation: u64,
    source: String,
    assets: Vec<typheme_typst::AssetFile>,
    draft_id: String,
    version: u64,
    backend: Arc<Mutex<ProductionBackend>>,
    latest: Arc<AtomicU64>,
    pending: Arc<Mutex<Option<PendingCompile>>>,
    bus: Bus,
    delay: Duration,
}

fn publish_pending(slot: &Mutex<Option<PendingCompile>>, compile: PendingCompile) {
    if let Ok(mut guard) = slot.lock() {
        let replace = match guard.as_ref() {
            Some(current) => current.generation <= compile.generation,
            None => true,
        };
        if replace {
            *guard = Some(compile);
        }
    }
}

/// Bytes a live compile writes. The newest buffer replaces an in-flight
/// snapshot, so the sidecar cannot stay on `Hello\n#p` after `#pagebreak()`.
fn newest_compile_source<'a>(snapshot: &'a str, newest: &'a str) -> &'a str {
    if newest.is_empty() { snapshot } else { newest }
}

fn launch_compile(job: CompileLaunch) {
    let CompileLaunch {
        generation,
        source,
        assets,
        draft_id,
        version,
        backend,
        latest,
        pending,
        bus,
        delay,
    } = job;
    std::thread::spawn(move || {
        let index = StructureIndex::parse(&source);
        bus.push(Note::Structure {
            draft_id,
            version,
            index,
        });
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let partial_bus = bus.clone();
        let outcome = backend
            .lock()
            .map_err(|_| "Typst backend lock was poisoned".to_owned())
            .and_then(|mut guard| {
                let ready = pending
                    .lock()
                    .ok()
                    .and_then(|slot| slot.clone())
                    .unwrap_or_else(|| PendingCompile {
                        generation,
                        source: source.clone(),
                        assets,
                    });
                if latest.load(Ordering::Acquire) != ready.generation {
                    return Ok(None);
                }
                let text = newest_compile_source(&source, &ready.source).to_owned();
                let generation = ready.generation;
                let latest_for_compile = Arc::clone(&latest);
                guard
                    .compile_preview_progressive(
                        CompileReq {
                            source: text,
                            generation,
                            assets: ready.assets,
                        },
                        |partial| {
                            if latest.load(Ordering::Acquire) == generation {
                                partial_bus.push(Note::Compiled(Ok(partial)));
                            }
                        },
                        move || latest_for_compile.load(Ordering::Acquire) == generation,
                    )
                    .map(Some)
                    .map_err(|error| error.to_string())
            });
        match outcome {
            Ok(None) => {}
            Ok(Some(event)) => {
                if latest.load(Ordering::Acquire) == event.generation {
                    bus.push(Note::Compiled(Ok(event)));
                }
            }
            Err(error) => {
                let superseded = error.contains("compile superseded");
                if !superseded && latest.load(Ordering::Acquire) == generation {
                    bus.push(Note::Compiled(Err(error)));
                }
            }
        }
    });
}

fn command_char(event: &KeyEvent) -> Option<char> {
    match &event.key {
        Key::Command(ch) => Some(ch.to_ascii_lowercase()),
        Key::Text(text) if event.mods.cmd => text.chars().next().map(|ch| ch.to_ascii_lowercase()),
        _ => None,
    }
}

pub fn is_openable_document(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("typ"))
}

fn startup_file() -> Option<PathBuf> {
    std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|path| is_openable_document(path))
}

fn map_dirty_close(result: rfd::MessageDialogResult) -> DirtyCloseChoice {
    match result {
        rfd::MessageDialogResult::Yes => DirtyCloseChoice::Save,
        rfd::MessageDialogResult::No => DirtyCloseChoice::Discard,
        rfd::MessageDialogResult::Cancel | rfd::MessageDialogResult::Custom(_) => {
            DirtyCloseChoice::Cancel
        }
        _ => DirtyCloseChoice::Cancel,
    }
}

pub fn version_is_newer(latest: &str, current: &str) -> bool {
    let parse = |value: &str| -> Vec<u64> {
        value
            .trim()
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    parse(latest) > parse(current)
}

#[cfg(test)]
pub fn should_autosave_to_disk(autosave_enabled: bool, has_path: bool) -> bool {
    autosave_enabled && has_path
}

fn autosave_version_is_current(latest: Option<u64>, version: u64) -> bool {
    latest == Some(version)
}

/// Headless check: a Hebrew keystroke lands in the rope and the viewport raster
/// is not blank paper.
#[cfg(test)]
pub fn typing_updates_buffer_and_raster() {
    use rune::{Env, Runtime};
    let mut runtime = Runtime::new(
        App::fixture(),
        crate::view::view,
        (1000.0, 700.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    runtime.on_key = Some(App::on_key);
    runtime.frame(0.0);
    let before = runtime.state.doc().session.buffer().len_chars();
    runtime.key(KeyEvent {
        key: Key::Text("א".into()),
        mods: rune::Mods::default(),
    });
    runtime.frame(0.0);
    let text = runtime.state.doc().session.buffer().as_text();
    assert!(
        text.contains('א'),
        "expected the committed character, got {text:?}"
    );
    assert!(runtime.state.doc().session.buffer().len_chars() > before);
    let (_w, _h, rgba) = runtime.state.editor.render();
    let paper = typheme_ui::tokens::color_bytes(Palette::light().paper_editor);
    assert!(rgba.as_chunks::<4>().0.iter().any(|px| *px != paper));
}

#[cfg(test)]
#[test]
fn find_open_seeds_the_selection_and_replace_uses_it() {
    use rune::{Env, Runtime};
    let mut runtime = Runtime::new(
        App::fixture(),
        crate::view::view,
        (1000.0, 700.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    runtime.on_key = Some(App::on_key);
    runtime.frame(0.0);
    runtime.update(|app, _| {
        app.doc_mut().session.insert("FINDTOKEN\nsecond line\n");
        let full = app.doc().session.buffer().as_text();
        let byte = full.find("FINDTOKEN").expect("token");
        let start = full[..byte].chars().count();
        app.doc_mut().session.select(
            start,
            typheme_editor::Caret::new(
                start + "FINDTOKEN".chars().count(),
                typheme_editor::Affinity::After,
            ),
        );
    });
    runtime.key(KeyEvent {
        key: Key::Command('f'),
        mods: rune::Mods::default(),
    });
    runtime.frame(0.0);
    assert_eq!(runtime.state.doc().find.query, "FINDTOKEN");
    assert_eq!(runtime.state.find_query.text, "FINDTOKEN");
    assert!(runtime.state.find_query.focused);
    let focused = runtime
        .elements()
        .into_iter()
        .find(|element| element.focused)
        .and_then(|element| element.key);
    assert_eq!(
        focused.as_deref(),
        Some("input"),
        "the find field should hold keyboard focus"
    );

    runtime.update(|app, _| {
        let full = app.doc().session.buffer().as_text();
        let start_byte = full.find("FINDTOKEN").expect("token");
        let end_byte = full.find("second").expect("second") + "second".len();
        let start = full[..start_byte].chars().count();
        let end = full[..end_byte].chars().count();
        app.doc_mut().session.select(
            start,
            typheme_editor::Caret::new(end, typheme_editor::Affinity::After),
        );
    });
    runtime.key(KeyEvent {
        key: Key::Command('f'),
        mods: rune::Mods::default(),
    });
    runtime.frame(0.0);
    assert_eq!(
        runtime.state.doc().find.query,
        "FINDTOKEN",
        "a selection that crosses a newline must not replace the query"
    );

    runtime.update(|app, tx| {
        app.find_replace.replace_text("REPLACED");
        app.replace_current(tx);
    });
    let text = runtime.state.doc().session.buffer().as_text();
    assert!(text.contains("REPLACED"), "{text}");
    assert!(!text.contains("FINDTOKEN"), "{text}");

    runtime.key(KeyEvent {
        key: Key::Escape,
        mods: rune::Mods::default(),
    });
    runtime.frame(0.0);
    assert!(!runtime.state.doc().find.open);
    assert!(!runtime.state.find_query.focused);
}

#[cfg(test)]
#[test]
fn pasting_an_image_inserts_it_into_the_rope() {
    use rune::{ClipboardContent, ClipboardImage, Env, Runtime};
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer
            .write_image_data(&[0x0f, 0x5c, 0x61, 0xff])
            .expect("png pixel");
    }
    let image = ClipboardImage::from_png(png_bytes.clone()).expect("clipboard png");
    let clipboard = rune::clipboard::memory();
    clipboard.set_content(ClipboardContent::new("").with_image(image));
    let mut runtime = Runtime::new(
        App::fixture(),
        crate::view::view,
        (1000.0, 700.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    runtime.use_clipboard(&clipboard);
    runtime.on_key = Some(App::on_key);
    runtime.frame(0.0);
    runtime.key(KeyEvent {
        key: Key::Command('v'),
        mods: rune::Mods::default(),
    });
    runtime.frame(0.0);
    runtime.frame(0.0);
    let text = runtime.state.doc().session.buffer().as_text();
    assert!(
        text.contains("#image(\"assets/pasted-"),
        "paste should land in the rope, got {text:?}"
    );
    let asset = runtime
        .state
        .doc()
        .assets
        .iter()
        .find(|asset| asset.path.contains("pasted-"))
        .expect("pasted asset");
    assert_eq!(asset.bytes, png_bytes);
}

#[cfg(test)]
#[test]
fn compile_source_does_not_stop_at_a_partial_hash() {
    let partial = "Hello\n#p";
    let full = "Hello\n#pagebreak()\nWorld";
    let source = newest_compile_source(partial, full);
    assert_eq!(source, full);
    assert!(
        source.contains("#pagebreak()") && source.contains("World"),
        "compile source stopped at a partial #p: {source:?}"
    );
    assert!(
        !source.ends_with("#p"),
        "compile source stopped at a partial #p: {source:?}"
    );
}

#[cfg(test)]
#[test]
fn newer_autosave_supersedes_the_older_write() {
    assert!(!autosave_version_is_current(Some(2), 1));
    assert!(autosave_version_is_current(Some(2), 2));
    assert!(!autosave_version_is_current(None, 2));
}
