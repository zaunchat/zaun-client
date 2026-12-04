//! Components V2 layout (types 9–14, 17). Pictures and files are attachments of the same
//! message, never URLs.
#![allow(
    clippy::new_ret_no_self,
    reason = "unit builders named as in the zaun-bot SDK; each `new` is the component itself"
)]

use zaun_community_protocol::command::object::{
    Component, Container as Box_, FileComponent, MediaGallery as Gallery, MediaItem,
    Section as Sec, Separator as Sep, TextDisplay as Text, Thumbnail as Thumb,
};
use zaun_community_protocol::ids::AttachmentId;

use super::{ActionRow, Button};

/// Markdown text (type 10).
#[derive(Debug, Clone, Copy)]
pub struct TextDisplay;

impl TextDisplay {
    /// The component.
    #[must_use]
    pub fn new(content: impl Into<String>) -> Component {
        Component::TextDisplay(Text {
            id: None,
            content: content.into(),
        })
    }
}

/// A picture beside a section (type 11).
#[derive(Debug, Clone, Copy)]
pub struct Thumbnail;

impl Thumbnail {
    /// The component; `media` is an image attachment of the message.
    #[must_use]
    pub const fn new(media: AttachmentId) -> Component {
        Component::Thumbnail(Thumb {
            id: None,
            media,
            description: None,
            spoiler: false,
        })
    }
}

/// Up to ten pictures (type 12).
#[derive(Debug, Clone, Copy)]
pub struct MediaGallery;

impl MediaGallery {
    /// The component.
    #[must_use]
    pub fn new(media: &[AttachmentId]) -> Component {
        let items = media
            .iter()
            .map(|m| MediaItem {
                media: *m,
                description: None,
                spoiler: false,
            })
            .collect();
        Component::MediaGallery(Gallery { id: None, items })
    }
}

/// One attached file (type 13).
#[derive(Debug, Clone, Copy)]
pub struct File;

impl File {
    /// The component.
    #[must_use]
    pub const fn new(file: AttachmentId) -> Component {
        Component::File(FileComponent {
            id: None,
            file,
            spoiler: false,
        })
    }
}

/// A line or a gap (type 14).
#[derive(Debug, Clone, Copy)]
pub struct Separator;

impl Separator {
    /// A divider line.
    #[must_use]
    pub const fn line() -> Component {
        Component::Separator(Sep {
            id: None,
            divider: None,
            spacing: None,
        })
    }
}

/// One to three texts with a button or thumbnail beside them (type 9).
#[derive(Debug, Clone, Copy)]
pub struct Section;

impl Section {
    /// Texts with a button.
    #[must_use]
    pub fn with_button(texts: &[&str], button: Button) -> Component {
        Self::with(texts, button.build())
    }

    /// Texts with `accessory` (a button or a [`Thumbnail`]).
    #[must_use]
    pub fn with(texts: &[&str], accessory: Component) -> Component {
        let components = texts.iter().map(|t| TextDisplay::new(*t)).collect();
        Component::Section(Sec {
            id: None,
            components,
            accessory: Box::new(accessory),
        })
    }
}

/// A box around other components (type 17).
#[derive(Debug, Clone, Default)]
pub struct Container {
    components: Vec<Component>,
    accent: Option<u32>,
}

impl Container {
    /// An empty container.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Its accent colour, `0xRRGGBB`.
    #[must_use]
    pub const fn accent(mut self, rgb: u32) -> Self {
        self.accent = Some(rgb);
        self
    }

    /// Adds markdown text.
    #[must_use]
    pub fn text(mut self, content: impl Into<String>) -> Self {
        self.components.push(TextDisplay::new(content));
        self
    }

    /// Adds any layout component (section, gallery, file, separator).
    #[must_use]
    pub fn push(mut self, component: Component) -> Self {
        self.components.push(component);
        self
    }

    /// Adds a row.
    #[must_use]
    pub fn row(mut self, row: ActionRow) -> Self {
        self.components.push(row.build());
        self
    }

    /// The component.
    #[must_use]
    pub fn build(self) -> Component {
        Component::Container(Box_ {
            id: None,
            components: self.components,
            accent_color: self.accent,
            spoiler: false,
        })
    }
}
