//! Rune view of the desk-and-paper shell.
//!
//! Menus, tabs, find, the BiDi editor surface, preview pages, diagnostics and
//! preferences are elements. The editor pixels come from cosmic-text; Rune only
//! scrolls and composites them.

use rune::{Cursor, Phase, ScrollSpec, TextStyle, col, el, row, text, text_input};

use typheme_editor::list_diagnostics;
use typheme_preview::FollowMode;
use typheme_ui::tokens::FONT_SIZE_UI;
use typheme_ui::{Command, Palette, first_command, matching_commands};

use crate::app::{App, Drawer, MenuId, UpdateState};
use crate::prefs::{EditorFont, PrefsSection, ThemePreference};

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

fn ui() -> TextStyle {
    TextStyle::new(FONT_SIZE_UI, 480.0)
}

pub fn view(app: &App, _: &mut rune::Cx<App>) -> rune::El {
    let p = app.palette();
    let mut shell = col().w_full().h_full().fill(p.desk);
    if !app.focus_mode {
        shell = shell.child(menu_bar(app, p));
        shell = shell.child(tab_strip(app, p));
    }
    if app.doc().find.open {
        shell = shell.child(find_bar(app, p));
    }
    if app.symbol_picker {
        shell = shell.child(symbol_bar(app, p));
    }
    if app.command_palette {
        shell = shell.child(command_bar(app, p));
    }
    if app.about {
        shell = shell.child(about_bar(p));
    }
    shell = shell.child(workspace(app, p).grow(1.0).min_h(0.0).w_full());
    if !app.focus_mode {
        shell = shell.child(status_line(app, p));
    }
    if app.menu.is_some() {
        shell = shell.child(menu_layer(app, p));
    }
    if app.preferences_dialog.open {
        shell = shell.child(preferences(app, p));
    }
    if app.pending_close.is_some() {
        shell = shell.child(dirty_close(app, p));
    }
    shell
}

fn workspace(app: &App, p: Palette) -> rune::El {
    let mut body = row()
        .w_full()
        .h_full()
        .min_h(0.0)
        .on_layout(|app: &mut App, rect| app.note_width(rect[2]));
    if let Some(drawer) = app.drawer {
        body = body.child(structure_drawer(app, drawer, p));
        body = body.child(
            el().w(6.0)
                .h_full()
                .fill(p.hairline)
                .cursor(Cursor::ResizeColumn)
                .on_drag(|app: &mut App, drag, _| {
                    app.drag_drawer(drag);
                }),
        );
    }
    body = body.child(
        editor_pane(app, p)
            .grow(app.split)
            .min_w(0.0)
            .min_h(0.0)
            .h_full(),
    );
    if app.preview_visible {
        body = body.child(
            el().w(6.0)
                .h_full()
                .fill(p.hairline)
                .cursor(Cursor::ResizeColumn)
                .on_drag(|app: &mut App, drag, _| {
                    app.drag_split(drag);
                }),
        );
        body = body.child(
            preview_pane(app, p)
                .grow(1.0 - app.split)
                .min_w(0.0)
                .min_h(0.0)
                .h_full(),
        );
    }
    let mut column = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .child(body.grow(1.0).min_h(0.0));
    if app.diagnostics_open && !app.focus_mode {
        column = column.child(diagnostics(app, p));
    }
    column
}

fn editor_pane(app: &App, p: Palette) -> rune::El {
    let height = app
        .editor
        .content_height()
        .max(app.editor.viewport_size().1)
        .max(1.0);
    let paper_h = app.editor.viewport_size().1.max(1.0);
    let editor = EditorHandle::editor(app);
    col()
        .fill(p.paper_editor)
        .radius(2.0)
        .padding(28.0)
        .min_h(0.0)
        .child(
            col()
                .key("editor-scroll")
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .on_scroll_offset(move |pos| {
                    editor.set_viewport(pos.offset[1], pos.viewport[0], pos.viewport[1]);
                })
                .on_layout(|app: &mut App, rect| {
                    app.editor
                        .set_viewport(app.editor.scroll_y(), rect[2], rect[3]);
                })
                .child(
                    el().h(height).w_full().child(
                        el().key("editor-paper")
                            .sticky_top(0.0)
                            .h(paper_h)
                            .w_full()
                            .fill(p.paper_editor)
                            .pixels(app.editor.pixels())
                            .cursor(Cursor::Text)
                            .focusable(true)
                            .focus_selected(true)
                            .ime_cursor()
                            .on_key(|app: &mut App, event, tx| app.editor_keys(event, tx))
                            .on_drag(|app: &mut App, drag, tx| app.editor_drag(drag, tx)),
                    ),
                ),
        )
}

/// Holds the editor handle the scroll callback needs.
struct EditorHandle;
impl EditorHandle {
    fn editor(app: &App) -> std::rc::Rc<typheme_ui::EditorSurface> {
        std::rc::Rc::clone(&app.editor)
    }
}

fn preview_pane(app: &App, p: Palette) -> rune::El {
    let frozen = app.doc().preview.mode.is_frozen();
    let preview = std::rc::Rc::clone(&app.preview);
    let (content_w, content_h) = app.preview.borrow().content_size();
    let frames = app.preview.borrow().page_frames();
    let mut pages = el().w(content_w.max(1.0)).h(content_h.max(1.0));
    if app.pages.is_empty() {
        pages = pages.child(
            text("Compiling preview…")
                .font(ui())
                .color(p.text_mute)
                .absolute(16.0, 16.0),
        );
    }
    for (index, page) in app.pages.iter().enumerate() {
        let (x, y, width, height) =
            frames
                .get(index)
                .copied()
                .unwrap_or((16.0, 16.0, page.width, page.height));
        pages = pages.child(
            el().absolute(x, y)
                .w(width)
                .h(height)
                .fill(p.paper_preview)
                .radius(2.0)
                .pixels(&page.pixels)
                .cursor(Cursor::Pointer)
                .on_drag(move |app: &mut App, drag, tx| {
                    if drag.phase == Phase::Down {
                        app.preview_click(x + drag.x, y + drag.y, tx);
                    }
                }),
        );
    }
    let mut scroller = col()
        .key("preview-scroll")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_xy()
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .on_scroll_offset(move |pos| {
            preview
                .borrow_mut()
                .set_viewport(pos.offset[1], pos.viewport[0], pos.viewport[1]);
        })
        .on_layout(|app: &mut App, rect| {
            let y = app.preview.borrow().scroll_y();
            app.preview.borrow_mut().set_viewport(y, rect[2], rect[3]);
        })
        .child(pages);
    if frozen {
        scroller = scroller.time_scale(0.0);
    }
    col()
        .min_h(0.0)
        .gap(8.0)
        .child(preview_header(app, p))
        .child(
            col()
                .fill(p.paper_preview)
                .radius(2.0)
                .grow(1.0)
                .min_h(0.0)
                .child(scroller),
        )
}

fn preview_header(app: &App, p: Palette) -> rune::El {
    let follow = app.doc().preview.mode;
    let (label, fill, ink) = match follow {
        FollowMode::Live => ("Live", p.accent, p.accent_on),
        FollowMode::Frozen => ("Frozen", p.frozen_bg, p.frozen),
    };
    let page = format!(
        "{} / {}",
        app.doc().preview.page,
        app.doc().preview.page_count
    );
    let frozen_nav = follow.is_frozen();
    let zoom = app.preview.borrow().zoom_percent();
    let zoom_label = if zoom == 100 {
        "Fit".to_owned()
    } else {
        format!("{zoom}%")
    };
    row()
        .h(30.0)
        .center_y()
        .gap(8.0)
        .child(chip(label, fill, ink).on_press(|app: &mut App| app.toggle_frozen()))
        .child(el().grow(1.0))
        .child(
            chip("−", p.desk_elevated, p.text_primary).on_press_tx(|app: &mut App, tx| {
                app.run_command(Command::ZoomOut, tx);
            }),
        )
        .child(
            chip(&zoom_label, p.desk_elevated, p.text_primary).on_press_tx(|app: &mut App, tx| {
                app.run_command(Command::ZoomFit, tx);
            }),
        )
        .child(
            chip("+", p.desk_elevated, p.text_primary).on_press_tx(|app: &mut App, tx| {
                app.run_command(Command::ZoomIn, tx);
            }),
        )
        .child(
            chip(
                "‹",
                p.desk_elevated,
                if frozen_nav {
                    p.text_faint
                } else {
                    p.text_primary
                },
            )
            .on_press_tx(|app: &mut App, tx| {
                if !app.doc().preview.mode.is_frozen() {
                    app.prev_page(tx);
                }
            }),
        )
        .child(text(page).font(ui()).color(p.text_secondary))
        .child(
            chip(
                "›",
                p.desk_elevated,
                if frozen_nav {
                    p.text_faint
                } else {
                    p.text_primary
                },
            )
            .on_press_tx(|app: &mut App, tx| {
                if !app.doc().preview.mode.is_frozen() {
                    app.next_page(tx);
                }
            }),
        )
}

fn menu_bar(app: &App, p: Palette) -> rune::El {
    let mut bar = row()
        .h(32.0)
        .center_y()
        .padding(4.0)
        .gap(4.0)
        .fill(p.desk_elevated);
    for (id, label) in [
        (MenuId::File, "File"),
        (MenuId::Edit, "Edit"),
        (MenuId::View, "View"),
        (MenuId::Document, "Document"),
        (MenuId::Help, "Help"),
    ] {
        let open = app.menu == Some(id);
        bar = bar.child(
            text(label)
                .font(ui())
                .color(if open { p.accent } else { p.text_primary })
                .padding(6.0)
                .on_press(move |app: &mut App| {
                    app.menu = if app.menu == Some(id) { None } else { Some(id) };
                }),
        );
    }
    bar
}

fn tab_strip(app: &App, p: Palette) -> rune::El {
    let mut tabs = row()
        .h(32.0)
        .center_y()
        .padding(4.0)
        .gap(2.0)
        .fill(p.desk_elevated);
    for (index, document) in app.documents.iter().enumerate() {
        let active = index == app.active;
        let title = document.title();
        tabs = tabs.child(
            row()
                .center_y()
                .gap(4.0)
                .padding(4.0)
                .fill(if active {
                    p.paper_editor
                } else {
                    p.desk_elevated
                })
                .child(
                    text(title)
                        .font(ui())
                        .color(if active {
                            p.text_primary
                        } else {
                            p.text_secondary
                        })
                        .on_press(move |app: &mut App| app.select_tab(index)),
                )
                .child(
                    text("×")
                        .font(ui())
                        .color(p.text_mute)
                        .on_press(move |app: &mut App| app.close_tab(index)),
                ),
        );
    }
    tabs
}

fn find_bar(app: &App, p: Palette) -> rune::El {
    let matches = app.doc().find.matches.len();
    let count = if matches == 0 {
        "No matches".to_owned()
    } else {
        format!("{}/{}", app.doc().find.current + 1, matches)
    };
    let case_label = if app.doc().find.case_sensitive {
        "Aa"
    } else {
        "aa"
    };
    row()
        .fill(p.desk_elevated)
        .center_y()
        .gap(8.0)
        .padding(6.0)
        .child(
            text_input(&app.find_query, ui())
                .key("find-query")
                .single_line()
                .w(180.0)
                .on_edit(|app: &mut App| &mut app.find_query)
                .on_input_change(|app: &mut App, tx| app.find_changed(tx))
                .on_submit(|app: &mut App, tx| app.find_step(true, tx)),
        )
        .child(text(count).font(ui()).color(p.text_secondary))
        .child(
            chip(case_label, p.desk, p.text_primary)
                .on_press_tx(|app: &mut App, tx| app.toggle_find_case(tx)),
        )
        .child(
            chip("Prev", p.desk, p.text_primary)
                .on_press_tx(|app: &mut App, tx| app.find_step(false, tx)),
        )
        .child(
            chip("Next", p.desk, p.text_primary)
                .on_press_tx(|app: &mut App, tx| app.find_step(true, tx)),
        )
        .child(
            text_input(&app.find_replace, ui())
                .single_line()
                .w(140.0)
                .on_edit(|app: &mut App| &mut app.find_replace)
                .on_input_change(|app: &mut App, _| app.replace_changed())
                .on_submit(|app: &mut App, tx| app.replace_current(tx)),
        )
        .child(
            chip("Replace", p.desk, p.text_primary)
                .on_press_tx(|app: &mut App, tx| app.replace_current(tx)),
        )
        .child(chip("×", p.desk, p.text_mute).on_press(|app: &mut App| app.close_find()))
}

fn symbol_bar(app: &App, p: Palette) -> rune::El {
    let query = app.symbol_query.text.to_lowercase();
    let mut bar = row()
        .fill(p.desk_elevated)
        .center_y()
        .gap(6.0)
        .padding(6.0)
        .child(
            text_input(&app.symbol_query, ui())
                .single_line()
                .w(160.0)
                .on_edit(|app: &mut App| &mut app.symbol_query),
        );
    for (name, symbol) in SYMBOLS
        .iter()
        .filter(|(name, symbol)| {
            query.is_empty() || name.contains(&query) || symbol.contains(&query)
        })
        .take(8)
    {
        let label = format!("{symbol} {name}");
        let symbol = (*symbol).to_owned();
        bar = bar.child(
            chip(&label, p.desk, p.text_primary)
                .on_press_tx(move |app: &mut App, tx| app.insert_symbol(&symbol, tx)),
        );
    }
    bar
}

fn command_bar(app: &App, p: Palette) -> rune::El {
    let mut list = col().gap(2.0);
    for (label, command) in matching_commands(&app.command_query.text)
        .into_iter()
        .take(8)
    {
        list = list.child(
            text(label)
                .font(ui())
                .color(p.text_primary)
                .padding(4.0)
                .on_press_tx(move |app: &mut App, tx| app.run_command(command, tx)),
        );
    }
    col()
        .fill(p.desk_elevated)
        .padding(8.0)
        .gap(6.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    text_input(&app.command_query, ui())
                        .key("command-query")
                        .single_line()
                        .w(280.0)
                        .on_edit(|app: &mut App| &mut app.command_query)
                        .on_submit(|app: &mut App, tx| {
                            if let Some(command) = first_command(&app.command_query.text) {
                                app.run_command(command, tx);
                            }
                        }),
                )
                .child(chip("×", p.desk, p.text_mute).on_press(|app: &mut App| {
                    app.command_palette = false;
                    app.command_query.replace_text("");
                })),
        )
        .child(list)
}

fn about_bar(p: Palette) -> rune::El {
    row()
        .fill(p.desk_elevated)
        .center_y()
        .padding(8.0)
        .child(
            text("Typheme — Typst writing environment")
                .font(ui())
                .color(p.text_primary),
        )
        .child(el().grow(1.0))
        .child(chip("×", p.desk, p.text_mute).on_press(|app: &mut App| app.about = false))
}

fn status_line(app: &App, p: Palette) -> rune::El {
    let rows = diagnostic_rows(app);
    let errors = rows.iter().filter(|row| row.0).count();
    let warnings = rows.len() - errors;
    let issues = if errors == 0 && warnings == 0 {
        "0 issues".to_owned()
    } else {
        format!("{errors} errors · {warnings} warnings")
    };
    let issue_color = if errors > 0 {
        p.danger
    } else if warnings > 0 {
        p.warning
    } else {
        p.text_mute
    };
    row()
        .h(32.0)
        .center_y()
        .padding(8.0)
        .gap(12.0)
        .fill(p.desk_elevated)
        .child(text(app.status_line()).font(ui()).color(p.text_secondary))
        .child(el().grow(1.0))
        .child(
            text(issues)
                .font(ui())
                .color(issue_color)
                .on_press(|app: &mut App| app.diagnostics_open = !app.diagnostics_open),
        )
        .child(text("LF").font(ui()).color(p.text_mute))
}

fn structure_drawer(app: &App, drawer: Drawer, p: Palette) -> rune::El {
    let title = match drawer {
        Drawer::Outline => "Outline",
        Drawer::Labels => "Labels",
    };
    let mut list = col().gap(4.0).child(
        row()
            .center_y()
            .child(text(title).font(ui()).color(p.text_primary))
            .child(el().grow(1.0))
            .child(
                chip("×", p.desk, p.text_mute).on_press(move |app: &mut App| {
                    app.drawer = None;
                }),
            ),
    );
    let entries: Vec<(String, usize)> = match drawer {
        Drawer::Outline => app
            .doc()
            .structure
            .headings
            .iter()
            .map(|heading| {
                (
                    format!(
                        "{}{}",
                        "  ".repeat(heading.level.saturating_sub(1) as usize),
                        heading.title
                    ),
                    heading.offset,
                )
            })
            .collect(),
        Drawer::Labels => app
            .doc()
            .structure
            .labels
            .iter()
            .map(|label| (format!("<{}>", label.name), label.offset))
            .collect(),
    };
    if entries.is_empty() {
        list = list.child(
            text(format!("No {} found", title.to_lowercase()))
                .font(ui())
                .color(p.text_mute),
        );
    }
    for (label, offset) in entries {
        list = list.child(
            text(label)
                .font(ui())
                .color(p.text_secondary)
                .on_press_tx(move |app: &mut App, tx| app.jump_structure(offset, tx)),
        );
    }
    col()
        .w(app.drawer_width)
        .h_full()
        .fill(p.desk_elevated)
        .padding(10.0)
        .child(
            col()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .grow(1.0)
                .min_h(0.0)
                .child(list),
        )
}

fn diagnostics(app: &App, p: Palette) -> rune::El {
    let rows = diagnostic_rows(app);
    let query = app.diag_filter.text.to_lowercase();
    let mut list = col().gap(2.0);
    let shown = rows
        .iter()
        .filter(|row| {
            query.is_empty()
                || row.1.to_lowercase().contains(&query)
                || row.2.to_lowercase().contains(&query)
        })
        .take(16);
    let mut any = false;
    for (error, message, location, offset) in shown {
        any = true;
        let color = if *error { p.danger } else { p.warning };
        let kind = if *error { "error" } else { "warning" };
        let line = format!("{kind}  {message}  {location}");
        let offset = *offset;
        list = list.child(
            text(line)
                .font(ui())
                .color(color)
                .on_press_tx(move |app: &mut App, tx| app.jump_diagnostic(offset, tx)),
        );
    }
    if !any {
        list = list.child(text("No diagnostics").font(ui()).color(p.text_mute));
    }
    col()
        .h(app.diagnostics_height)
        .fill(p.paper_editor)
        .padding(8.0)
        .gap(6.0)
        .child(
            el().h(6.0)
                .w_full()
                .fill(p.hairline)
                .cursor(Cursor::ResizeRow)
                .on_drag(|app: &mut App, drag, _| app.drag_diagnostics(drag)),
        )
        .child(
            row()
                .center_y()
                .child(text("Diagnostics").font(ui()).color(p.accent))
                .child(el().grow(1.0))
                .child(
                    chip("×", p.desk, p.text_mute)
                        .on_press(|app: &mut App| app.diagnostics_open = false),
                ),
        )
        .child(
            text_input(&app.diag_filter, ui())
                .single_line()
                .on_edit(|app: &mut App| &mut app.diag_filter),
        )
        .child(
            col()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .grow(1.0)
                .min_h(0.0)
                .child(list),
        )
}

fn menu_layer(app: &App, p: Palette) -> rune::El {
    let Some(menu) = app.menu else {
        return el();
    };
    let mut items = col().fill(p.paper_editor).padding(6.0).gap(2.0).radius(2.0);
    for (label, shortcut, command) in menu_items(app, menu) {
        let row = row()
            .w(220.0)
            .center_y()
            .padding(4.0)
            .child(text(label).font(ui()).color(p.text_primary))
            .child(el().grow(1.0))
            .child(text(shortcut).font(ui()).color(p.text_mute));
        items = match command {
            MenuCommand::Run(command) => {
                items.child(row.on_press_tx(move |app: &mut App, tx| app.run_command(command, tx)))
            }
            MenuCommand::Open(id) => {
                items.child(row.on_press(move |app: &mut App| app.menu = Some(id)))
            }
            MenuCommand::Recent(index) => {
                items.child(row.on_press(move |app: &mut App| app.open_recent(index)))
            }
            MenuCommand::Theme => items.child(row.on_press(|app: &mut App| app.toggle_theme())),
            MenuCommand::Toolchain => {
                items.child(row.on_press_tx(|app: &mut App, tx| app.choose_toolchain(tx)))
            }
            MenuCommand::Close => items.child(row.on_press(|app: &mut App| app.menu = None)),
            MenuCommand::Exit => items.child(row.on_press_tx(|_app: &mut App, tx| tx.quit())),
            MenuCommand::Cut => items.child(row.on_press_tx(|app: &mut App, tx| app.menu_cut(tx))),
            MenuCommand::Copy => {
                items.child(row.on_press_tx(|app: &mut App, tx| app.menu_copy(tx)))
            }
            MenuCommand::Paste => {
                items.child(row.on_press_tx(|app: &mut App, tx| app.menu_paste(tx)))
            }
            MenuCommand::SelectAll => {
                items.child(row.on_press(|app: &mut App| app.menu_select_all()))
            }
        };
    }
    let x = match menu {
        MenuId::File | MenuId::Recent => 8.0,
        MenuId::Edit => 52.0,
        MenuId::View | MenuId::Zoom => 96.0,
        MenuId::Document => 150.0,
        MenuId::Help => 230.0,
    };
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_press(|app: &mut App| app.menu = None)
        .child(items.absolute(x, 32.0))
}

enum MenuCommand {
    Run(Command),
    Open(MenuId),
    Recent(usize),
    Theme,
    Toolchain,
    Close,
    Exit,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

fn menu_items(app: &App, menu: MenuId) -> Vec<(String, &'static str, MenuCommand)> {
    let run = |label: &str, shortcut: &'static str, command: Command| {
        (label.to_owned(), shortcut, MenuCommand::Run(command))
    };
    match menu {
        MenuId::File => vec![
            run("New", "Ctrl+N", Command::New),
            run("Open", "Ctrl+O", Command::Open),
            ("Open Recent".into(), "", MenuCommand::Open(MenuId::Recent)),
            run("Save", "Ctrl+S", Command::Save),
            run("Save As", "Ctrl+Alt+S", Command::SaveAs),
            run("Close", "Ctrl+W", Command::Close),
            run("Export PDF", "", Command::ExportPdf),
            ("Exit".into(), "", MenuCommand::Exit),
        ],
        MenuId::Recent => {
            let mut items = vec![("Back".into(), "", MenuCommand::Open(MenuId::File))];
            if app.recent.is_empty() {
                items.push(("No recent files".into(), "", MenuCommand::Close));
            } else {
                for (index, path) in app.recent.iter().take(8).enumerate() {
                    items.push((path.display().to_string(), "", MenuCommand::Recent(index)));
                }
            }
            items
        }
        MenuId::Edit => vec![
            run("Undo", "Ctrl+Z", Command::Undo),
            run("Redo", "Ctrl+Y", Command::Redo),
            ("Cut".into(), "Ctrl+X", MenuCommand::Cut),
            ("Copy".into(), "Ctrl+C", MenuCommand::Copy),
            ("Paste".into(), "Ctrl+V", MenuCommand::Paste),
            run("Find", "Ctrl+F", Command::Find),
            run("Replace", "Ctrl+H", Command::Replace),
            ("Select All".into(), "Ctrl+A", MenuCommand::SelectAll),
            run("Preferences…", "Ctrl+,", Command::Preferences),
        ],
        MenuId::View => vec![
            run("Preview", "Ctrl+P", Command::TogglePreview),
            run("Outline", "", Command::ToggleOutline),
            run("Labels", "Ctrl+Shift+L", Command::ToggleLabels),
            run("Diagnostics", "Ctrl+Shift+M", Command::ToggleDiagnostics),
            (
                if app.preferences.show_line_numbers {
                    "✓ Line numbers".into()
                } else {
                    "Line numbers".into()
                },
                "",
                MenuCommand::Run(Command::ToggleLineNumbers),
            ),
            ("Zoom".into(), "", MenuCommand::Open(MenuId::Zoom)),
            run("Focus mode", "Ctrl+Shift+F", Command::ToggleFocus),
            ("Toggle theme".into(), "", MenuCommand::Theme),
        ],
        MenuId::Zoom => vec![
            ("Back".into(), "", MenuCommand::Open(MenuId::View)),
            run("Fit width", "Ctrl+0", Command::ZoomFit),
            run("Zoom in", "Ctrl+=", Command::ZoomIn),
            run("Zoom out", "Ctrl+-", Command::ZoomOut),
            run("Actual size", "", Command::ZoomActual),
        ],
        MenuId::Document => vec![run("Insert symbol…", "Ctrl+Shift+P", Command::InsertSymbol)],
        MenuId::Help => vec![
            run("Typst docs", "", Command::TypstDocs),
            ("Choose Typst…".into(), "", MenuCommand::Toolchain),
            ("Theme".into(), "", MenuCommand::Theme),
            run("About Typheme", "", Command::About),
        ],
    }
}

fn preferences(app: &App, p: Palette) -> rune::El {
    let sections = ["Editor", "Preview", "Appearance", "Typst", "Files"];
    let mut nav = col().w(140.0).gap(4.0);
    for (index, label) in sections.iter().enumerate() {
        let selected =
            PrefsSection::ALL.get(index).copied() == Some(app.preferences_dialog.section);
        nav = nav.child(
            text(*label)
                .font(ui())
                .color(if selected {
                    p.accent_on
                } else {
                    p.text_primary
                })
                .padding(6.0)
                .fill(if selected { p.accent } else { p.desk })
                .on_press(move |app: &mut App| {
                    if let Some(section) = PrefsSection::ALL.get(index).copied() {
                        app.preferences_dialog.section = section;
                    }
                }),
        );
    }
    let body = match app.preferences_dialog.section {
        PrefsSection::Editor => editor_prefs(app, p),
        PrefsSection::Preview => toggle_row(
            "Fit width",
            app.preferences_dialog.draft.preview_fit_width,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.preview_fit_width =
                    !app.preferences_dialog.draft.preview_fit_width;
            },
        ),
        PrefsSection::Appearance => theme_prefs(app, p),
        PrefsSection::Typst => typst_prefs(app, p),
        PrefsSection::Files => toggle_row(
            "Autosave on-disk files",
            app.preferences_dialog.draft.autosave,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.autosave = !app.preferences_dialog.draft.autosave;
            },
        ),
    };
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(p.desk.alpha(0.72))
        .modal(true, |app: &mut App| app.close_prefs())
        .child(
            row()
                .absolute(80.0, 60.0)
                .w(640.0)
                .h(420.0)
                .fill(p.paper_editor)
                .padding(16.0)
                .gap(16.0)
                .child(nav)
                .child(
                    col()
                        .grow(1.0)
                        .gap(8.0)
                        .child(
                            text("Preferences")
                                .font(TextStyle::new(16.0, 600.0))
                                .color(p.text_primary),
                        )
                        .child(body.grow(1.0))
                        .child(
                            row()
                                .gap(8.0)
                                .child(
                                    chip("Cancel", p.desk, p.text_secondary)
                                        .on_press(|app: &mut App| app.close_prefs()),
                                )
                                .child(
                                    chip("Apply", p.accent, p.accent_on)
                                        .on_press(|app: &mut App| app.apply_prefs()),
                                ),
                        ),
                ),
        )
}

fn editor_prefs(app: &App, p: Palette) -> rune::El {
    let fonts = ["Segoe UI", "Cascadia Mono", "Consolas", "System Mono"];
    let mut font_row = row().gap(6.0);
    for (index, label) in fonts.iter().enumerate() {
        let selected =
            EditorFont::ALL.get(index).copied() == Some(app.preferences_dialog.draft.editor_font);
        font_row = font_row.child(
            chip(
                label,
                if selected { p.accent } else { p.desk },
                if selected {
                    p.accent_on
                } else {
                    p.text_primary
                },
            )
            .on_press(move |app: &mut App| {
                if let Some(font) = EditorFont::ALL.get(index).copied() {
                    app.preferences_dialog.draft.editor_font = font;
                }
            }),
        );
    }
    col()
        .gap(8.0)
        .child(text("Font").font(ui()).color(p.text_secondary))
        .child(font_row)
        .child(text("Size").font(ui()).color(p.text_secondary))
        .child(
            text_input(&app.prefs_font_size, ui())
                .single_line()
                .w(80.0)
                .on_edit(|app: &mut App| &mut app.prefs_font_size),
        )
        .child(toggle_row(
            "Line numbers",
            app.preferences_dialog.draft.show_line_numbers,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.show_line_numbers =
                    !app.preferences_dialog.draft.show_line_numbers;
                app.preferences.show_line_numbers = app.preferences_dialog.draft.show_line_numbers;
                app.editor
                    .set_show_line_numbers(app.preferences.show_line_numbers);
            },
        ))
        .child(toggle_row(
            "Word wrap",
            app.preferences_dialog.draft.word_wrap,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.word_wrap = !app.preferences_dialog.draft.word_wrap;
            },
        ))
        .child(toggle_row(
            "Spellcheck",
            app.preferences_dialog.draft.spellcheck,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.spellcheck = !app.preferences_dialog.draft.spellcheck;
            },
        ))
}

fn theme_prefs(app: &App, p: Palette) -> rune::El {
    let themes = [
        (ThemePreference::System, "System"),
        (ThemePreference::Light, "Light"),
        (ThemePreference::Dark, "Dark"),
    ];
    let mut row_el = row().gap(6.0);
    for (theme, label) in themes {
        let selected = app.preferences_dialog.draft.theme == theme;
        row_el = row_el.child(
            chip(
                label,
                if selected { p.accent } else { p.desk },
                if selected {
                    p.accent_on
                } else {
                    p.text_primary
                },
            )
            .on_press(move |app: &mut App| {
                app.preferences_dialog.draft.theme = theme;
            }),
        );
    }
    col()
        .gap(8.0)
        .child(text("Theme").font(ui()).color(p.text_secondary))
        .child(row_el)
}

fn typst_prefs(app: &App, p: Palette) -> rune::El {
    let update = match app.typst_update {
        UpdateState::Idle => "Check for updates",
        UpdateState::Checking => "Checking…",
        UpdateState::UpToDate => "Up to date",
        UpdateState::Available => "Install update",
        UpdateState::Installing => "Installing…",
        UpdateState::Failed => "Check failed",
    };
    col()
        .gap(8.0)
        .child(
            text(format!("Typst {}", app.typst_version))
                .font(ui())
                .color(p.text_primary),
        )
        .child(
            text("Executable override")
                .font(ui())
                .color(p.text_secondary),
        )
        .child(
            text_input(&app.prefs_typst_path, ui())
                .single_line()
                .w(280.0)
                .on_edit(|app: &mut App| &mut app.prefs_typst_path),
        )
        .child(chip(update, p.desk, p.text_primary).on_press(|app: &mut App| app.check_updates()))
        .child(toggle_row(
            "Install updates",
            app.preferences_dialog.draft.typst_install_updates,
            p,
            |app: &mut App| {
                app.preferences_dialog.draft.typst_install_updates =
                    !app.preferences_dialog.draft.typst_install_updates;
            },
        ))
}

fn dirty_close(app: &App, p: Palette) -> rune::El {
    let name = app
        .pending_close
        .and_then(|index| app.documents.get(index))
        .map(|doc| doc.title())
        .unwrap_or_else(|| "this document".into());
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(p.desk.alpha(0.72))
        .modal(true, |app: &mut App| app.cancel_close())
        .child(
            col()
                .absolute(280.0, 180.0)
                .w(420.0)
                .fill(p.paper_editor)
                .padding(16.0)
                .gap(12.0)
                .child(
                    text(format!("Save changes to {name}?"))
                        .font(ui())
                        .color(p.text_primary),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            chip("Save", p.accent, p.accent_on)
                                .on_press_tx(|app: &mut App, tx| app.save_and_close(tx)),
                        )
                        .child(
                            chip("Don't save", p.desk, p.text_primary)
                                .on_press(|app: &mut App| app.discard_close()),
                        )
                        .child(
                            chip("Cancel", p.desk, p.text_secondary)
                                .on_press(|app: &mut App| app.cancel_close()),
                        ),
                ),
        )
}

fn toggle_row(label: &str, on: bool, p: Palette, toggle: impl Fn(&mut App) + 'static) -> rune::El {
    row()
        .center_y()
        .gap(8.0)
        .child(text(label).font(ui()).color(p.text_primary))
        .child(
            chip(
                if on { "On" } else { "Off" },
                if on { p.accent } else { p.desk },
                if on { p.accent_on } else { p.text_secondary },
            )
            .on_press(toggle),
        )
}

fn chip(label: &str, fill: rune::Color, ink: rune::Color) -> rune::El {
    text(label)
        .font(ui())
        .color(ink)
        .padding(6.0)
        .fill(fill)
        .radius(8.0)
}

fn diagnostic_rows(app: &App) -> Vec<(bool, String, String, usize)> {
    let text = app.doc().session.buffer().as_text();
    let file = app
        .doc()
        .path
        .as_deref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("Untitled.typ");
    list_diagnostics(&text, app.doc().session.diagnostics())
        .into_iter()
        .map(|row| {
            (
                row.severity == typheme_editor::DiagnosticSeverity::Error,
                row.message,
                format!("{file}:{}", row.line),
                row.offset,
            )
        })
        .collect()
}

impl App {
    pub fn open_recent(&mut self, index: usize) {
        self.menu = None;
        if let Some(path) = self.recent.get(index).cloned() {
            self.open_path_later(path);
        }
    }

    pub fn toggle_theme(&mut self) {
        self.menu = None;
        self.preferences.theme = match self.preferences.theme {
            ThemePreference::Light => ThemePreference::Dark,
            ThemePreference::Dark | ThemePreference::System => ThemePreference::Light,
        };
        self.mode = match self.preferences.theme {
            ThemePreference::Dark => typheme_ui::Mode::Dark,
            _ => typheme_ui::Mode::Light,
        };
        self.editor.set_palette(self.palette());
    }
}
