use iced::widget::{button, column, container, mouse_area, row, space, text, text_input};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length};

use typheme_preview::FollowMode;

use crate::Message as AppMessage;
use crate::tokens::{
    FONT_SIZE_UI, Palette, RADIUS_CONTROL, RADIUS_PAGE, SIZE_PREVIEW_HEADER, SIZE_STATUS,
    SIZE_TABSTRIP, SIZE_TOPBAR, SPACE_EDITOR_PADDING, SPACE_WINDOW_INSET, SPLIT_EDITOR,
    SPLIT_PREVIEW,
};

#[derive(Debug, Clone)]
pub enum Message {
    NewDocument,
    OpenDocument,
    SaveDocument,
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
    FindChanged(String),
    ReplaceChanged(String),
    FindNext,
    ReplaceCurrent,
    CloseFind,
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
}

pub fn view<'a>(
    chrome: Chrome,
    editor: Element<'a, AppMessage>,
    preview: Element<'a, AppMessage>,
    find: Option<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let p = chrome.palette;

    let body: Element<'_, AppMessage> = if chrome.preview_visible {
        row![
            editor_pane(editor, p).width(Length::FillPortion(SPLIT_EDITOR)),
            hairline(p),
            preview_pane(&chrome, preview).width(Length::FillPortion(SPLIT_PREVIEW)),
        ]
        .height(Fill)
        .into()
    } else {
        row![editor_pane(editor, p).width(Fill)].height(Fill).into()
    };

    let mut layout = column![title_bar(&chrome), tab_strip(&chrome)];
    if let Some(find) = find {
        layout = layout.push(find);
    }
    layout = layout
        .push(
            container(body)
                .padding(SPACE_WINDOW_INSET)
                .width(Fill)
                .height(Fill)
                .style(move |_| fill(p.desk)),
        )
        .push(status_line(&chrome));

    container(layout.width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .style(move |_| fill(p.desk))
        .into()
}

pub fn find_bar<'a>(
    query: &'a str,
    replacement: &'a str,
    current: usize,
    matches: usize,
    p: Palette,
) -> Element<'a, AppMessage> {
    let count = if matches == 0 {
        "No matches".to_owned()
    } else {
        format!("{}/{}", current + 1, matches)
    };
    container(
        row![
            text_input("Find", query)
                .on_input(|value| AppMessage::Chrome(Message::FindChanged(value)))
                .padding([5, 8]),
            text(count).size(FONT_SIZE_UI).color(p.text_secondary),
            ghost_button("Next", Message::FindNext, p),
            text_input("Replace", replacement)
                .on_input(|value| AppMessage::Chrome(Message::ReplaceChanged(value)))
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

fn title_bar(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    let preview_label = if chrome.preview_visible {
        "Preview"
    } else {
        "Preview off"
    };

    container(
        row![
            mouse_area(
                container(text("Typheme").size(FONT_SIZE_UI).color(p.text_primary))
                    .width(Fill)
                    .height(SIZE_TOPBAR)
                    .align_y(Alignment::Center),
            )
            .on_press(AppMessage::Chrome(Message::DragWindow)),
            ghost_button("New", Message::NewDocument, p),
            ghost_button("Open", Message::OpenDocument, p),
            ghost_button("Save", Message::SaveDocument, p),
            ghost_button("Export PDF", Message::ExportPdf, p),
            ghost_button(preview_label, Message::TogglePreview, p),
            ghost_button("—", Message::MinimizeWindow, p),
            ghost_button("□", Message::ToggleMaximizeWindow, p),
            ghost_button("×", Message::CloseWindow, p),
        ]
        .align_y(Alignment::Center)
        .spacing(12)
        .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_TOPBAR)
    .style(move |_| fill(p.desk))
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
                            .style(move |_| fill(if active { p.accent } else { p.desk_elevated })),
                    ]
                    .spacing(4)
                    .align_x(Alignment::Start),
                )
                .on_press(AppMessage::Chrome(Message::SelectTab(index)))
                .padding([4, 10])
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

    container(
        row![
            pill,
            space::horizontal(),
            ghost_button("−", Message::ZoomOut, p),
            ghost_button_owned(
                if chrome.zoom_percent == 100 {
                    "Fit".to_owned()
                } else {
                    format!("{}%", chrome.zoom_percent)
                },
                Message::ZoomReset,
                p,
            ),
            ghost_button("+", Message::ZoomIn, p),
            prev,
            text(page_label).size(FONT_SIZE_UI).color(p.text_mute),
            next,
        ]
        .align_y(Alignment::Center)
        .padding([0, 8]),
    )
    .width(Fill)
    .height(SIZE_PREVIEW_HEADER)
    .into()
}

fn status_line(chrome: &Chrome) -> Element<'static, AppMessage> {
    let p = chrome.palette;
    container(
        row![
            text(chrome.status.clone())
                .size(FONT_SIZE_UI)
                .color(p.text_secondary),
            space::horizontal(),
            text("LF").size(FONT_SIZE_UI).color(p.text_mute),
        ]
        .align_y(Alignment::Center)
        .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_STATUS)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn ghost_button<'a>(label: &'a str, message: Message, p: Palette) -> Element<'a, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_secondary))
        .on_press(AppMessage::Chrome(message))
        .padding([4, 10])
        .style(move |_, _| button::Style {
            background: None,
            text_color: p.text_secondary,
            border: Border::default(),
            ..button::Style::default()
        })
        .into()
}

fn ghost_button_disabled<'a>(label: &'a str, p: Palette) -> Element<'a, AppMessage> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_mute))
        .padding([4, 10])
        .style(move |_, _| button::Style {
            background: None,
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
        .style(move |_, _| button::Style {
            background: None,
            text_color: p.text_secondary,
            border: Border::default(),
            ..button::Style::default()
        })
        .into()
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
        .style(move |_, _| button::Style {
            background: Some(Background::Color(background)),
            text_color: fg,
            border: Border {
                radius: RADIUS_CONTROL.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..button::Style::default()
        })
        .into()
}

fn hairline<'a>(p: Palette) -> container::Container<'a, AppMessage> {
    container(space::vertical())
        .width(1)
        .height(Fill)
        .style(move |_| fill(p.hairline))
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
        ..container::Style::default()
    }
}
