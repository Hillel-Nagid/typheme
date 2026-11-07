//! Preferences as its own top-level Rune window (own caption and native window),
//! hidden until Edit › Preferences… / Ctrl+, opens it.
//!
//! The draft lives in this window. OK posts the draft to the main session.
//! Show line numbers is applied immediately, matching the iced preferences window.
//! Closing the window discards every other unapplied change.

use std::sync::{Arc, Mutex, OnceLock};

use rune::{
    AppHandle, FileDialogOptions, Key, KeyEvent, TextEdit, TextStyle, Tx, WindowHandle, col, el,
    row, text, text_input,
};
use rune_kit::{Kit, Switch, TextInput};
use typheme_ui::{Mode, Palette};

use crate::app::UpdateState;
use crate::chrome::{ghost, marked, primary, shell_kit};
use crate::prefs::{EditorFont, Preferences, PrefsSection, ThemePreference};

static LINK: OnceLock<PrefsLink> = OnceLock::new();
static BUS: OnceLock<Arc<Mutex<Vec<PrefsCommand>>>> = OnceLock::new();

pub struct PrefsLink {
    pub handle: AppHandle<PrefsWindow>,
    pub window: WindowHandle,
}

pub fn install_prefs_link(link: PrefsLink) {
    let _ = LINK.set(link);
}

pub fn prefs_link() -> Option<&'static PrefsLink> {
    LINK.get()
}

pub fn prefs_bus() -> Arc<Mutex<Vec<PrefsCommand>>> {
    BUS.get_or_init(|| Arc::new(Mutex::new(Vec::new()))).clone()
}

pub fn take_prefs_commands() -> Vec<PrefsCommand> {
    BUS.get()
        .and_then(|bus| bus.lock().ok())
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct PrefsSnapshot {
    pub draft: Preferences,
    pub typst_version: String,
    pub update: UpdateState,
    pub mode: Mode,
}

#[derive(Clone, Debug)]
pub enum PrefsCommand {
    Apply(Preferences),
    /// Live, before OK, as the iced preferences window wrote line numbers immediately.
    LineNumbers(bool),
    CheckUpdates,
    Toolchain(std::path::PathBuf),
}

pub struct PrefsWindow {
    draft: Preferences,
    section: PrefsSection,
    font_size: TextEdit,
    typst_path: TextEdit,
    typst_version: String,
    update: UpdateState,
    mode: Mode,
    applied: bool,
    bus: Arc<Mutex<Vec<PrefsCommand>>>,
}

impl PrefsWindow {
    pub fn boot() -> Self {
        Self::with_bus(prefs_bus())
    }

    pub fn with_bus(bus: Arc<Mutex<Vec<PrefsCommand>>>) -> Self {
        let draft = Preferences::default();
        Self {
            font_size: TextEdit::new(format!("{}", draft.editor_font_size as u32)),
            typst_path: TextEdit::new(draft.typst_path_override.clone()),
            draft,
            section: PrefsSection::Editor,
            typst_version: "embedded fallback".into(),
            update: UpdateState::Idle,
            mode: Mode::Light,
            applied: false,
            bus,
        }
    }

    pub fn load(&mut self, snapshot: PrefsSnapshot) {
        self.font_size
            .replace_text(format!("{}", snapshot.draft.editor_font_size as u32));
        self.typst_path
            .replace_text(snapshot.draft.typst_path_override.clone());
        self.draft = snapshot.draft;
        self.section = PrefsSection::Editor;
        self.typst_version = snapshot.typst_version;
        self.update = snapshot.update;
        self.mode = snapshot.mode;
        self.applied = false;
    }

    pub fn set_status(&mut self, version: String, update: UpdateState) {
        self.typst_version = version;
        self.update = update;
    }

    pub fn on_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if matches!(event.key, Key::Escape) {
            self.cancel(tx);
            true
        } else {
            false
        }
    }

    pub fn on_close(&mut self, _tx: &mut Tx) {
        self.applied = false;
    }

    pub fn ok(&mut self, tx: &mut Tx) {
        self.capture_fields();
        self.applied = true;
        self.push(PrefsCommand::Apply(self.draft.clone()));
        tx.close_window();
    }

    pub fn cancel(&mut self, tx: &mut Tx) {
        self.applied = true;
        tx.close_window();
    }

    fn capture_fields(&mut self) {
        if let Ok(size) = self.font_size.text.parse::<f32>() {
            self.draft.editor_font_size = size.clamp(10.0, 28.0);
        }
        self.draft.typst_path_override = self.typst_path.text.clone();
    }

    fn push(&self, command: PrefsCommand) {
        if let Ok(mut queue) = self.bus.lock() {
            queue.push(command);
        }
    }
}

pub fn prefs_view(window: &PrefsWindow, _: &mut rune::Cx<PrefsWindow>) -> rune::El {
    let palette = Palette::for_mode(window.mode);
    let kit = shell_kit(window.mode == Mode::Dark, &palette);
    let sections = ["Editor", "Preview", "Appearance", "Typst", "Files"];
    let mut nav = col().w(168.0).gap(2.0);
    for (index, label) in sections.iter().enumerate() {
        let selected = PrefsSection::ALL.get(index).copied() == Some(window.section);
        let button = if selected {
            marked(*label)
        } else {
            ghost(*label)
        };
        nav = nav.child(
            button
                .expanded(selected)
                .on_press(move |window: &mut PrefsWindow| {
                    if let Some(section) = PrefsSection::ALL.get(index).copied() {
                        window.section = section;
                    }
                })
                .build(&kit),
        );
    }
    let body = match window.section {
        PrefsSection::Editor => editor_section(window, &kit),
        PrefsSection::Preview => preview_section(window, &kit),
        PrefsSection::Appearance => appearance_section(window, &kit),
        PrefsSection::Typst => typst_section(window, &kit),
        PrefsSection::Files => files_section(window, &kit),
    };
    col()
        .w_full()
        .h_full()
        .fill(kit.c.page)
        .padding(20.0)
        .gap(16.0)
        .child(
            text("Preferences")
                .font(TextStyle::new(18.0, 560.0).lh(24.0))
                .color(kit.c.text_base),
        )
        .child(
            row().grow(1.0).min_h(0.0).gap(16.0).child(nav).child(
                col()
                    .fill(kit.c.bg_base)
                    .radius(kit.radius.lg)
                    .border(1.0, kit.c.border_muted)
                    .padding(16.0)
                    .grow(1.0)
                    .min_h(0.0)
                    .child(body),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(
                    ghost("Cancel")
                        .on_press_tx(|window: &mut PrefsWindow, tx| window.cancel(tx))
                        .build(&kit)
                        .key("prefs-cancel"),
                )
                .child(
                    primary("OK")
                        .on_press_tx(|window: &mut PrefsWindow, tx| window.ok(tx))
                        .build(&kit)
                        .key("prefs-ok"),
                ),
        )
}

fn editor_section(window: &PrefsWindow, kit: &Kit) -> rune::El {
    let fonts = ["Segoe UI", "Cascadia Mono", "Consolas", "System Mono"];
    let mut font_row = row().gap(6.0);
    for (index, label) in fonts.iter().enumerate() {
        let selected = EditorFont::ALL.get(index).copied() == Some(window.draft.editor_font);
        let shown = if selected {
            format!("[{label}]")
        } else {
            (*label).to_owned()
        };
        let button = if selected {
            marked(shown)
        } else {
            ghost(shown)
        };
        font_row = font_row.child(
            button
                .on_press(move |window: &mut PrefsWindow| {
                    if let Some(font) = EditorFont::ALL.get(index).copied() {
                        window.draft.editor_font = font;
                    }
                })
                .build(kit),
        );
    }
    let sample_size = window
        .font_size
        .text
        .parse::<f32>()
        .unwrap_or(window.draft.editor_font_size)
        .clamp(10.0, 28.0);
    col()
        .gap(12.0)
        .child(
            text("Font family")
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        )
        .child(font_row)
        .child(text("Size").font(kit.ty.small).color(kit.c.text_muted))
        .child(
            text_input(&window.font_size, kit.ty.ui)
                .key("prefs-font-size")
                .single_line()
                .w(80.0)
                .on_edit(|window: &mut PrefsWindow| &mut window.font_size),
        )
        .child(
            text("שלום · Hello — sample line")
                .key("prefs-sample")
                .font(TextStyle::new(sample_size, 450.0))
                .color(kit.c.text_base),
        )
        .child(toggle(
            kit,
            "prefs-word-wrap",
            window.draft.word_wrap,
            if window.draft.word_wrap {
                "Word wrap: On"
            } else {
                "Word wrap: Off"
            },
            |window: &mut PrefsWindow| window.draft.word_wrap = !window.draft.word_wrap,
        ))
        .child(toggle(
            kit,
            "prefs-line-numbers",
            window.draft.show_line_numbers,
            if window.draft.show_line_numbers {
                "Show line numbers: On"
            } else {
                "Show line numbers: Off"
            },
            |window: &mut PrefsWindow| {
                window.draft.show_line_numbers = !window.draft.show_line_numbers;
                window.push(PrefsCommand::LineNumbers(window.draft.show_line_numbers));
            },
        ))
        .child(toggle(
            kit,
            "prefs-spellcheck",
            window.draft.spellcheck,
            if window.draft.spellcheck {
                "Spellcheck: On"
            } else {
                "Spellcheck: Off"
            },
            |window: &mut PrefsWindow| window.draft.spellcheck = !window.draft.spellcheck,
        ))
        .child(
            text("Spell languages stay gated until spellcheck is on.")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        )
}

fn preview_section(window: &PrefsWindow, kit: &Kit) -> rune::El {
    col()
        .gap(8.0)
        .child(
            text("Default zoom: Fit width")
                .font(kit.ty.ui)
                .color(kit.c.text_base),
        )
        .child(
            text("Frozen keeps the current pages and does not refresh them while you edit.")
                .font(kit.ty.ui)
                .color(kit.c.text_muted),
        )
        .child(toggle(
            kit,
            "prefs-follow-caret",
            window.draft.follow_caret,
            if window.draft.follow_caret {
                "Follow caret in preview: On"
            } else {
                "Follow caret in preview: Off"
            },
            |window: &mut PrefsWindow| window.draft.follow_caret = !window.draft.follow_caret,
        ))
}

fn appearance_section(window: &PrefsWindow, kit: &Kit) -> rune::El {
    let themes = [
        (ThemePreference::System, "System"),
        (ThemePreference::Light, "Light"),
        (ThemePreference::Dark, "Dark"),
    ];
    let mut row_el = row().gap(6.0);
    for (theme, label) in themes {
        let selected = window.draft.theme == theme;
        let shown = if selected {
            format!("[{label}]")
        } else {
            label.to_owned()
        };
        let button = if selected {
            marked(shown)
        } else {
            ghost(shown)
        };
        row_el = row_el.child(
            button
                .on_press(move |window: &mut PrefsWindow| window.draft.theme = theme)
                .build(kit),
        );
    }
    col()
        .gap(8.0)
        .child(text("Theme").font(kit.ty.small).color(kit.c.text_muted))
        .child(row_el)
}

fn typst_section(window: &PrefsWindow, kit: &Kit) -> rune::El {
    let update = match window.update {
        UpdateState::Idle => "Check for updates".to_owned(),
        UpdateState::Checking => "Checking…".to_owned(),
        UpdateState::UpToDate => "Up to date — check again".to_owned(),
        UpdateState::Available => "Update available — install now".to_owned(),
        UpdateState::Installing => "Installing…".to_owned(),
        UpdateState::Failed => "Update failed — retry".to_owned(),
    };
    let version = if window.typst_version.is_empty() {
        "unknown"
    } else {
        window.typst_version.as_str()
    };
    col()
        .gap(10.0)
        .child(
            text(format!("Active toolchain: Typst {version} · LSP paired"))
                .font(kit.ty.ui)
                .color(kit.c.text_base),
        )
        .child(
            text("Typst executable override")
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        )
        .child(
            TextInput::new(&window.typst_path)
                .placeholder("Path to typst")
                .width(Some(360.0))
                .on_edit(|window: &mut PrefsWindow| &mut window.typst_path)
                .build(kit),
        )
        .child(
            ghost("Choose Typst…")
                .on_press_tx(|window: &mut PrefsWindow, tx| choose_typst(window, tx))
                .build(kit)
                .key("prefs-choose-typst"),
        )
        .child(
            ghost(update)
                .on_press(|window: &mut PrefsWindow| window.push(PrefsCommand::CheckUpdates))
                .build(kit)
                .key("prefs-check-updates"),
        )
        .child(toggle(
            kit,
            "prefs-install-updates",
            window.draft.typst_install_updates,
            if window.draft.typst_install_updates {
                "When updates exist, install and use: On"
            } else {
                "When updates exist, install and use: Off"
            },
            |window: &mut PrefsWindow| {
                window.draft.typst_install_updates = !window.draft.typst_install_updates;
            },
        ))
        .child(
            text("Updates are opt-in. Typheme never silently upgrades Typst.")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        )
}

fn files_section(window: &PrefsWindow, kit: &Kit) -> rune::El {
    col()
        .gap(8.0)
        .child(toggle(
            kit,
            "prefs-autosave",
            window.draft.autosave,
            if window.draft.autosave {
                "Autosave: On"
            } else {
                "Autosave: Off"
            },
            |window: &mut PrefsWindow| window.draft.autosave = !window.draft.autosave,
        ))
        .child(
            text("Saves changes to files that already exist on disk.")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        )
        .child(
            text("Untitled buffers are never autosaved.")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        )
        .child(
            text("Recent files feed the OS jump list (12 by default).")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        )
}

fn choose_typst(window: &mut PrefsWindow, tx: &mut Tx) {
    let bus = Arc::clone(&window.bus);
    let options = FileDialogOptions {
        title: "Choose Typst executable".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, move |_window: &mut PrefsWindow, result, _| {
        if let Ok(Some(path)) = result
            && let Ok(mut queue) = bus.lock()
        {
            queue.push(PrefsCommand::Toolchain(path));
        }
    });
}

fn toggle(
    kit: &Kit,
    key: &'static str,
    on: bool,
    label: &str,
    toggle: impl Fn(&mut PrefsWindow) + 'static,
) -> rune::El {
    Switch::new(on)
        .label(label)
        .control_size(rune_kit::ControlSize::Mini)
        .on_toggle(toggle)
        .build(kit)
        .key(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn line_numbers_post_immediately_and_ok_posts_the_draft() {
        let bus = Arc::new(Mutex::new(Vec::new()));
        let mut window = PrefsWindow::with_bus(Arc::clone(&bus));
        window.load(PrefsSnapshot {
            draft: Preferences::default(),
            typst_version: "0.13.0".into(),
            update: UpdateState::Idle,
            mode: Mode::Light,
        });
        let mut runtime = Runtime::new(
            window,
            prefs_view,
            (880.0, 640.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        runtime.frame(0.0);
        assert!(
            runtime.find("prefs-sample").is_some(),
            "the HE+EN sample is in the preferences window"
        );
        let (x, y) = runtime
            .find("prefs-line-numbers")
            .expect("line number control");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.0);
        let (x, y) = runtime.find("prefs-ok").expect("ok");
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.0);
        let notes = bus.lock().unwrap().clone();
        assert!(
            notes
                .iter()
                .any(|note| matches!(note, PrefsCommand::LineNumbers(false))),
            "line numbers apply before OK, got {notes:?}"
        );
        let applied = notes.iter().find_map(|note| match note {
            PrefsCommand::Apply(draft) => Some(draft),
            _ => None,
        });
        let applied = applied.expect("OK posts the draft");
        assert!(!applied.show_line_numbers);
        assert!((applied.editor_font_size - 15.0).abs() < f32::EPSILON);
        assert_eq!(applied.editor_font, EditorFont::SegoeUi);
    }
}
