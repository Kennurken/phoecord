//! A modal a plugin opens (task 2.3.12): a title, a body of text and fields, and buttons. Plain
//! data, so it crosses the WASM boundary and the loader's IPC unchanged; the loader draws it over
//! the client's window (`phoecord-loader`, `ui::modal`), and what the user does with it comes
//! back as the plugin's [`UiEvent::ModalField`](crate::UiEvent::ModalField),
//! [`UiEvent::ModalAction`](crate::UiEvent::ModalAction) and
//! [`UiEvent::ModalClosed`](crate::UiEvent::ModalClosed).
//!
//! A plugin opens one with [`Host::open_modal`](crate::Host::open_modal) and closes it with
//! [`Host::close_modal`](crate::Host::close_modal); the user closes it with Escape, a click
//! outside it or one of its buttons.

/// The most items in a body, and the most buttons: more are refused by [`Modal::check`].
pub const MAX_PARTS: usize = 32;
/// The most characters of any one text of a modal; longer texts are refused by [`Modal::check`].
pub const MAX_TEXT: usize = 4000;
/// The longest side of a [`ModalItem::Image`], in pixels; a larger one is refused.
pub const MAX_IMAGE_SIDE: u32 = 2048;

/// One part of a modal's body.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModalItem {
    /// Text in the client's own colour.
    Text(String),
    /// Secondary text.
    Muted(String),
    /// Text that warns.
    Alert(String),
    /// A text field with a label above it. What the user typed comes back as
    /// [`UiEvent::ModalField`](crate::UiEvent::ModalField) with `id` before each action, as long
    /// as it is not empty. A new field is empty: the client's text field cannot be given a value.
    Field { id: String, label: String },
    /// A picture from an `https` URL, `width` by `height` pixels (task 2.4.10). The client loads
    /// and draws it as it does its own pictures; where the host cannot build an image element
    /// the link is shown as text instead.
    Image {
        url: String,
        width: u32,
        height: u32,
    },
}

/// How a button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ButtonTone {
    /// A filled button in the accent colour.
    Primary,
    /// A grey button.
    #[default]
    Plain,
    /// A red button.
    Danger,
}

/// A button at the foot of a modal.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModalButton {
    /// Comes back as [`UiEvent::ModalAction::action`](crate::UiEvent::ModalAction).
    pub id: String,
    pub label: String,
    pub tone: ButtonTone,
    /// Whether the modal stays open after the click (a "Copy" button); it closes by default.
    pub keep_open: bool,
}

impl ModalButton {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> ModalButton {
        ModalButton {
            id: id.into(),
            label: label.into(),
            tone: ButtonTone::Plain,
            keep_open: false,
        }
    }

    pub fn tone(mut self, tone: ButtonTone) -> ModalButton {
        self.tone = tone;
        self
    }

    /// The modal stays open when this button is clicked.
    pub fn keep_open(mut self) -> ModalButton {
        self.keep_open = true;
        self
    }
}

/// A modal, as [`Host::open_modal`](crate::Host::open_modal) takes it. Built with [`Modal::new`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Modal {
    /// Names the modal in the plugin's events and in `close_modal`. Opening a modal with the id of
    /// one of the plugin's that is open replaces it.
    pub id: String,
    pub title: String,
    pub body: Vec<ModalItem>,
    pub buttons: Vec<ModalButton>,
}

/// Why [`Modal::check`] refused a modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModalError {
    /// The id is empty.
    NoId,
    /// More than [`MAX_PARTS`] body items or buttons.
    TooMany,
    /// A text longer than [`MAX_TEXT`] characters.
    TooLong,
    /// Two fields or two buttons share an id.
    Duplicate(String),
    /// An image whose URL is not `https`, or whose size is zero or above [`MAX_IMAGE_SIDE`].
    BadImage,
}

impl std::fmt::Display for ModalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModalError::NoId => f.write_str("the modal has no id"),
            ModalError::TooMany => write!(f, "more than {MAX_PARTS} body items or buttons"),
            ModalError::TooLong => write!(f, "a text of more than {MAX_TEXT} characters"),
            ModalError::Duplicate(id) => write!(f, "two fields or two buttons are called {id}"),
            ModalError::BadImage => write!(
                f,
                "an image that is not https, or not 1 to {MAX_IMAGE_SIDE} pixels a side"
            ),
        }
    }
}

impl std::error::Error for ModalError {}

impl Modal {
    /// A modal with a title and nothing else: add [`Modal::with`] items and [`Modal::button`]s.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Modal {
        Modal {
            id: id.into(),
            title: title.into(),
            body: Vec::new(),
            buttons: Vec::new(),
        }
    }

    pub fn with(mut self, item: ModalItem) -> Modal {
        self.body.push(item);
        self
    }

    pub fn text(self, text: impl Into<String>) -> Modal {
        self.with(ModalItem::Text(text.into()))
    }

    pub fn field(self, id: impl Into<String>, label: impl Into<String>) -> Modal {
        self.with(ModalItem::Field {
            id: id.into(),
            label: label.into(),
        })
    }

    /// A picture from an `https` URL ([`ModalItem::Image`]).
    pub fn image(self, url: impl Into<String>, width: u32, height: u32) -> Modal {
        self.with(ModalItem::Image {
            url: url.into(),
            width,
            height,
        })
    }

    pub fn button(mut self, button: ModalButton) -> Modal {
        self.buttons.push(button);
        self
    }

    /// Whether a host may show this modal: it has an id, a bounded size and no two fields or
    /// buttons with one id.
    pub fn check(&self) -> Result<(), ModalError> {
        if self.id.is_empty() {
            return Err(ModalError::NoId);
        }
        if self.body.len() > MAX_PARTS || self.buttons.len() > MAX_PARTS {
            return Err(ModalError::TooMany);
        }
        let long = |s: &str| s.chars().count() > MAX_TEXT;
        let texts_long = long(&self.title)
            || self.buttons.iter().any(|b| long(&b.label))
            || self.body.iter().any(|item| match item {
                ModalItem::Text(t) | ModalItem::Muted(t) | ModalItem::Alert(t) => long(t),
                ModalItem::Field { label, .. } => long(label),
                ModalItem::Image { url, .. } => long(url),
            });
        if texts_long {
            return Err(ModalError::TooLong);
        }
        let side = |n: u32| (1..=MAX_IMAGE_SIDE).contains(&n);
        let bad_image = self.body.iter().any(|item| match item {
            ModalItem::Image { url, width, height } => {
                !url.starts_with("https://")
                    || url.len() <= "https://".len()
                    || !side(*width)
                    || !side(*height)
            }
            _ => false,
        });
        if bad_image {
            return Err(ModalError::BadImage);
        }
        let mut fields = std::collections::HashSet::new();
        for item in &self.body {
            if let ModalItem::Field { id, .. } = item
                && !fields.insert(id.as_str())
            {
                return Err(ModalError::Duplicate(id.clone()));
            }
        }
        let mut buttons = std::collections::HashSet::new();
        for button in &self.buttons {
            if !buttons.insert(button.id.as_str()) {
                return Err(ModalError::Duplicate(button.id.clone()));
            }
        }
        Ok(())
    }
}

/// How a modal was closed, as [`UiEvent::ModalClosed`](crate::UiEvent::ModalClosed) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseReason {
    /// The user pressed Escape.
    Escape,
    /// The user clicked outside the modal.
    Outside,
    /// The user clicked one of its buttons (after its `ModalAction`).
    Button,
    /// Another modal with the same id replaced it.
    Replaced,
}

impl CloseReason {
    pub const ALL: [CloseReason; 4] = [
        CloseReason::Escape,
        CloseReason::Outside,
        CloseReason::Button,
        CloseReason::Replaced,
    ];

    /// The stable name in an event's payload.
    pub fn name(self) -> &'static str {
        match self {
            CloseReason::Escape => "escape",
            CloseReason::Outside => "outside",
            CloseReason::Button => "button",
            CloseReason::Replaced => "replaced",
        }
    }

    pub fn from_name(name: &str) -> Option<CloseReason> {
        CloseReason::ALL.into_iter().find(|r| r.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_built_modal_passes_its_check() {
        let modal = Modal::new("raw", "Raw message")
            .text("hello")
            .field("note", "Note")
            .button(ModalButton::new("copy", "Copy").keep_open())
            .button(ModalButton::new("close", "Close").tone(ButtonTone::Primary));
        assert_eq!(modal.check(), Ok(()));
        assert!(modal.buttons[0].keep_open && !modal.buttons[1].keep_open);
    }

    #[test]
    fn a_modal_that_is_empty_of_id_too_big_or_duplicated_is_refused() {
        assert_eq!(Modal::new("", "t").check(), Err(ModalError::NoId));
        let mut many = Modal::new("a", "t");
        for i in 0..=MAX_PARTS {
            many = many.text(i.to_string());
        }
        assert_eq!(many.check(), Err(ModalError::TooMany));
        let long = Modal::new("a", "x".repeat(MAX_TEXT + 1));
        assert_eq!(long.check(), Err(ModalError::TooLong));
        let fields = Modal::new("a", "t").field("f", "1").field("f", "2");
        assert_eq!(fields.check(), Err(ModalError::Duplicate("f".into())));
        let buttons = Modal::new("a", "t")
            .button(ModalButton::new("b", "1"))
            .button(ModalButton::new("b", "2"));
        assert_eq!(buttons.check(), Err(ModalError::Duplicate("b".into())));
    }

    #[test]
    fn close_reasons_keep_their_names() {
        for reason in CloseReason::ALL {
            assert_eq!(CloseReason::from_name(reason.name()), Some(reason));
        }
        assert_eq!(CloseReason::from_name("timeout"), None);
    }

    #[test]
    fn an_image_must_be_https_and_of_a_bounded_size() {
        let ok = Modal::new("m", "t").image("https://cdn.discordapp.com/a.png", 64, 64);
        assert_eq!(ok.check(), Ok(()));
        for (url, w, h) in [
            ("http://cdn.discordapp.com/a.png", 64, 64),
            ("https://", 64, 64),
            ("https://cdn.discordapp.com/a.png", 0, 64),
            ("https://cdn.discordapp.com/a.png", 64, MAX_IMAGE_SIDE + 1),
        ] {
            let bad = Modal::new("m", "t").image(url, w, h);
            assert_eq!(bad.check(), Err(ModalError::BadImage), "{url} {w}x{h}");
        }
    }
}
