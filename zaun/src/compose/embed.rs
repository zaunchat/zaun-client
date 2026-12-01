//! `EmbedBuilder`: a rich embed in the style of discord.js's, whose pictures are files to
//! attach (discord.js's `attachment://`) or attachments the message already has.

use std::path::{Path, PathBuf};

use zaun_community_protocol::command::object::{Embed, EmbedAuthor, EmbedField, EmbedFooter};
use zaun_community_protocol::ids::AttachmentId;

use crate::error::Result;

/// Stands in for a picture not uploaded yet, so its embed can be checked before the upload.
const PLACEHOLDER: AttachmentId = AttachmentId::from_bytes([0; 16]);

/// Where an embed's picture (or a message's file) comes from. Pictures are never remote
/// URLs: a file is uploaded as one of the message's attachments, so no reader's client ever
/// fetches anything from a third party.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// A local file, uploaded under its own name.
    File(PathBuf),
    /// Bytes, uploaded under `name` (whose extension gives the media type).
    Bytes {
        /// The file name.
        name: String,
        /// The contents.
        data: Vec<u8>,
    },
    /// An attachment this member uploaded (and has not posted yet) or, for an edit, one the
    /// message already has.
    Attachment(AttachmentId),
}

impl Picture {
    /// The file at `path`.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    /// `data`, uploaded as a file named `name`.
    pub fn bytes(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self::Bytes {
            name: name.into(),
            data: data.into(),
        }
    }

    /// The attachment `id`.
    #[must_use]
    pub const fn attachment(id: AttachmentId) -> Self {
        Self::Attachment(id)
    }

    /// The attachment's id when this is one already, `None` when it must be uploaded.
    pub(crate) const fn id(&self) -> Option<AttachmentId> {
        match self {
            Self::Attachment(id) => Some(*id),
            Self::File(_) | Self::Bytes { .. } => None,
        }
    }
}

impl From<PathBuf> for Picture {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl From<&Path> for Picture {
    fn from(path: &Path) -> Self {
        Self::File(path.to_owned())
    }
}

impl From<AttachmentId> for Picture {
    fn from(id: AttachmentId) -> Self {
        Self::Attachment(id)
    }
}

impl From<&crate::Attachment> for Picture {
    fn from(a: &crate::Attachment) -> Self {
        Self::Attachment(a.id())
    }
}

/// Which picture of an embed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Image,
    Thumbnail,
    AuthorIcon,
    FooterIcon,
}

impl Slot {
    /// The field the protocol names it by.
    pub(crate) const fn field(self) -> &'static str {
        match self {
            Self::Image => "embeds.image",
            Self::Thumbnail => "embeds.thumbnail",
            Self::AuthorIcon => "embeds.author.icon",
            Self::FooterIcon => "embeds.footer.icon",
        }
    }
}

/// A rich embed, built with chained setters and sent with
/// [`MessageOptions::embed`](crate::MessageOptions::embed):
///
/// ```no_run
/// # fn f(channel: &zaun_client::Channel) -> zaun_client::Result<()> {
/// use zaun_client::{EmbedBuilder, MessageOptions, Picture};
///
/// let embed = EmbedBuilder::new()
///     .title("Release 1.2")
///     .url("https://example.com/releases/1.2")
///     .description("What changed")
///     .color(0x5865F2)
///     .author("Release bot", None, Some(Picture::file("bot.png")))
///     .field("Fixes", "12", true)
///     .field("Features", "3", true)
///     .image(Picture::file("screenshot.png"))
///     .footer("zaun", None);
/// channel.send(MessageOptions::new().embed(embed))?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedBuilder {
    /// Everything but the pictures still to upload.
    embed: Embed,
    /// Pictures by slot; a slot left empty keeps `embed`'s own id.
    pictures: Vec<(Slot, Picture)>,
}

impl EmbedBuilder {
    /// An empty embed. One needs a title, a description, an author, a footer, a picture or a
    /// field to be sent.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The title (1–256 characters).
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.embed.title = Some(title.into());
        self
    }

    /// The text (1–4 096 characters).
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.embed.description = Some(description.into());
        self
    }

    /// The title's link: `https://` only. A reader opens it by choice; nothing loads it.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.embed.url = Some(url.into());
        self
    }

    /// The colour of its edge, `0xRRGGBB`.
    #[must_use]
    pub const fn color(mut self, color: u32) -> Self {
        self.embed.color = Some(color);
        self
    }

    /// A time it shows, ms since the Unix epoch.
    #[must_use]
    pub const fn timestamp(mut self, ms: u64) -> Self {
        self.embed.timestamp = Some(ms);
        self
    }

    /// The author line: a name (1–256 characters), a link (`https://`) and a small picture.
    #[must_use]
    pub fn author(
        mut self,
        name: impl Into<String>,
        url: Option<&str>,
        icon: Option<Picture>,
    ) -> Self {
        self.embed.author = Some(EmbedAuthor {
            name: name.into(),
            url: url.map(str::to_owned),
            icon: None,
        });
        self.set(Slot::AuthorIcon, icon);
        self
    }

    /// The footer line: a text (1–2 048 characters) and a small picture.
    #[must_use]
    pub fn footer(mut self, text: impl Into<String>, icon: Option<Picture>) -> Self {
        self.embed.footer = Some(EmbedFooter {
            text: text.into(),
            icon: None,
        });
        self.set(Slot::FooterIcon, icon);
        self
    }

    /// The large picture.
    #[must_use]
    pub fn image(mut self, picture: impl Into<Picture>) -> Self {
        self.set(Slot::Image, Some(picture.into()));
        self
    }

    /// The small picture in the corner.
    #[must_use]
    pub fn thumbnail(mut self, picture: impl Into<Picture>) -> Self {
        self.set(Slot::Thumbnail, Some(picture.into()));
        self
    }

    /// Adds a field (name 1–256, value 1–1 024 characters; up to 25), shown beside the
    /// neighbouring inline fields when `inline`.
    #[must_use]
    pub fn field(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
        inline: bool,
    ) -> Self {
        self.embed.fields.push(EmbedField {
            name: name.into(),
            value: value.into(),
            inline,
        });
        self
    }

    /// The embed as the protocol has it, when no picture is left to upload.
    #[must_use]
    pub fn to_embed(&self) -> Option<Embed> {
        self.resolve(|p| p.id())
    }

    /// Checks the embed against the protocol's rules (lengths, links, 25 fields, not empty),
    /// as sending it would, without uploading anything.
    ///
    /// # Errors
    /// [`Error::Protocol`](crate::Error::Protocol) naming the field and the rule.
    pub fn check(&self) -> Result<()> {
        crate::embed::check(&[self.shape()], None)
    }

    /// The pictures named, with their slots.
    pub(crate) fn pictures(&self) -> impl Iterator<Item = (Slot, &Picture)> {
        self.pictures.iter().map(|(s, p)| (*s, p))
    }

    /// The embed with each picture's id from `id`; `None` when one has none.
    pub(crate) fn resolve(&self, id: impl Fn(&Picture) -> Option<AttachmentId>) -> Option<Embed> {
        let mut e = self.embed.clone();
        for (slot, picture) in &self.pictures {
            let id = Some(id(picture)?);
            match slot {
                Slot::Image => e.image = id,
                Slot::Thumbnail => e.thumbnail = id,
                Slot::AuthorIcon => {
                    if let Some(a) = e.author.as_mut() {
                        a.icon = id;
                    }
                }
                Slot::FooterIcon => {
                    if let Some(f) = e.footer.as_mut() {
                        f.icon = id;
                    }
                }
            }
        }
        Some(e)
    }

    /// The embed with a stand-in for every picture still to upload, to check its shape.
    pub(crate) fn shape(&self) -> Embed {
        self.resolve(|p| Some(p.id().unwrap_or(PLACEHOLDER)))
            .unwrap_or_else(|| self.embed.clone())
    }

    fn set(&mut self, slot: Slot, picture: Option<Picture>) {
        self.pictures.retain(|(s, _)| *s != slot);
        match picture {
            Some(p) => self.pictures.push((slot, p)),
            None => match slot {
                Slot::Image => self.embed.image = None,
                Slot::Thumbnail => self.embed.thumbnail = None,
                // `author` and `footer` were just written without an icon.
                Slot::AuthorIcon | Slot::FooterIcon => {}
            },
        }
    }
}

impl From<Embed> for EmbedBuilder {
    /// An embed as received ([`Message::embeds`](crate::Message::embeds)), to send again or
    /// change: its pictures stay the attachments it names.
    fn from(embed: Embed) -> Self {
        Self {
            embed,
            pictures: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: AttachmentId = AttachmentId::from_bytes([9; 16]);

    #[test]
    fn the_setters_fill_the_protocols_embed() {
        let e = EmbedBuilder::new()
            .title("T")
            .description("D")
            .url("https://example.com")
            .color(0x00ff00)
            .timestamp(1_700_000_000_000)
            .author(
                "A",
                Some("https://example.com/a"),
                Some(Picture::attachment(A)),
            )
            .footer("F", None)
            .thumbnail(A)
            .field("n1", "v1", true)
            .field("n2", "v2", false)
            .to_embed()
            .unwrap();
        assert_eq!(e.title.as_deref(), Some("T"));
        assert_eq!(e.description.as_deref(), Some("D"));
        assert_eq!(e.url.as_deref(), Some("https://example.com"));
        assert_eq!(
            (e.color, e.timestamp),
            (Some(0x00ff00), Some(1_700_000_000_000))
        );
        let author = e.author.unwrap();
        assert_eq!((author.name.as_str(), author.icon), ("A", Some(A)));
        assert_eq!(author.url.as_deref(), Some("https://example.com/a"));
        assert_eq!(e.footer.unwrap().icon, None);
        assert_eq!((e.image, e.thumbnail), (None, Some(A)));
        assert_eq!(e.fields.len(), 2);
        assert!(e.fields[0].inline && !e.fields[1].inline);
    }

    #[test]
    fn a_picture_still_to_upload_leaves_no_embed_until_it_has_an_id() {
        let b = EmbedBuilder::new()
            .title("t")
            .image(Picture::file("cat.png"))
            .footer("f", Some(Picture::bytes("icon.png", vec![1, 2, 3])));
        assert_eq!(b.to_embed(), None);
        assert_eq!(b.pictures().count(), 2);
        // The shape stands a placeholder in for each, so the rules can be checked now.
        let shape = b.shape();
        assert_eq!(shape.image, Some(PLACEHOLDER));
        assert_eq!(shape.footer.unwrap().icon, Some(PLACEHOLDER));
        assert!(b.check().is_ok());
        let done = b.resolve(|_| Some(A)).unwrap();
        assert_eq!((done.image, done.footer.unwrap().icon), (Some(A), Some(A)));
    }

    #[test]
    fn setting_a_picture_again_replaces_it() {
        let b = EmbedBuilder::new()
            .title("t")
            .image(Picture::file("a.png"))
            .image(A);
        assert_eq!(b.pictures().count(), 1);
        assert_eq!(b.to_embed().unwrap().image, Some(A));
    }

    #[test]
    fn a_broken_embed_is_refused_before_anything_is_sent() {
        assert!(EmbedBuilder::new().check().is_err(), "it shows nothing");
        assert!(
            EmbedBuilder::new().color(1).check().is_err(),
            "a colour alone is nothing"
        );
        assert!(
            EmbedBuilder::new()
                .title("t")
                .url("http://x.org")
                .check()
                .is_err()
        );
        assert!(
            EmbedBuilder::new()
                .description("d")
                .url("https://x.org")
                .check()
                .is_err()
        );
        assert!(
            EmbedBuilder::new()
                .title("t")
                .color(0x100_0000)
                .check()
                .is_err()
        );
        assert!(EmbedBuilder::new().title("x".repeat(257)).check().is_err());
        let many = (0..26).fold(EmbedBuilder::new(), |b, i| {
            b.field(i.to_string(), "v", false)
        });
        assert!(many.check().is_err());
        assert!(EmbedBuilder::new().field("n", "", false).check().is_err());
        assert!(
            EmbedBuilder::new()
                .image(Picture::file("a.png"))
                .check()
                .is_ok()
        );
    }

    #[test]
    fn a_received_embed_builds_back_unchanged() {
        let e = EmbedBuilder::new().title("t").image(A).to_embed().unwrap();
        let again = EmbedBuilder::from(e.clone()).description("more");
        let out = again.to_embed().unwrap();
        assert_eq!(out.image, Some(A));
        assert_eq!(out.description.as_deref(), Some("more"));
        assert_eq!(EmbedBuilder::from(e.clone()).to_embed(), Some(e));
    }
}
