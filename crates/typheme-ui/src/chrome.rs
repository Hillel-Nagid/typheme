use iced::mouse;
use iced::widget::{
    button, column, container, mouse_area, row, scrollable, space, stack, text, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length, Padding, Shadow, Vector};

use typheme_preview::FollowMode;

use crate::Message as AppMessage;
use crate::tokens::{
    FONT_SIZE_UI, Palette, RADIUS_CONTROL, RADIUS_PAGE, SIZE_PREVIEW_HEADER, SIZE_STATUS,
    SIZE_TABSTRIP, SPACE_EDITOR_PADDING, SPACE_WINDOW_INSET,
};

#[derive(Debug, Clone)]
pub enum Message {
    NewDocument,
    OpenDocument,
    SaveDocument,
    SaveDocumentAs,
    ToggleOutline,
    ToggleLabels,
    JumpToStructure(usize),
    ToggleSymbols,
    SymbolQueryChanged(String),
    InsertSymbol(String),
    ToggleFocus,
    ToggleTheme,
    ChooseToolchain,
    DragWindow,
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    TogglePreview,
    ToggleFrozen,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PrevPage,
    NextPage,
    ExportPdf,
    SelectTab(usize),
    CloseTab(usize),
    FindChanged(String),
    ReplaceChanged(String),
    FindNext,
    FindPrev,
    ReplaceCurrent,
    CloseFind,
    ToggleFindCase,
    Menu(MenuId),
    CloseMenu,
    MenuAction(Action),
    ToggleDiagnostics,
    CloseDiagnostics,
    DiagnosticFilter(String),
    JumpDiagnostic(usize),
    DiagnosticsDragStart,
    DiagnosticsDrag(f32),
    DiagnosticsDragEnd,
    SplitDragStart,
    SplitDrag(f32),
    SplitDragEnd,
    DrawerEdgeStart,
    DrawerEdge(f32),
    DrawerEdgeEnd,
    CommandQuery(String),
    ToggleCommandPalette,
    CloseCommandPalette,
    RunPalette,
    DismissAbout,
    OpenPreferences,
    PreferencesSection(usize),
    PreferencesFont(usize),
    PreferencesFontSize(String),
    PreferencesToggleSpellcheck,
    PreferencesToggleWordWrap,
    PreferencesToggleLineNumbers,
    PreferencesTheme(usize),
    PreferencesTypstPath(String),
    PreferencesToggleAutosave,
    PreferencesToggleInstallUpdates,
    PreferencesCheckTypstUpdates,
    PreferencesCancel,
    PreferencesApply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuId {
    File,
    Edit,
    View,
    Document,
    Help,
    Recent,
    Zoom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    New,
    Open,
    OpenRecent(usize),
    Save,
    SaveAs,
    Close,
    ExportPdf,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Find,
    Replace,
    Preferences,
    SelectAll,
    TogglePreview,
    ToggleOutline,
    ToggleLabels,
    ToggleDiagnostics,
    ToggleLineNumbers,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ZoomActual,
    ToggleFocus,
    InsertSymbol,
    TypstDocs,
    About,
}

#[derive(Debug, Clone)]
pub struct DiagRow {
    pub error: bool,
    pub message: String,
    pub location: String,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerMode {
    Outline,
    Labels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypstUpdateUi {
    #[default]
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable,
    Installing,
    Failed,
}

pub struct Chrome {
    pub palette: Palette,
    pub tabs: Vec<String>,
    pub active_tab: usize,
    pub preview_visible: bool,
    pub follow: FollowMode,
    pub page: u32,
    pub page_count: u32,
    pub zoom_percent: u16,
    pub status: String,
    pub drawer: Option<DrawerMode>,
    pub headings: Vec<(u8, String, usize)>,
    pub labels: Vec<(String, usize)>,
    pub symbol_picker: bool,
    pub symbol_query: String,
    pub focus_mode: bool,
    pub document_title: String,
    pub menu: Option<MenuId>,
    pub recent: Vec<String>,
    pub command_palette: bool,
    pub command_query: String,
    pub diagnostics_open: bool,
    pub diagnostics_height: f32,
    pub diagnostic_rows: Vec<DiagRow>,
    pub diagnostic_filter: String,
    pub diagnostic_selected: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub about: bool,
    pub split: f32,
    pub drawer_width: f32,
    pub preferences_open: bool,
    pub preferences_section: usize,
    pub preferences_font: usize,
    pub preferences_font_size: String,
    pub preferences_spellcheck: bool,
    pub preferences_word_wrap: bool,
    pub preferences_show_line_numbers: bool,
    pub preferences_theme: usize,
    pub preferences_typst_path: String,
    pub preferences_autosave: bool,
    pub preferences_typst_version: String,
    pub preferences_install_updates: bool,
    pub preferences_typst_update: TypstUpdateUi,
    pub find_case_sensitive: bool,
}

pub fn view<'a>(
    chrome: Chrome,
    editor: Element<'a, AppMessage>,
    preview: Element<'a, AppMessage>,
    find: Option<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let p = chrome.palette;

    let editor: Element<'_, AppMessage> = if let Some(mode) = chrome.drawer {
        row![
            structure_drawer(&chrome, mode),
            mouse_area(
                container(space::vertical())
                    .width(6)
                    .height(Fill)
                    .style(move |_| fill(p.hairline)),
            )
            .interaction(mouse::Interaction::ResizingHorizontally)
            .on_press(AppMessage::Chrome(Message::DrawerEdgeStart))
            .on_move(|point| AppMessage::Chrome(Message::DrawerEdge(point.x)))
            .on_release(AppMessage::Chrome(Message::DrawerEdgeEnd)),
            editor_pane(editor, p).width(Fill),
        ]
        .height(Fill)
        .into()
    } else {
        editor_pane(editor, p).width(Fill).into()
    };

    let editor_share = (chrome.split * 100.0).round().clamp(28.0, 72.0) as u16;
    let preview_share = 100 - editor_share;
    let splitter = mouse_area(
        container(space::vertical())
            .width(6)
            .height(Fill)
            .style(move |_| fill(p.hairline)),
    )
    .interaction(mouse::Interaction::ResizingHorizontally)
    .on_press(AppMessage::Chrome(Message::SplitDragStart))
    .on_move(|point| AppMessage::Chrome(Message::SplitDrag(point.x)))
    .on_release(AppMessage::Chrome(Message::SplitDragEnd));
    let body: Element<'_, AppMessage> = if chrome.preview_visible {
        row![
            container(editor).width(Length::FillPortion(editor_share)),
            splitter,
            preview_pane(&chrome, preview).width(Length::FillPortion(preview_share)),
        ]
        .height(Fill)
        .into()
    } else {
        row![editor].height(Fill).into()
    };
    let body = if chrome.diagnostics_open && !chrome.focus_mode {
        column![body, diagnostics_drawer(&chrome)]
            .height(Fill)
            .into()
    } else {
        body
    };

    let mut layout = if chrome.focus_mode {
        column![]
    } else {
        column![menu_bar(&chrome), tab_strip(&chrome)]
    };
    if let Some(find) = find {
        layout = layout.push(find);
    }
    if chrome.symbol_picker {
        layout = layout.push(symbol_picker(&chrome));
    }
    if chrome.command_palette {
        layout = layout.push(command_palette(&chrome));
    }
    if chrome.about {
        layout = layout.push(about_bar(p));
    }
    layout = layout.push(
        container(body)
            .padding(SPACE_WINDOW_INSET)
            .width(Fill)
            .height(Fill)
            .style(move |_| fill(p.desk)),
    );
    if !chrome.focus_mode {
        layout = layout.push(status_line(&chrome));
    }

    let shell = container(layout.width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .style(move |_| fill(p.desk));

    if let Some(menu) = chrome.menu {
        stack![
            shell,
            mouse_area(space::horizontal().width(Fill).height(Fill))
                .on_press(AppMessage::Chrome(Message::CloseMenu)),
            menu_popup(&chrome, menu),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    } else {
        shell.into()
    }
}

pub fn find_bar<'a>(
    query: &'a str,
    replacement: &'a str,
    current: usize,
    matches: usize,
    case_sensitive: bool,
    p: Palette,
) -> Element<'a, AppMessage> {
    let count = if matches == 0 {
        "No matches".to_owned()
    } else {
        format!("{}/{}", current + 1, matches)
    };
    let case_label = if case_sensitive { "Aa" } else { "aa" };
    container(
        row![
            text_input("Find", query)
                .id("typheme-find-input")
                .on_input(|value| AppMessage::Chrome(Message::FindChanged(value)))
                .on_submit(AppMessage::Chrome(Message::FindNext))
                .padding([5, 8]),
            text(count).size(FONT_SIZE_UI).color(p.text_secondary),
            ghost_button(case_label, Message::ToggleFindCase, p),
            ghost_button("Prev", Message::FindPrev, p),
            ghost_button("Next", Message::FindNext, p),
            text_input("Replace", replacement)
                .on_input(|value| AppMessage::Chrome(Message::ReplaceChanged(value)))
                .on_submit(AppMessage::Chrome(Message::ReplaceCurrent))
                .padding([5, 8]),
            ghost_button("Replace", Message::ReplaceCurrent, p),
            ghost_button("×", Message::CloseFind, p),
        ]
        .align_y(Alignment::Center)
        .spacing(8)
        .padding([4, 16]),
    )
    .width(Fill)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn symbol_picker(chrome: &Chrome) -> Element<'static, AppMessage> {
    const SYMBOLS: &[(&str, &str)] = &[
        ("alpha", "α"),
        ("beta", "β"),
        ("gamma", "γ"),
        ("lambda", "λ"),
        ("sum", "∑"),
        ("integral", "∫"),
        ("arrow right", "→"),
        ("arrow left", "←"),
        ("not equal", "≠"),
        ("approximately", "≈"),
        ("infinity", "∞"),
        ("hebrew alef", "א"),
    ];
    let p = chrome.palette;
    let query = chrome.symbol_query.to_lowercase();
    let mut results = row![
        text_input("Search symbols", &chrome.symbol_query)
            .on_input(|value| AppMessage::Chrome(Message::SymbolQueryChanged(value)))
            .padding([5, 8])
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    for (name, symbol) in SYMBOLS
        .iter()
        .filter(|(name, symbol)| {
            query.is_empty() || name.contains(&query) || symbol.contains(&query)
        })
        .take(8)
    {
        results = results.push(ghost_button_owned(
            format!("{symbol} {name}"),
            Message::InsertSymbol((*symbol).to_owned()),
            p,
        ));
    }
    results = results.push(ghost_button("×", Message::ToggleSymbols, p));
    container(results.padding([4, 16]))
        .width(Fill)
        .style(move |_| fill(p.desk_elevated))
        .into()
}

fn tab_strip(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let tabs = chrome
        .tabs
        .iter()
        .enumerate()
        .fold(row![], |tabs, (index, label)| {
            let active = index == chrome.active_tab;
            tabs.push(
                row![
                    button(
                        column![
                            text(label.clone()).size(FONT_SIZE_UI).color(if active {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }),
                            container(space::horizontal())
                                .width(72)
                                .height(2)
                                .style(move |_| {
                                    fill(if active { p.accent } else { p.desk_elevated })
                                }),
                        ]
                        .spacing(4)
                        .align_x(Alignment::Start),
                    )
                    .on_press(AppMessage::Chrome(Message::SelectTab(index)))
                    .padding([4, 8])
                    .style(move |_, status| {
                        let background = if matches!(status, button::Status::Hovered) {
                            p.paper_editor
                        } else {
                            p.desk_elevated
                        };
                        button::Style {
                            background: Some(Background::Color(background)),
                            text_color: p.text_primary,
                            border: Border::default(),
                            ..button::Style::default()
                        }
                    }),
                    button(text("×").size(FONT_SIZE_UI).color(p.text_mute))
                        .on_press(AppMessage::Chrome(Message::CloseTab(index)))
                        .padding([4, 6])
                        .style(move |_, status| ghost_style(p, status)),
                ]
                .align_y(Alignment::Center)
                .spacing(0),
            )
        });
    container(
        row![tabs, space::horizontal()]
            .align_y(Alignment::End)
            .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_TABSTRIP)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn structure_drawer(chrome: &Chrome, mode: DrawerMode) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let title = match mode {
        DrawerMode::Outline => "Outline",
        DrawerMode::Labels => "Labels",
    };
    let entries: Vec<(String, usize)> = match mode {
        DrawerMode::Outline => chrome
            .headings
            .iter()
            .map(|(level, title, offset)| {
                (
                    format!("{}{}", "  ".repeat(level.saturating_sub(1) as usize), title),
                    *offset,
                )
            })
            .collect(),
        DrawerMode::Labels => chrome
            .labels
            .iter()
            .map(|(name, offset)| (format!("<{name}>"), *offset))
            .collect(),
    };
    let mut content = column![
        row![
            text(title).size(FONT_SIZE_UI).color(p.text_primary),
            space::horizontal(),
            ghost_button(
                "×",
                match mode {
                    DrawerMode::Outline => Message::ToggleOutline,
                    DrawerMode::Labels => Message::ToggleLabels,
                },
                p,
            ),
        ]
        .align_y(Alignment::Center)
    ]
    .spacing(4);
    if entries.is_empty() {
        content = content.push(
            text(format!("No {} found", title.to_lowercase()))
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
        );
    } else {
        for (label, offset) in entries {
            content = content.push(
                button(text(label).size(FONT_SIZE_UI).color(p.text_secondary))
                    .on_press(AppMessage::Chrome(Message::JumpToStructure(offset)))
                    .width(Fill)
                    .padding([5, 6])
                    .style(move |_, _| button::Style {
                        background: None,
                        text_color: p.text_secondary,
                        border: Border::default(),
                        ..button::Style::default()
                    }),
            );
        }
    }
    container(scrollable(content).height(Fill))
        .width(chrome.drawer_width)
        .height(Fill)
        .padding(10)
        .style(move |_| fill(p.desk_elevated))
        .into()
}

fn editor_pane(
    editor: Element<'_, AppMessage>,
    p: Palette,
) -> container::Container<'_, AppMessage> {
    container(editor)
        .padding(SPACE_EDITOR_PADDING)
        .width(Fill)
        .height(Fill)
        .style(move |_| paper(p.paper_editor, p.hairline, RADIUS_PAGE))
}

fn preview_pane<'a>(
    chrome: &Chrome,
    preview: Element<'a, AppMessage>,
) -> container::Container<'a, AppMessage> {
    let p = chrome.palette;
    container(
        column![
            preview_header(chrome),
            container(preview)
                .padding(SPACE_EDITOR_PADDING)
                .width(Fill)
                .height(Fill)
                .style(move |_| paper(p.paper_preview, p.hairline, RADIUS_PAGE)),
        ]
        .spacing(8),
    )
    .width(Fill)
    .height(Fill)
}

fn preview_header(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let pill = match chrome.follow {
        FollowMode::Live => pill("Live", p.accent, p.accent_on, Message::ToggleFrozen),
        FollowMode::Frozen => pill("Frozen", p.frozen_bg, p.frozen, Message::ToggleFrozen),
    };

    let frozen = chrome.follow.is_frozen();
    let page_label = format!("{} / {}", chrome.page, chrome.page_count);
    let prev = if frozen || chrome.page <= 1 {
        ghost_button_disabled("‹", p)
    } else {
        ghost_button("‹", Message::PrevPage, p)
    };
    let next = if frozen || chrome.page_count == 0 || chrome.page >= chrome.page_count {
        ghost_button_disabled("›", p)
    } else {
        ghost_button("›", Message::NextPage, p)
    };
    // Same action path as View › Zoom so panel chrome cannot drift from menu.
    let zoom_out = header_action_button("−", Action::ZoomOut, p);
    let zoom_fit = header_action_button(
        if chrome.zoom_percent == 100 {
            "Fit".to_owned()
        } else {
            format!("{}%", chrome.zoom_percent)
        },
        Action::ZoomFit,
        p,
    );
    let zoom_in = header_action_button("+", Action::ZoomIn, p);

    container(
        row![
            pill,
            space::horizontal(),
            zoom_out,
            zoom_fit,
            zoom_in,
            prev,
            text(page_label).size(FONT_SIZE_UI).color(p.text_mute),
            next,
        ]
        .align_y(Alignment::Center)
        .spacing(4)
        .padding([0, 8]),
    )
    .width(Fill)
    .height(SIZE_PREVIEW_HEADER)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn status_line(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let chip = diagnostic_chip(chrome);
    container(
        row![
            text(chrome.status.clone())
                .size(FONT_SIZE_UI)
                .color(p.text_secondary),
            space::horizontal(),
            chip,
            text("LF").size(FONT_SIZE_UI).color(p.text_mute),
        ]
        .align_y(Alignment::Center)
        .spacing(12)
        .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_STATUS)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn diagnostic_chip(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let label = if chrome.error_count == 0 && chrome.warning_count == 0 {
        "0 issues".to_owned()
    } else if chrome.error_count == 0 {
        format!(
            "{} warning{}",
            chrome.warning_count,
            if chrome.warning_count == 1 { "" } else { "s" }
        )
    } else if chrome.warning_count == 0 {
        format!(
            "{} error{}",
            chrome.error_count,
            if chrome.error_count == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "{} error{} · {} warning{}",
            chrome.error_count,
            if chrome.error_count == 1 { "" } else { "s" },
            chrome.warning_count,
            if chrome.warning_count == 1 { "" } else { "s" }
        )
    };
    let color = if chrome.error_count > 0 {
        p.danger
    } else if chrome.warning_count > 0 {
        p.warning
    } else {
        p.text_mute
    };
    button(text(label).size(FONT_SIZE_UI).color(color))
        .on_press(AppMessage::Chrome(Message::ToggleDiagnostics))
        .padding([2, 8])
        .style(move |_, _| button::Style {
            background: None,
            text_color: color,
            border: Border::default(),
            ..button::Style::default()
        })
        .into()
}

fn menu_bar(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let menus = [
        (MenuId::File, "File"),
        (MenuId::Edit, "Edit"),
        (MenuId::View, "View"),
        (MenuId::Document, "Document"),
        (MenuId::Help, "Help"),
    ];
    let mut row = row![].spacing(2).align_y(Alignment::Center).padding([0, 8]);
    for (id, label) in menus {
        let active = chrome.menu == Some(id);
        row = row.push(
            button(text(label).size(FONT_SIZE_UI).color(p.text_primary))
                .on_press(AppMessage::Chrome(Message::Menu(id)))
                .padding([3, 10])
                .style(move |_, status| {
                    let hovered = active || matches!(status, button::Status::Hovered);
                    button::Style {
                        background: hovered.then_some(Background::Color(p.paper_editor)),
                        text_color: p.text_primary,
                        border: Border::default(),
                        ..button::Style::default()
                    }
                }),
        );
    }
    container(row)
        .width(Fill)
        .height(28.0)
        .style(move |_| fill(p.paper_preview))
        .into()
}

fn menu_popup(chrome: &Chrome, menu: MenuId) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let (x, items) = menu_items(chrome, menu);
    let mut column = column![].spacing(1).padding(6);
    for item in items {
        column = column.push(menu_item(item, p));
    }
    container(
        row![
            space::horizontal().width(x),
            container(column)
                .width(240)
                .style(move |_| paper(p.paper_preview, p.hairline, 4.0)),
        ]
        .padding(iced::Padding {
            top: 28.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }),
    )
    .into()
}

struct MenuEntry {
    label: String,
    shortcut: &'static str,
    message: Message,
    enabled: bool,
}

fn menu_items(chrome: &Chrome, menu: MenuId) -> (f32, Vec<MenuEntry>) {
    let entry = |label: &str, shortcut: &'static str, message: Message| MenuEntry {
        label: label.to_owned(),
        shortcut,
        message,
        enabled: true,
    };
    match menu {
        MenuId::File => (
            8.0,
            vec![
                entry("New", "Ctrl+N", Message::MenuAction(Action::New)),
                entry("Open", "Ctrl+O", Message::MenuAction(Action::Open)),
                entry("Open Recent", "", Message::Menu(MenuId::Recent)),
                entry("Save", "Ctrl+S", Message::MenuAction(Action::Save)),
                entry("Save As", "Ctrl+Alt+S", Message::MenuAction(Action::SaveAs)),
                entry("Close", "Ctrl+W", Message::MenuAction(Action::Close)),
                entry("Export PDF", "", Message::MenuAction(Action::ExportPdf)),
                entry("Exit", "", Message::MenuAction(Action::Exit)),
            ],
        ),
        MenuId::Recent => {
            let mut items = if chrome.recent.is_empty() {
                vec![MenuEntry {
                    label: "No recent files".into(),
                    shortcut: "",
                    message: Message::CloseMenu,
                    enabled: false,
                }]
            } else {
                chrome
                    .recent
                    .iter()
                    .take(8)
                    .enumerate()
                    .map(|(index, path)| MenuEntry {
                        label: path.clone(),
                        shortcut: "",
                        message: Message::MenuAction(Action::OpenRecent(index)),
                        enabled: true,
                    })
                    .collect()
            };
            items.insert(0, entry("Back", "", Message::Menu(MenuId::File)));
            (180.0, items)
        }
        MenuId::Edit => (
            72.0,
            vec![
                entry("Undo", "Ctrl+Z", Message::MenuAction(Action::Undo)),
                entry("Redo", "Ctrl+Y", Message::MenuAction(Action::Redo)),
                entry("Cut", "Ctrl+X", Message::MenuAction(Action::Cut)),
                entry("Copy", "Ctrl+C", Message::MenuAction(Action::Copy)),
                entry("Paste", "Ctrl+V", Message::MenuAction(Action::Paste)),
                entry("Find", "Ctrl+F", Message::MenuAction(Action::Find)),
                entry("Replace", "Ctrl+H", Message::MenuAction(Action::Replace)),
                entry(
                    "Select All",
                    "Ctrl+A",
                    Message::MenuAction(Action::SelectAll),
                ),
                entry(
                    "Preferences…",
                    "Ctrl+,",
                    Message::MenuAction(Action::Preferences),
                ),
            ],
        ),
        MenuId::View => (
            128.0,
            vec![
                entry(
                    "Preview",
                    "Ctrl+P",
                    Message::MenuAction(Action::TogglePreview),
                ),
                entry("Outline", "", Message::MenuAction(Action::ToggleOutline)),
                entry(
                    "Labels",
                    "Ctrl+Shift+L",
                    Message::MenuAction(Action::ToggleLabels),
                ),
                entry(
                    "Diagnostics",
                    "Ctrl+Shift+M",
                    Message::MenuAction(Action::ToggleDiagnostics),
                ),
                entry(
                    if chrome.preferences_show_line_numbers {
                        "✓ Line numbers"
                    } else {
                        "Line numbers"
                    },
                    "",
                    Message::MenuAction(Action::ToggleLineNumbers),
                ),
                entry("Zoom", "", Message::Menu(MenuId::Zoom)),
                entry(
                    "Focus mode",
                    "Ctrl+Shift+F",
                    Message::MenuAction(Action::ToggleFocus),
                ),
                entry("Toggle theme", "", Message::ToggleTheme),
            ],
        ),
        MenuId::Zoom => (
            280.0,
            vec![
                entry("Back", "", Message::Menu(MenuId::View)),
                entry("Fit width", "Ctrl+0", Message::MenuAction(Action::ZoomFit)),
                entry("Zoom in", "Ctrl+=", Message::MenuAction(Action::ZoomIn)),
                entry("Zoom out", "Ctrl+-", Message::MenuAction(Action::ZoomOut)),
                entry("Actual size", "", Message::MenuAction(Action::ZoomActual)),
            ],
        ),
        MenuId::Document => (
            168.0,
            vec![entry(
                "Insert symbol…",
                "Ctrl+Shift+P",
                Message::MenuAction(Action::InsertSymbol),
            )],
        ),
        MenuId::Help => (
            250.0,
            vec![
                entry("Typst docs", "", Message::MenuAction(Action::TypstDocs)),
                entry("Choose Typst…", "", Message::ChooseToolchain),
                entry("Theme", "", Message::ToggleTheme),
                entry("About Typheme", "", Message::MenuAction(Action::About)),
            ],
        ),
    }
}

fn menu_item(item: MenuEntry, p: Palette) -> Element<'static, AppMessage> {
    let color = if item.enabled {
        p.text_primary
    } else {
        p.text_mute
    };
    let enabled = item.enabled;
    let label = row![
        text(item.label).size(FONT_SIZE_UI).color(color),
        space::horizontal(),
        text(item.shortcut).size(FONT_SIZE_UI).color(p.text_mute),
    ]
    .align_y(Alignment::Center);
    let mut control = button(label)
        .width(Fill)
        .padding([4, 8])
        .style(move |_, status| {
            let hovered = enabled && matches!(status, button::Status::Hovered);
            button::Style {
                background: hovered.then_some(Background::Color(p.desk)),
                text_color: color,
                border: Border::default(),
                ..button::Style::default()
            }
        });
    if enabled {
        control = control.on_press(AppMessage::Chrome(item.message));
    }
    control.into()
}

fn command_palette(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let query = chrome.command_query.to_lowercase();
    let mut list = column![].spacing(2);
    for (label, action) in command_catalog() {
        if !query.is_empty() && !label.to_lowercase().contains(&query) {
            continue;
        }
        list = list.push(ghost_button_owned(
            label.to_owned(),
            Message::MenuAction(action),
            p,
        ));
    }
    container(
        column![
            row![
                text_input("Toggle Diagnostics, Find, …", &chrome.command_query)
                    .id("typheme-command-palette")
                    .on_input(|value| AppMessage::Chrome(Message::CommandQuery(value)))
                    .on_submit(AppMessage::Chrome(Message::RunPalette))
                    .padding([5, 8]),
                ghost_button("×", Message::CloseCommandPalette, p),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            scrollable(list).height(160),
        ]
        .spacing(6)
        .padding([8, 16]),
    )
    .width(Fill)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

pub fn first_command(query: &str) -> Option<Action> {
    let query = query.to_lowercase();
    command_catalog().into_iter().find_map(|(label, action)| {
        (query.is_empty() || label.to_lowercase().contains(&query)).then_some(action)
    })
}

fn command_catalog() -> Vec<(&'static str, Action)> {
    vec![
        ("Toggle Diagnostics", Action::ToggleDiagnostics),
        ("Toggle Line numbers", Action::ToggleLineNumbers),
        ("New", Action::New),
        ("Open", Action::Open),
        ("Save", Action::Save),
        ("Save As", Action::SaveAs),
        ("Close", Action::Close),
        ("Export PDF", Action::ExportPdf),
        ("Undo", Action::Undo),
        ("Redo", Action::Redo),
        ("Find", Action::Find),
        ("Replace", Action::Replace),
        ("Preferences", Action::Preferences),
        ("Preview", Action::TogglePreview),
        ("Outline", Action::ToggleOutline),
        ("Labels", Action::ToggleLabels),
        ("Focus mode", Action::ToggleFocus),
        ("Fit width", Action::ZoomFit),
        ("Zoom in", Action::ZoomIn),
        ("Zoom out", Action::ZoomOut),
        ("Actual size", Action::ZoomActual),
        ("Insert symbol", Action::InsertSymbol),
        ("Typst docs", Action::TypstDocs),
        ("About Typheme", Action::About),
    ]
}

fn about_bar(p: Palette) -> Element<'static, AppMessage> {
    container(
        row![
            text("Typheme — Typst writing environment")
                .size(FONT_SIZE_UI)
                .color(p.text_primary),
            space::horizontal(),
            ghost_button("×", Message::DismissAbout, p),
        ]
        .align_y(Alignment::Center)
        .padding([6, 16]),
    )
    .width(Fill)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn diagnostics_drawer(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let errors = chrome.error_count;
    let warnings = chrome.warning_count;
    let summary = format!(
        "{errors} error{} · {warnings} warning{}",
        if errors == 1 { "" } else { "s" },
        if warnings == 1 { "" } else { "s" }
    );
    let query = chrome.diagnostic_filter.to_lowercase();
    let filtered: Vec<(usize, &DiagRow)> = chrome
        .diagnostic_rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            query.is_empty()
                || row.message.to_lowercase().contains(&query)
                || row.location.to_lowercase().contains(&query)
        })
        .collect();
    let window = 16usize;
    let start = chrome
        .diagnostic_selected
        .saturating_sub(4)
        .min(filtered.len().saturating_sub(window));
    let visible = filtered.iter().skip(start).take(window);
    let mut rows = column![].spacing(1);
    if filtered.is_empty() {
        rows = rows.push(
            column![
                text("No diagnostics").size(FONT_SIZE_UI).color(p.text_mute),
                text("Typst errors and warnings will show here.")
                    .size(FONT_SIZE_UI)
                    .color(p.text_faint),
            ]
            .spacing(4)
            .padding([8, 4]),
        );
    }
    for (index, row) in visible {
        let selected = *index == chrome.diagnostic_selected;
        let severity = if row.error { "error" } else { "warning" };
        let color = if row.error { p.danger } else { p.warning };
        rows = rows.push(
            button(
                row![
                    text(severity).size(FONT_SIZE_UI).color(color).width(72),
                    text(row.message.clone())
                        .size(FONT_SIZE_UI)
                        .color(p.text_primary)
                        .width(Fill),
                    text(row.location.clone())
                        .size(FONT_SIZE_UI)
                        .color(p.accent),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            )
            .on_press(AppMessage::Chrome(Message::JumpDiagnostic(row.offset)))
            .width(Fill)
            .padding([4, 6])
            .style(move |_, status| {
                let hot = selected || matches!(status, button::Status::Hovered);
                button::Style {
                    background: hot.then_some(Background::Color(p.desk)),
                    text_color: p.text_primary,
                    border: Border::default(),
                    ..button::Style::default()
                }
            }),
        );
    }
    let mut header = column![
        mouse_area(
            container(space::horizontal())
                .width(Fill)
                .height(6)
                .style(move |_| fill(p.hairline)),
        )
        .interaction(mouse::Interaction::ResizingVertically)
        .on_press(AppMessage::Chrome(Message::DiagnosticsDragStart))
        .on_move(|point| AppMessage::Chrome(Message::DiagnosticsDrag(point.y)))
        .on_release(AppMessage::Chrome(Message::DiagnosticsDragEnd)),
        row![
            text("Diagnostics").size(FONT_SIZE_UI).color(p.accent),
            space::horizontal(),
            text(summary).size(FONT_SIZE_UI).color(p.text_secondary),
            ghost_button("×", Message::CloseDiagnostics, p),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(4);
    if chrome.diagnostic_rows.len() >= 12 {
        header = header.push(
            text_input("Filter diagnostics…", &chrome.diagnostic_filter)
                .on_input(|value| AppMessage::Chrome(Message::DiagnosticFilter(value)))
                .padding([4, 8]),
        );
    }
    container(column![header, rows].spacing(6).padding(10))
        .width(Fill)
        .height(chrome.diagnostics_height)
        .style(move |_| paper(p.paper_editor, p.hairline, RADIUS_PAGE))
        .into()
}

pub fn preferences_window(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    const SECTIONS: [&str; 5] = ["Editor", "Preview", "Appearance", "Typst", "Files"];
    const FONTS: [&str; 4] = ["Segoe UI", "Cascadia Mono", "Consolas", "System Mono"];
    const THEMES: [&str; 3] = ["System", "Light", "Dark"];

    let mut nav = column![].spacing(4);
    for (index, label) in SECTIONS.iter().enumerate() {
        let selected = chrome.preferences_section == index;
        nav = nav.push(
            button(text(*label).size(FONT_SIZE_UI).color(if selected {
                p.accent_on
            } else {
                p.text_primary
            }))
            .on_press(AppMessage::Chrome(Message::PreferencesSection(index)))
            .width(Fill)
            .padding([8, 12])
            .style(move |_, _| button::Style {
                background: selected.then_some(Background::Color(p.accent)),
                text_color: if selected {
                    p.accent_on
                } else {
                    p.text_primary
                },
                border: Border {
                    radius: RADIUS_CONTROL.into(),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
                ..button::Style::default()
            }),
        );
    }

    let content: Element<'_, AppMessage> = match chrome.preferences_section {
        0 => {
            let mut fonts = row![].spacing(6);
            for (index, label) in FONTS.iter().enumerate() {
                let selected = chrome.preferences_font == index;
                fonts = fonts.push(ghost_button_owned(
                    if selected {
                        format!("[{label}]")
                    } else {
                        (*label).to_owned()
                    },
                    Message::PreferencesFont(index),
                    p,
                ));
            }
            column![
                text("Font family").size(FONT_SIZE_UI).color(p.text_secondary),
                fonts,
                text("Size").size(FONT_SIZE_UI).color(p.text_secondary),
                text_input("15", &chrome.preferences_font_size)
                    .on_input(|value| AppMessage::Chrome(Message::PreferencesFontSize(value)))
                    .padding([5, 8])
                    .width(80),
                text("שלום · Hello — sample line")
                    .size(
                        chrome
                            .preferences_font_size
                            .parse::<f32>()
                            .unwrap_or(15.0)
                            .clamp(10.0, 28.0)
                    )
                    .color(p.text_primary),
                ghost_button_owned(
                    if chrome.preferences_word_wrap {
                        "Word wrap: On".into()
                    } else {
                        "Word wrap: Off".into()
                    },
                    Message::PreferencesToggleWordWrap,
                    p,
                ),
                ghost_button_owned(
                    if chrome.preferences_show_line_numbers {
                        "Show line numbers: On".into()
                    } else {
                        "Show line numbers: Off".into()
                    },
                    Message::PreferencesToggleLineNumbers,
                    p,
                ),
                ghost_button_owned(
                    if chrome.preferences_spellcheck {
                        "Spellcheck: On".into()
                    } else {
                        "Spellcheck: Off".into()
                    },
                    Message::PreferencesToggleSpellcheck,
                    p,
                ),
                text("Spell languages stay gated until spellcheck is on.")
                    .size(FONT_SIZE_UI)
                    .color(p.text_mute),
            ]
            .spacing(10)
            .into()
        }
        1 => column![
            text("Default zoom: Fit width")
                .size(FONT_SIZE_UI)
                .color(p.text_primary),
            text("Default mode: Live (Frozen stays on the preview header).")
                .size(FONT_SIZE_UI)
                .color(p.text_secondary),
            text("Follow caret: on when Live")
                .size(FONT_SIZE_UI)
                .color(p.text_secondary),
        ]
        .spacing(10)
        .into(),
        2 => {
            let mut themes = row![].spacing(6);
            for (index, label) in THEMES.iter().enumerate() {
                let selected = chrome.preferences_theme == index;
                themes = themes.push(ghost_button_owned(
                    if selected {
                        format!("[{label}]")
                    } else {
                        (*label).to_owned()
                    },
                    Message::PreferencesTheme(index),
                    p,
                ));
            }
            column![
                text("Theme").size(FONT_SIZE_UI).color(p.text_secondary),
                themes,
            ]
            .spacing(10)
            .into()
        }
        3 => {
            let update_label = match chrome.preferences_typst_update {
                TypstUpdateUi::Idle => "Check for updates".to_owned(),
                TypstUpdateUi::Checking => "Checking…".to_owned(),
                TypstUpdateUi::UpToDate => "Up to date — check again".to_owned(),
                TypstUpdateUi::UpdateAvailable => "Update available — install now".to_owned(),
                TypstUpdateUi::Installing => "Installing…".to_owned(),
                TypstUpdateUi::Failed => "Update failed — retry".to_owned(),
            };
            column![
                text(format!(
                    "Active toolchain: Typst {} · LSP paired",
                    if chrome.preferences_typst_version.is_empty() {
                        "unknown"
                    } else {
                        chrome.preferences_typst_version.as_str()
                    }
                ))
                .size(FONT_SIZE_UI)
                .color(p.text_primary),
                text("Typst executable override")
                    .size(FONT_SIZE_UI)
                    .color(p.text_secondary),
                text_input("Leave empty to use discovered Typst", &chrome.preferences_typst_path)
                    .on_input(|value| AppMessage::Chrome(Message::PreferencesTypstPath(value)))
                    .padding([5, 8]),
                ghost_button("Choose Typst…", Message::ChooseToolchain, p),
                ghost_button_owned(update_label, Message::PreferencesCheckTypstUpdates, p),
                ghost_button_owned(
                    if chrome.preferences_install_updates {
                        "When updates exist, install and use: On".into()
                    } else {
                        "When updates exist, install and use: Off".into()
                    },
                    Message::PreferencesToggleInstallUpdates,
                    p,
                ),
                text("Updates are opt-in. Typheme never silently upgrades Typst.")
                    .size(FONT_SIZE_UI)
                    .color(p.text_mute),
            ]
            .spacing(10)
            .into()
        }
        _ => column![
            ghost_button_owned(
                if chrome.preferences_autosave {
                    "Autosave: On".into()
                } else {
                    "Autosave: Off".into()
                },
                Message::PreferencesToggleAutosave,
                p,
            ),
            text("Saves changes to files that already exist on disk.")
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
            text("Untitled buffers are never autosaved.")
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
            text("Recent files feed the OS jump list (12 by default).")
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
        ]
        .spacing(10)
        .into(),
    };

    let dialog = container(
        column![
            text("Preferences").size(16.0).color(p.text_primary),
            row![
                container(nav).width(160).padding(Padding {
                    top: 0.0,
                    right: 8.0,
                    bottom: 0.0,
                    left: 0.0,
                }),
                container(content).width(Fill).padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 8.0,
                }),
            ]
            .height(360),
            row![
                space::horizontal(),
                ghost_button("Cancel", Message::PreferencesCancel, p),
                pill("OK", p.accent, p.accent_on, Message::PreferencesApply),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(12)
        .padding(16),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_| paper(p.paper_editor, p.hairline, 0.0));

    container(dialog)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

fn ghost_button<'a>(label: &'a str, message: Message, p: Palette) -> Element<'a, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_secondary))
        .on_press(AppMessage::Chrome(message))
        .padding([4, 10])
        .style(move |_, status| ghost_style(p, status))
        .into()
}

fn ghost_button_disabled<'a>(label: &'a str, p: Palette) -> Element<'a, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_mute))
        .padding([4, 10])
        .style(move |_, _| button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            text_color: p.text_mute,
            border: Border::default(),
            ..button::Style::default()
        })
        .into()
}

fn ghost_button_owned(label: String, message: Message, p: Palette) -> Element<'static, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_secondary))
        .on_press(AppMessage::Chrome(message))
        .padding([4, 10])
        .style(move |_, status| ghost_style(p, status))
        .into()
}

fn header_action_button(
    label: impl Into<String>,
    action: Action,
    p: Palette,
) -> Element<'static, AppMessage> {
    button(text(label.into()).size(FONT_SIZE_UI).color(p.text_secondary))
        .on_press(AppMessage::Chrome(Message::MenuAction(action)))
        .padding([4, 10])
        .style(move |_, status| ghost_style(p, status))
        .into()
}

fn ghost_style(p: Palette, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        // Transparent (not None) so Windows hit-testing always has a fill target.
        background: Some(Background::Color(if hovered {
            p.paper_editor
        } else {
            Color::TRANSPARENT
        })),
        text_color: p.text_secondary,
        border: Border::default(),
        ..button::Style::default()
    }
}

fn pill<'a>(
    label: &'a str,
    background: Color,
    fg: Color,
    message: Message,
) -> Element<'a, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(fg))
        .on_press(AppMessage::Chrome(message))
        .padding([3, 10])
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hovered {
                    Color::from_rgba(background.r, background.g, background.b, 0.85)
                } else {
                    background
                })),
                text_color: fg,
                border: Border {
                    radius: RADIUS_CONTROL.into(),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn fill(color: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(color)),
        ..container::Style::default()
    }
}

fn paper(fill_color: Color, hairline: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill_color)),
        border: Border {
            color: hairline,
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.05, 0.04, 0.03, 0.12),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..container::Style::default()
    }
}
