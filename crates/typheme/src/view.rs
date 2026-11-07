//! Rune view of the desk-and-paper shell.
//!
//! Menus, tabs, find, the BiDi editor surface, preview pages, and diagnostics.
//! Preferences is a separate Rune window. The editor pixels come from cosmic-text.

use rune::{Cursor, Phase, ScrollSpec, col, el, row, text};
use rune_kit::{Kit, TextInput};

use typheme_editor::list_diagnostics;
use typheme_preview::FollowMode;
use typheme_ui::tokens::Mode;
use typheme_ui::{Command, Palette, first_command, matching_commands};

use crate::app::{App, Drawer, MenuId};
use crate::chrome::{ghost, marked, quiet, shell_kit};
use crate::prefs::ThemePreference;

pub fn view(app: &App, cx: &mut rune::Cx<App>) -> rune::El {
    let scale = cx.env().scale.max(1.0);
    app.editor.set_scale(scale);
    app.preview.borrow_mut().set_device_scale(scale);
    app.observe_system_dark(cx.env().system_dark);
    let dark = app.effective_dark();
    let p = Palette::for_mode(if dark { Mode::Dark } else { Mode::Light });
    let kit = shell_kit(dark, &p);
    let mut shell = col().w_full().h_full().fill(kit.c.page);
    if !app.focus_mode {
        shell = shell.child(menu_bar(app, &kit));
        shell = shell.child(tab_strip(app, &kit));
    }
    if app.doc().find.open {
        shell = shell.child(find_bar(app, &kit));
    }
    if app.command_palette {
        shell = shell.child(command_bar(app, &kit));
    }
    if app.about {
        shell = shell.child(about_bar(&kit));
    }
    shell = shell.child(workspace(app, &kit, p).grow(1.0).min_h(0.0).w_full());
    if app.menu.is_some() {
        shell = shell.child(menu_layer(app, &kit));
    }
    shell
}

fn workspace(app: &App, kit: &Kit, p: Palette) -> rune::El {
    let mut body = row()
        .w_full()
        .h_full()
        .min_h(0.0)
        .on_layout(|app: &mut App, rect| {
            app.note_width(rect[2]);
            app.sync_os_theme();
        });
    if let Some(drawer) = app.drawer {
        body = body.child(structure_drawer(app, drawer, kit));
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
    let editor_share = if app.preview_visible { app.split } else { 1.0 };
    body = body.child(
        editor_pane(app, kit, p)
            .grow(editor_share)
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
            preview_pane(app, kit, p)
                .grow(1.0 - app.split)
                .min_w(0.0)
                .min_h(0.0)
                .h_full(),
        );
    }
    let pad = if app.focus_mode { 0.0 } else { 16.0 };
    let mut column = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(pad)
        .gap(if app.focus_mode { 0.0 } else { 10.0 })
        .child(body.grow(1.0).min_h(0.0));
    if app.diagnostics_open && !app.focus_mode {
        column = column.child(diagnostics(app, kit));
    }
    column
}

fn editor_pane(app: &App, kit: &Kit, p: Palette) -> rune::El {
    let height = app
        .editor
        .content_height()
        .max(app.editor.viewport_size().1)
        .max(1.0);
    let paper_h = app.editor.viewport_size().1.max(1.0);
    let editor = EditorHandle::editor(app);
    kit.elevate(
        col()
            .fill(p.paper_editor)
            .radius(kit.radius.md)
            .border(1.0, kit.c.border_muted)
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
                    .child({
                        let mut sheet = el().h(height).w_full().child(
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
                        );
                        if !app.completions.is_empty() {
                            let (x, y) = app.editor.caret_popup_origin();
                            let room = (app.editor.viewport_size().0 - 220.0).max(0.0);
                            sheet = sheet
                                .child(completion_popup(app, kit).absolute(x.min(room), y + 2.0));
                        }
                        sheet
                    }),
            ),
        &kit.elevation.raised,
    )
}

/// Holds the editor handle the scroll callback needs.
struct EditorHandle;
impl EditorHandle {
    fn editor(app: &App) -> std::rc::Rc<typheme_ui::EditorSurface> {
        std::rc::Rc::clone(&app.editor)
    }
}

fn preview_pane(app: &App, kit: &Kit, p: Palette) -> rune::El {
    let frozen = app.doc().preview.mode.is_frozen();
    let preview = std::rc::Rc::clone(&app.preview);
    let (content_w, content_h) = app.preview.borrow().content_size();
    let frames = app.preview.borrow().page_frames();
    let mut pages = el().w(content_w.max(1.0)).h(content_h.max(1.0));
    if app.pages.is_empty() {
        pages = pages.child(
            text(preview_status(
                app.preview_busy,
                app.compile_error.as_deref(),
            ))
            .font(kit.ty.ui)
            .color(kit.c.text_faint)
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
        if let Some(region) = app
            .doc()
            .preview
            .highlight
            .filter(|region| region.page == index)
            && let Some((pixel_w, pixel_h)) = app.preview.borrow().page_pixel_size(index)
        {
            let sx = width / pixel_w.max(1.0);
            let sy = height / pixel_h.max(1.0);
            pages = pages.child(
                el().absolute(x + region.x * sx, y + region.y * sy)
                    .w((region.width * sx).max(4.0))
                    .h((region.height * sy).max(3.0))
                    .fill(p.accent.alpha(0.28)),
            );
        }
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
        .on_wheel(|app: &mut App, wheel: rune::WheelEvent, _| app.preview_wheel(&wheel))
        .on_magnify(|app: &mut App, magnify: rune::MagnifyEvent, _| app.preview_pinch(&magnify))
        .child(preview_header(app, kit, p))
        .child(
            col()
                .fill(p.paper_preview)
                .radius(kit.radius.md)
                .border(1.0, kit.c.border_muted)
                .grow(1.0)
                .min_h(0.0)
                .child(scroller),
        )
}

fn tool_cluster(kit: &Kit) -> rune::El {
    row()
        .h(32.0)
        .center_y()
        .gap(2.0)
        .px(4.0)
        .fill(kit.c.layer_02)
        .radius(kit.radius.md)
        .border(1.0, kit.c.border_muted)
}

fn preview_header(app: &App, kit: &Kit, _p: Palette) -> rune::El {
    let follow = app.doc().preview.mode;
    let live_label = match follow {
        FollowMode::Live => "Live",
        FollowMode::Frozen => "Frozen",
    };
    let page = format!(
        "{} / {}",
        app.doc().preview.page,
        app.doc().preview.page_count
    );
    let zoom = app.preview.borrow().zoom_percent();
    let zoom_label = if zoom == 100 {
        "Fit".to_owned()
    } else {
        format!("{zoom}%")
    };
    let (issues, issue_color) = issue_chip(app, kit);
    let zoom_group = tool_cluster(kit)
        .child(
            quiet("−")
                .on_press_tx(|app: &mut App, tx| app.run_command(Command::ZoomOut, tx))
                .build(kit),
        )
        .child(
            quiet(zoom_label)
                .on_press_tx(|app: &mut App, tx| app.run_command(Command::ZoomFit, tx))
                .build(kit),
        )
        .child(
            quiet("+")
                .on_press_tx(|app: &mut App, tx| app.run_command(Command::ZoomIn, tx))
                .build(kit),
        );
    let page_group = tool_cluster(kit)
        .child(
            quiet("‹")
                .on_press_tx(|app: &mut App, tx| app.prev_page(tx))
                .build(kit),
        )
        .child(text(page).font(kit.ty.ui).color(kit.c.text_base).px(6.0))
        .child(
            quiet("›")
                .on_press_tx(|app: &mut App, tx| app.next_page(tx))
                .build(kit),
        );
    row()
        .h(40.0)
        .center_y()
        .gap(8.0)
        .px(4.0)
        .child(
            marked(live_label)
                .on_press(|app: &mut App| app.toggle_frozen())
                .build(kit),
        )
        .child(zoom_group)
        .child(page_group)
        .child(el().grow(1.0))
        .child(
            text(issues)
                .font(kit.ty.small)
                .color(issue_color)
                .px(8.0)
                .on_press(|app: &mut App| app.diagnostics_open = !app.diagnostics_open),
        )
}

fn issue_chip(app: &App, kit: &Kit) -> (String, rune::Color) {
    if let Some(error) = &app.compile_error {
        let line = error.lines().next().unwrap_or(error).trim();
        let end = line
            .char_indices()
            .nth(72)
            .map(|(index, _)| index)
            .unwrap_or(line.len());
        return (format!("Preview · {}", &line[..end]), kit.c.danger.fg);
    }
    let rows = diagnostic_rows(app);
    let errors = rows.iter().filter(|row| row.0).count();
    let warnings = rows.len() - errors;
    if errors > 0 {
        (format!("{errors} errors"), kit.c.danger.fg)
    } else if warnings > 0 {
        (format!("{warnings} warnings"), kit.c.warning.fg)
    } else {
        ("No issues".to_owned(), kit.c.text_faint)
    }
}

/// What the empty preview shows. A failed compile must not stay on "Compiling".
pub fn preview_status(busy: bool, error: Option<&str>) -> String {
    if let Some(error) = error {
        let line = error.lines().next().unwrap_or(error).trim();
        let end = line
            .char_indices()
            .nth(160)
            .map(|(index, _)| index)
            .unwrap_or(line.len());
        format!("Preview failed: {}", &line[..end])
    } else if busy {
        "Compiling preview…".to_owned()
    } else {
        "No preview".to_owned()
    }
}

fn menu_bar(app: &App, kit: &Kit) -> rune::El {
    let mut bar = row()
        .h(36.0)
        .center_y()
        .px(8.0)
        .gap(2.0)
        .fill(kit.c.layer_01)
        .child(el().w(18.0).h(18.0).pixels(&app.window_mark));
    for (id, label) in [
        (MenuId::File, "File"),
        (MenuId::Edit, "Edit"),
        (MenuId::View, "View"),
    ] {
        let open = app.menu == Some(id);
        let shown = menu_is_open(app, id);
        let button = if shown { marked(label) } else { ghost(label) };
        bar = bar.child(
            button
                .expanded(shown)
                .on_press(move |app: &mut App| {
                    app.menu = if open { None } else { Some(id) };
                })
                .build(kit),
        );
    }
    bar.child(
        ghost("Typst docs")
            .on_press_tx(|app: &mut App, tx| {
                app.menu = None;
                app.run_command(Command::TypstDocs, tx);
            })
            .build(kit),
    )
}

fn menu_is_open(app: &App, id: MenuId) -> bool {
    match app.menu {
        Some(MenuId::Recent) => id == MenuId::File,
        Some(MenuId::Zoom) => id == MenuId::View,
        Some(open) => open == id,
        None => false,
    }
}

fn tab_strip(app: &App, kit: &Kit) -> rune::El {
    let mut tabs = row()
        .h(36.0)
        .center_y()
        .px(8.0)
        .gap(4.0)
        .fill(kit.c.layer_01);
    for (index, document) in app.documents.iter().enumerate() {
        let active = index == app.active;
        let title = document.title();
        let mut tab = row()
            .center_y()
            .gap(2.0)
            .px(4.0)
            .h(28.0)
            .radius(kit.radius.sm);
        if active {
            tab = tab
                .fill(kit.c.bg_accent.alpha(0.14))
                .child(el().w(3.0).h(14.0).radius(1.5).fill(kit.c.bg_accent));
        }
        tabs = tabs.child(
            tab.child(
                text(title)
                    .font(kit.ty.ui)
                    .color(if active {
                        kit.c.text_accent
                    } else {
                        kit.c.text_muted
                    })
                    .px(6.0)
                    .on_press(move |app: &mut App| app.select_tab(index)),
            )
            .child(
                ghost("×")
                    .on_press(move |app: &mut App| app.close_tab(index))
                    .build(kit),
            ),
        );
    }
    tabs
}

fn find_bar_key(app: &mut App, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if event.key == rune::Key::Escape {
        app.close_find();
        tx.blur();
        true
    } else {
        false
    }
}

fn find_bar(app: &App, kit: &Kit) -> rune::El {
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
        .fill(kit.c.layer_01)
        .center_y()
        .gap(6.0)
        .px(10.0)
        .py(6.0)
        .child(
            TextInput::new(&app.find_query)
                .placeholder("Find")
                .width(Some(180.0))
                .on_edit(|app: &mut App| &mut app.find_query)
                .on_key(find_bar_key)
                .on_change(|app: &mut App, tx| app.find_changed(tx))
                .on_submit(|app: &mut App, tx| app.find_step(true, tx))
                .build(kit)
                .key("find-query"),
        )
        .child(text(count).font(kit.ty.small).color(kit.c.text_muted))
        .child(
            ghost(case_label)
                .on_press_tx(|app: &mut App, tx| app.toggle_find_case(tx))
                .build(kit),
        )
        .child(
            ghost("Prev")
                .on_press_tx(|app: &mut App, tx| app.find_step(false, tx))
                .build(kit),
        )
        .child(
            ghost("Next")
                .on_press_tx(|app: &mut App, tx| app.find_step(true, tx))
                .build(kit),
        )
        .child(
            TextInput::new(&app.find_replace)
                .placeholder("Replace")
                .width(Some(140.0))
                .on_edit(|app: &mut App| &mut app.find_replace)
                .on_key(find_bar_key)
                .on_change(|app: &mut App, _| app.replace_changed())
                .on_submit(|app: &mut App, tx| app.replace_current(tx))
                .build(kit),
        )
        .child(
            quiet("Replace")
                .on_press_tx(|app: &mut App, tx| app.replace_current(tx))
                .build(kit),
        )
        .child(
            ghost("×")
                .on_press(|app: &mut App| app.close_find())
                .build(kit),
        )
}

fn completion_popup(app: &App, kit: &Kit) -> rune::El {
    let mut list = col()
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted)
        .radius(kit.radius.md)
        .px(6.0)
        .py(4.0)
        .gap(2.0);
    for (index, item) in app.completions.iter().enumerate().take(8) {
        let label = item.label.to_owned();
        let button = if index == app.completion_index {
            marked(label)
        } else {
            ghost(label)
        };
        list = list.child(
            button
                .on_press_tx(move |app: &mut App, tx| app.accept_completion(index, tx))
                .build(kit),
        );
    }
    list
}

fn command_bar(app: &App, kit: &Kit) -> rune::El {
    let mut list = col().gap(2.0);
    for (label, command) in matching_commands(&app.command_query.text)
        .into_iter()
        .take(8)
    {
        list = list.child(
            kit.interactive(
                text(label.to_owned())
                    .font(kit.ty.ui)
                    .color(kit.c.text_base)
                    .px(8.0)
                    .py(4.0)
                    .radius(kit.radius.sm),
            )
            .on_press_tx(move |app: &mut App, tx| app.run_command(command, tx)),
        );
    }
    col()
        .fill(kit.c.layer_01)
        .padding(10.0)
        .gap(8.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    TextInput::new(&app.command_query)
                        .placeholder("Command")
                        .width(Some(280.0))
                        .on_edit(|app: &mut App| &mut app.command_query)
                        .on_submit(|app: &mut App, tx| {
                            if let Some(command) = first_command(&app.command_query.text) {
                                app.run_command(command, tx);
                            }
                        })
                        .build(kit)
                        .key("command-query"),
                )
                .child(
                    ghost("×")
                        .on_press(|app: &mut App| {
                            app.command_palette = false;
                            app.command_query.replace_text("");
                        })
                        .build(kit),
                ),
        )
        .child(list)
}

fn about_bar(kit: &Kit) -> rune::El {
    row()
        .fill(kit.c.layer_01)
        .center_y()
        .px(12.0)
        .py(8.0)
        .child(
            text("Typheme — Typst writing environment")
                .font(kit.ty.ui)
                .color(kit.c.text_base),
        )
        .child(el().grow(1.0))
        .child(
            ghost("×")
                .on_press(|app: &mut App| app.about = false)
                .build(kit),
        )
}

fn structure_drawer(app: &App, drawer: Drawer, kit: &Kit) -> rune::El {
    let title = match drawer {
        Drawer::Outline => "Outline",
        Drawer::Labels => "Labels",
    };
    let mut list = col().gap(6.0).child(
        row()
            .center_y()
            .child(text(title).font(kit.ty.ui_medium).color(kit.c.text_base))
            .child(el().grow(1.0))
            .child(
                ghost("×")
                    .on_press(move |app: &mut App| {
                        app.drawer = None;
                    })
                    .build(kit),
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
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        );
    }
    for (label, offset) in entries {
        list = list.child(
            kit.interactive(
                text(label)
                    .font(kit.ty.ui)
                    .color(kit.c.text_muted)
                    .px(6.0)
                    .py(3.0)
                    .radius(kit.radius.sm),
            )
            .on_press_tx(move |app: &mut App, tx| app.jump_structure(offset, tx)),
        );
    }
    col()
        .w(app.drawer_width)
        .h_full()
        .fill(kit.c.layer_01)
        .radius(kit.radius.md)
        .padding(12.0)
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

fn diagnostics(app: &App, kit: &Kit) -> rune::El {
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
        let color = if *error {
            kit.c.danger.fg
        } else {
            kit.c.warning.fg
        };
        let kind = if *error { "error" } else { "warning" };
        let line = format!("{kind}  {message}  {location}");
        let offset = *offset;
        list = list.child(
            text(line)
                .font(kit.ty.small)
                .color(color)
                .on_press_tx(move |app: &mut App, tx| app.jump_diagnostic(offset, tx)),
        );
    }
    if !any {
        list = list.child(
            text("No diagnostics")
                .font(kit.ty.small)
                .color(kit.c.text_faint),
        );
    }
    col()
        .h(app.diagnostics_height)
        .fill(kit.c.bg_base)
        .radius(kit.radius.md)
        .border(1.0, kit.c.border_muted)
        .padding(10.0)
        .gap(8.0)
        .child(
            el().h(6.0)
                .w_full()
                .fill(kit.c.border_muted)
                .cursor(Cursor::ResizeRow)
                .on_drag(|app: &mut App, drag, _| app.drag_diagnostics(drag)),
        )
        .child(
            row()
                .center_y()
                .child(
                    text("Diagnostics")
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(el().grow(1.0))
                .child(
                    ghost("×")
                        .on_press(|app: &mut App| app.diagnostics_open = false)
                        .build(kit),
                ),
        )
        .child(
            TextInput::new(&app.diag_filter)
                .placeholder("Filter diagnostics")
                .width(None)
                .on_edit(|app: &mut App| &mut app.diag_filter)
                .build(kit),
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

fn menu_layer(app: &App, kit: &Kit) -> rune::El {
    let Some(menu) = app.menu else {
        return el();
    };
    let mut items = kit.elevate(
        col()
            .fill(kit.c.bg_base)
            .padding(4.0)
            .gap(1.0)
            .radius(kit.radius.md)
            .border(1.0, kit.c.border_muted),
        &kit.elevation.floating,
    );
    for (label, shortcut, command) in menu_items(app, menu) {
        let row = kit.interactive(
            row()
                .w(232.0)
                .h(28.0)
                .center_y()
                .px(8.0)
                .radius(kit.radius.sm)
                .child(text(label).font(kit.ty.ui_compact).color(kit.c.text_base))
                .child(el().grow(1.0))
                .child(text(shortcut).font(kit.ty.small).color(kit.c.text_faint)),
        );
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
            run("Typst docs", "", Command::TypstDocs),
            ("Choose Typst…".into(), "", MenuCommand::Toolchain),
            run("About Typheme", "", Command::About),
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
            run("Labels", "Ctrl+L", Command::ToggleLabels),
            run("Diagnostics", "Ctrl+`", Command::ToggleDiagnostics),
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
    }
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
        let dark = self.effective_dark();
        self.preferences.theme = if dark {
            ThemePreference::Light
        } else {
            ThemePreference::Dark
        };
        self.sync_os_theme();
        self.painted_dark.set(self.mode == typheme_ui::Mode::Dark);
        self.editor.set_palette(self.palette());
    }
}

#[cfg(test)]
mod tests {
    use super::preview_status;

    #[test]
    fn a_failed_compile_is_not_left_on_compiling() {
        let failed = preview_status(false, Some("error: unknown variable: cases"));
        assert!(failed.contains("Preview failed"));
        assert!(!failed.contains("Compiling"));
        assert_eq!(preview_status(true, None), "Compiling preview…");
        assert_eq!(preview_status(false, None), "No preview");
    }
}
