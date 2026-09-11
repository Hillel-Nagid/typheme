use iced::window;
use iced::{Element, Size, Task, Theme};

use typheme_editor::Session;
use typheme_preview::PreviewState;
use typheme_typst::InProcessBackend;
use typheme_ui::{
    chrome_view, iced_theme, Chrome, ChromeMessage, EditorCanvas, Mode, Palette, PANE_MIN,
};

const SAMPLE: &str = include_str!("../../../samples/bilingual-article.typ");

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("typheme=info")),
        )
        .init();

    iced::application(App::new, App::update, App::view)
        .title("Typheme")
        .theme(App::theme)
        .window(window::Settings {
            size: Size::new(1280.0, 800.0),
            min_size: Some(Size::new(PANE_MIN * 2.0, 480.0)),
            position: window::Position::Centered,
            ..window::Settings::default()
        })
        .run()
}

struct App {
    mode: Mode,
    #[allow(dead_code)]
    session: Session,
    editor: EditorCanvas,
    preview: PreviewState,
    preview_visible: bool,
    _backend: InProcessBackend,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Chrome(ChromeMessage),
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let palette = Palette::for_mode(Mode::Light);
        let session = Session::from_text(SAMPLE);
        let editor = EditorCanvas::new(session.buffer().as_text(), palette.text_primary);
        (
            Self {
                mode: Mode::Light,
                session,
                editor,
                preview: PreviewState::new(),
                preview_visible: true,
                _backend: InProcessBackend,
            },
            Task::none(),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Chrome(ChromeMessage::TogglePreview) => {
                self.preview_visible = !self.preview_visible;
            }
            Message::Chrome(ChromeMessage::ToggleFrozen) => {
                self.preview.toggle_frozen();
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        chrome_view(
            Chrome {
                palette: Palette::for_mode(self.mode),
                tab_label: "bilingual-article.typ",
                preview_visible: self.preview_visible,
                follow: self.preview.mode,
                page: self.preview.page,
                page_count: self.preview.page_count,
            },
            self.editor.view(),
        )
        .map(Message::Chrome)
    }

    fn theme(&self) -> Theme {
        iced_theme(self.mode)
    }
}
