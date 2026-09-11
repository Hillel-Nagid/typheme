use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length};

use typheme_preview::FollowMode;

use crate::tokens::{
    Palette, FONT_SIZE_EDITOR, FONT_SIZE_UI, RADIUS_CONTROL, RADIUS_PAGE, SIZE_PREVIEW_HEADER,
    SIZE_STATUS, SIZE_TABSTRIP, SIZE_TOPBAR, SPACE_EDITOR_PADDING, SPACE_WINDOW_INSET,
    SPLIT_EDITOR, SPLIT_PREVIEW,
};

#[derive(Debug, Clone, Copy)]
pub enum Message {
    TogglePreview,
    ToggleFrozen,
}

pub struct Chrome<'a> {
    pub palette: Palette,
    pub tab_label: &'a str,
    pub editor_placeholder: &'a str,
    pub preview_visible: bool,
    pub follow: FollowMode,
    pub page: u32,
    pub page_count: u32,
}

pub fn view(chrome: Chrome<'_>) -> Element<'_, Message> {
    let p = chrome.palette;

    let body: Element<'_, Message> = if chrome.preview_visible {
        row![
            editor_pane(&chrome).width(Length::FillPortion(SPLIT_EDITOR)),
            hairline(p),
            preview_pane(&chrome).width(Length::FillPortion(SPLIT_PREVIEW)),
        ]
        .height(Fill)
        .into()
    } else {
        row![editor_pane(&chrome).width(Fill)]
            .height(Fill)
            .into()
    };

    container(
        column![
            title_bar(&chrome),
            tab_strip(&chrome),
            container(body)
                .padding(SPACE_WINDOW_INSET)
                .width(Fill)
                .height(Fill)
                .style(move |_| fill(p.desk)),
            status_line(&chrome),
        ]
        .width(Fill)
        .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_| fill(p.desk))
    .into()
}

fn title_bar<'a>(chrome: &Chrome<'_>) -> Element<'a, Message> {
    let p = chrome.palette;
    let preview_label = if chrome.preview_visible {
        "Preview"
    } else {
        "Preview off"
    };

    container(
        row![
            text("Typheme")
                .size(FONT_SIZE_UI)
                .color(p.text_primary),
            space::horizontal(),
            ghost_button(preview_label, Message::TogglePreview, p),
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

fn tab_strip<'a>(chrome: &Chrome<'a>) -> Element<'a, Message> {
    let p = chrome.palette;
    container(
        row![
            column![
                text(chrome.tab_label)
                    .size(FONT_SIZE_UI)
                    .color(p.text_primary),
                container(space::horizontal())
                    .width(72)
                    .height(2)
                    .style(move |_| fill(p.accent)),
            ]
            .spacing(4)
            .align_x(Alignment::Start),
            space::horizontal(),
        ]
        .align_y(Alignment::End)
        .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_TABSTRIP)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn editor_pane<'a>(chrome: &Chrome<'a>) -> container::Container<'a, Message> {
    let p = chrome.palette;
    container(
        text(chrome.editor_placeholder)
            .size(FONT_SIZE_EDITOR)
            .color(p.text_faint)
            .font(iced::Font::MONOSPACE),
    )
    .padding(SPACE_EDITOR_PADDING)
    .width(Fill)
    .height(Fill)
    .style(move |_| paper(p.paper_editor, p.hairline, RADIUS_PAGE))
}

fn preview_pane<'a>(chrome: &Chrome<'_>) -> container::Container<'a, Message> {
    let p = chrome.palette;
    container(
        column![
            preview_header(chrome),
            container(
                text("Preview pages land in M0.2")
                    .size(FONT_SIZE_UI)
                    .color(p.text_faint),
            )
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

fn preview_header<'a>(chrome: &Chrome<'_>) -> Element<'a, Message> {
    let p = chrome.palette;
    let pill = match chrome.follow {
        FollowMode::Live => pill("Live", p.accent, p.accent_on, Message::ToggleFrozen),
        FollowMode::Frozen => pill("Frozen", p.frozen_bg, p.frozen, Message::ToggleFrozen),
    };

    container(
        row![
            pill,
            space::horizontal(),
            text(format!("{} / {}", chrome.page, chrome.page_count))
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
        ]
        .align_y(Alignment::Center)
        .padding([0, 8]),
    )
    .width(Fill)
    .height(SIZE_PREVIEW_HEADER)
    .into()
}

fn status_line<'a>(chrome: &Chrome<'_>) -> Element<'a, Message> {
    let p = chrome.palette;
    container(
        row![
            text("— · — · 0 errors · Typst —")
                .size(FONT_SIZE_UI)
                .color(p.text_secondary),
            space::horizontal(),
            text("LF")
                .size(FONT_SIZE_UI)
                .color(p.text_mute),
        ]
        .align_y(Alignment::Center)
        .padding([0, 16]),
    )
    .width(Fill)
    .height(SIZE_STATUS)
    .style(move |_| fill(p.desk_elevated))
    .into()
}

fn ghost_button<'a>(label: &'a str, message: Message, p: Palette) -> Element<'a, Message> {
    button(text(label).size(FONT_SIZE_UI).color(p.text_secondary))
        .on_press(message)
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
) -> Element<'a, Message> {
    button(text(label).size(FONT_SIZE_UI).color(fg))
        .on_press(message)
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

fn hairline<'a>(p: Palette) -> container::Container<'a, Message> {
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
