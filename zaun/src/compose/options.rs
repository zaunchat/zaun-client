//! What a post or an edit says: discord.js's `MessageCreateOptions` and `MessageEditOptions`.

use std::path::PathBuf;

use zaun_community_protocol::ids::MessageId;

use super::embed::{EmbedBuilder, Picture};

/// A message to post: text, embeds, files and the message it answers. A plain `&str` is one
/// with text only, so `channel.send("hi")` still reads as it did.
///
/// ```no_run
/// # fn f(channel: &zaun_client::Channel) -> zaun_client::Result<()> {
/// use zaun_client::{EmbedBuilder, MessageOptions, Picture};
///
/// channel.send(
///     MessageOptions::new()
///         .content("Today's weather")
///         .embed(EmbedBuilder::new().title("Sunny").image(Picture::file("map.png")))
///         .file("forecast.pdf"),
/// )?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageOptions {
    pub(crate) content: String,
    pub(crate) embeds: Vec<EmbedBuilder>,
    pub(crate) files: Vec<Picture>,
    pub(crate) reply_to: Option<MessageId>,
    pub(crate) mentions: Option<zaun_community_protocol::command::object::Mentions>,
    /// Keep the files on the host for good (`KEEP_FILES`); relay-only when `false`.
    pub(crate) keep: bool,
    /// Media hints by file or picture; one named twice takes its first hints.
    pub(crate) hints: Vec<(
        Picture,
        zaun_community_protocol::command::object::MediaHints,
    )>,
    /// Stickers of the community (specification §8.16), at most 3.
    pub(crate) stickers: Vec<zaun_community_protocol::ids::ExpressionId>,
}

impl MessageOptions {
    /// An empty message; it needs text, an embed or a file.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The text (up to 4 000 characters; may be empty beside an embed or a file).
    #[must_use]
    pub fn content(mut self, content: impl Into<String>) -> Self {
        self.content = content.into();
        self
    }

    /// Adds one of the community's stickers (up to 3; specification §8.16). A message of
    /// stickers needs no text.
    #[must_use]
    pub fn sticker(mut self, sticker: zaun_community_protocol::ids::ExpressionId) -> Self {
        self.stickers.push(sticker);
        self
    }

    /// Adds an embed (up to 10). Its pictures are uploaded with the message's files.
    #[must_use]
    pub fn embed(mut self, embed: impl Into<EmbedBuilder>) -> Self {
        self.embeds.push(embed.into());
        self
    }

    /// Adds embeds.
    #[must_use]
    pub fn embeds(mut self, embeds: impl IntoIterator<Item = impl Into<EmbedBuilder>>) -> Self {
        self.embeds.extend(embeds.into_iter().map(Into::into));
        self
    }

    /// Attaches the file at `path` (with the embeds' pictures, up to 10 files in all). A file
    /// that is also an embed's picture is uploaded once.
    #[must_use]
    pub fn file(mut self, path: impl Into<PathBuf>) -> Self {
        self.files.push(Picture::File(path.into()));
        self
    }

    /// Attaches `data` as a file named `name`.
    #[must_use]
    pub fn file_bytes(mut self, name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        self.files.push(Picture::bytes(name, data));
        self
    }

    /// Posts it as an answer to `message`.
    #[must_use]
    pub const fn reply_to(mut self, message: MessageId) -> Self {
        self.reply_to = Some(message);
        self
    }
}

impl From<&str> for MessageOptions {
    fn from(content: &str) -> Self {
        Self::new().content(content)
    }
}

impl From<&String> for MessageOptions {
    fn from(content: &String) -> Self {
        Self::new().content(content.as_str())
    }
}

impl From<String> for MessageOptions {
    fn from(content: String) -> Self {
        Self::new().content(content)
    }
}

impl From<EmbedBuilder> for MessageOptions {
    fn from(embed: EmbedBuilder) -> Self {
        Self::new().embed(embed)
    }
}

/// An edit of one of this member's messages. A plain `&str` replaces the text and leaves the
/// embeds and mentions as they are.
///
/// An edit uploads nothing: an embed's pictures must be attachments the message already has
/// ([`Picture::Attachment`], or an [`Attachment`](crate::Attachment) of it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditMessage {
    pub(crate) content: Option<String>,
    pub(crate) embeds: Option<Vec<EmbedBuilder>>,
    /// `None` leaves the message's mentions as they are; `Some` replaces them all.
    pub(crate) mentions: Option<zaun_community_protocol::command::object::Mentions>,
    /// Whether the text sent (new, or kept) adds the mentions it shows.
    pub(crate) mentions_from_content: bool,
}

impl EditMessage {
    /// An edit that changes nothing yet: the text stays (a [`Message`](crate::Message) knows
    /// it; a [`PartialMessage`](crate::PartialMessage) needs [`content`](Self::content)), and
    /// so do the embeds.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The new text.
    #[must_use]
    pub fn content(mut self, content: impl Into<String>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// Replaces the embeds with these, starting with this one.
    #[must_use]
    pub fn embed(mut self, embed: impl Into<EmbedBuilder>) -> Self {
        self.embeds.get_or_insert_with(Vec::new).push(embed.into());
        self
    }

    /// Replaces the embeds with `embeds` (none removes them all).
    #[must_use]
    pub fn embeds(mut self, embeds: impl IntoIterator<Item = impl Into<EmbedBuilder>>) -> Self {
        self.embeds = Some(embeds.into_iter().map(Into::into).collect());
        self
    }

    /// Removes every embed.
    #[must_use]
    pub fn clear_embeds(mut self) -> Self {
        self.embeds = Some(Vec::new());
        self
    }
}

impl From<&str> for EditMessage {
    fn from(content: &str) -> Self {
        Self::new().content(content)
    }
}

impl From<&String> for EditMessage {
    fn from(content: &String) -> Self {
        Self::new().content(content.as_str())
    }
}

impl From<String> for EditMessage {
    fn from(content: String) -> Self {
        Self::new().content(content)
    }
}

impl From<EmbedBuilder> for EditMessage {
    fn from(embed: EmbedBuilder) -> Self {
        Self::new().embed(embed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_alone_is_a_message() {
        let o = MessageOptions::from("hi");
        assert_eq!(o.content, "hi");
        assert!(o.embeds.is_empty() && o.files.is_empty() && o.reply_to.is_none());
        assert_eq!(MessageOptions::from(String::from("hi")), o);
    }

    #[test]
    fn an_edit_of_the_text_alone_leaves_the_embeds_and_mentions() {
        let e = EditMessage::from("new");
        assert_eq!((e.content.as_deref(), e.embeds), (Some("new"), None));
        let cleared = EditMessage::new().clear_embeds();
        assert_eq!((cleared.content, cleared.embeds), (None, Some(Vec::new())));
        let one = EditMessage::from(EmbedBuilder::new().title("t"));
        assert_eq!(one.embeds.map(|e| e.len()), Some(1));
        assert_eq!((e.mentions, e.mentions_from_content), (None, false));
    }
}
