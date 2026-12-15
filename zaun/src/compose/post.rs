//! Posting with embeds and files: check everything that can be checked here, upload each
//! file and picture once, then send one `message.send`.

use serde_json::{Value, json};
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Embed;
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};
use zaun_community_protocol::limits::ATTACHMENTS_PER_MESSAGE;

use super::embed::{EmbedBuilder, Picture};
use super::options::MessageOptions;
use crate::client::Client;
use crate::embed;
use crate::error::{Error, Result};
use crate::files;

/// What a post will upload, once checked: each file and picture once, the message's files
/// first, in the order the message names them.
#[derive(Debug)]
pub(crate) struct Plan<'a> {
    pub(crate) sources: Vec<&'a Picture>,
    pub(crate) shapes: Vec<Embed>,
}

/// The name a picture is uploaded under, `None` for one already uploaded.
fn upload_name(p: &Picture) -> Option<String> {
    match p {
        Picture::File(path) => Some(
            path.file_name()
                .and_then(|n| n.to_str())
                .map_or_else(|| "attachment".to_owned(), files::safe_name),
        ),
        Picture::Bytes { name, .. } => Some(files::safe_name(name)),
        Picture::Attachment(_) => None,
    }
}

/// Checks a post before anything leaves: its embeds by the protocol's rules, each picture to
/// upload by its type (the host shows PNG, JPEG, GIF and WebP, not SVG), and the number of
/// files and pictures together.
///
/// # Errors
/// [`Error::Protocol`] naming what is wrong.
pub(crate) fn plan(o: &MessageOptions) -> Result<Plan<'_>> {
    let shapes: Vec<Embed> = o.embeds.iter().map(EmbedBuilder::shape).collect();
    embed::check(&shapes, None)?;
    for (slot, p) in o.embeds.iter().flat_map(EmbedBuilder::pictures) {
        if let Some(name) = upload_name(p)
            && !embed::is_picture(files::guess_mime(&name))
        {
            return Err(Error::Protocol(format!(
                "{}: {name:?} is not a PNG, JPEG, GIF or WebP picture",
                slot.field()
            )));
        }
    }
    let mut sources: Vec<&Picture> = Vec::new();
    let pictures = o.embeds.iter().flat_map(|e| e.pictures().map(|(_, p)| p));
    for p in o.files.iter().chain(pictures) {
        if !sources.contains(&p) {
            sources.push(p);
        }
    }
    if sources.len() > ATTACHMENTS_PER_MESSAGE {
        return Err(Error::Protocol(format!(
            "attachments: at most {ATTACHMENTS_PER_MESSAGE} files and pictures in all"
        )));
    }
    Ok(Plan { sources, shapes })
}

/// Whether the community takes the post's embeds (a host that keeps them) and stickers (its
/// own, at most three, none twice).
fn allowed(
    community: Option<&crate::cache::CommunityData>,
    plan: &Plan<'_>,
    o: &MessageOptions,
) -> Result<()> {
    embed::allowed(community, &plan.shapes)?;
    if o.stickers.is_empty() {
        return Ok(());
    }
    community
        .ok_or(Error::UnknownCommunity)?
        .check_stickers(&o.stickers)
}

/// The embeds with their pictures' ids: `ids[i]` is `sources[i]`'s.
fn resolve(
    embeds: &[EmbedBuilder],
    sources: &[&Picture],
    ids: &[AttachmentId],
) -> Result<Vec<Embed>> {
    let id_of = |p: &Picture| {
        let i = sources.iter().position(|s| *s == p)?;
        ids.get(i).copied()
    };
    embeds
        .iter()
        .map(|e| {
            e.resolve(id_of)
                .ok_or_else(|| Error::Protocol("embeds: a picture was not uploaded".into()))
        })
        .collect()
}

/// The `message.send` body of `o` with its embeds and attachment ids as uploaded.
fn body_of(o: &MessageOptions, embeds: &[Embed], ids: &[AttachmentId]) -> Result<Value> {
    let mut body = json!({ "content": o.content });
    if !embeds.is_empty() {
        body["embeds"] = json_of(embeds)?;
    }
    if !ids.is_empty() {
        body["attachments"] = ids.iter().map(AttachmentId::to_b64).collect();
    }
    if let Some(to) = o.reply_to {
        body["reply_to"] = to.to_b64().into();
    }
    if !o.stickers.is_empty() {
        body["sticker_ids"] = o.stickers.iter().map(|s| s.to_b64()).collect();
    }
    if let Some(m) = &o.mentions {
        body["mentions"] =
            serde_json::to_value(m).map_err(|e| Error::Protocol(format!("mentions: {e}")))?;
    }
    Ok(body)
}

pub(super) fn json_of(embeds: &[Embed]) -> Result<Value> {
    serde_json::to_value(embeds).map_err(|e| Error::Protocol(format!("embeds: {e}")))
}

impl Client {
    /// Posts `o` in `channel`: checks it, uploads its files and pictures, and sends it.
    /// Answers the host's receipt and the embeds as sent.
    ///
    /// # Errors
    /// A broken embed or too many files ([`Error::Protocol`]), a host without embeds
    /// ([`Error::Unsupported`]), a failed upload, or the host refused.
    pub(crate) fn post(
        &self,
        community: CommunityId,
        channel: ChannelId,
        o: &MessageOptions,
    ) -> Result<(message::Sent, Vec<Embed>)> {
        let plan = plan(o)?;
        self.with_cache(|cache| allowed(cache.get(&community), &plan, o))?;
        if self.is_encrypted(community, channel) {
            // Files of encrypted channels are not supported yet: they would need sealing
            // before upload (ADR-0023).
            if !plan.sources.is_empty() {
                return Err(Error::Unsupported("files in encrypted channels"));
            }
            let embeds = resolve(&o.embeds, &[], &[])?;
            let body = body_of(o, &embeds, &[])?;
            let sent = self.send_sealed::<message::Send>(community, channel, body)?;
            return Ok((sent, embeds));
        }
        let mut ids = Vec::with_capacity(plan.sources.len());
        for source in &plan.sources {
            let options = o.upload_options(source);
            ids.push(match source {
                Picture::File(path) => self.upload(community, channel, path, &options)?,
                Picture::Bytes { name, data } => {
                    self.upload_bytes(community, channel, (name, data), &options)?
                }
                Picture::Attachment(id) => *id,
            });
        }
        let embeds = resolve(&o.embeds, &plan.sources, &ids)?;
        let body = body_of(o, &embeds, &ids)?;
        let sent = self.command_json::<message::Send>(community, Some(channel), body)?;
        Ok((sent, embeds))
    }

    /// Posts `o` and returns at once; the outcome comes as an event for `post.pending`. A
    /// post that uploads nothing goes to the driver like any command, in order with this
    /// client's others; one with files or pictures uploads them first, on its own thread.
    ///
    /// # Errors
    /// A broken embed or too many files, a host without embeds, or the client stopped.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn post_pending(
        &self,
        community: CommunityId,
        channel: ChannelId,
        o: MessageOptions,
        mut post: crate::driver::PendingPost,
    ) -> Result<()> {
        let plan = plan(&o)?;
        self.with_cache(|cache| allowed(cache.get(&community), &plan, &o))?;
        if plan.sources.is_empty() {
            let embeds = resolve(&o.embeds, &[], &[])?;
            let body: message::Send = serde_json::from_value(body_of(&o, &embeds, &[])?)
                .map_err(|e| Error::Protocol(format!("message.send: {e}")))?;
            post.embeds = embeds;
            // Stored by the driver before it leaves, with its own request id: it survives a
            // lost connection and a restart, and is never posted twice (the outbox).
            let prepared = zaun_community_protocol::client::Prepared::new(
                &body,
                Some(community),
                Some(channel),
            )
            .map_err(|e| Error::Protocol(e.to_string()))?;
            return self.tell(crate::driver::Request::Post {
                prepared: Box::new(prepared),
                post,
                created: self.now_ms(),
            });
        }
        let client = self.clone();
        std::thread::Builder::new()
            .name("zaun-post".into())
            .spawn(move || {
                let event = match client.post(community, channel, &o) {
                    Ok((sent, embeds)) => crate::event::Event::Sent {
                        pending: post.pending,
                        message: crate::event::Message {
                            community,
                            channel,
                            sequence: sent.sequence,
                            id: sent.message_id,
                            author: post.author,
                            content: post.content,
                            embeds,
                            components: Vec::new(),
                            flags: 0,
                            interaction: None,
                            reply_to: post.reply_to,
                            mentions: post.mentions,
                            attachments: Vec::new(),
                            stickers: post.stickers,
                            kind: zaun_community_protocol::command::object::MessageKind::Default,
                            reference: None,
                            timestamp: sent.timestamp,
                            // DM: whether the post went to a direct message.
                            is_dm: client
                                .read(&community, |c| c.dms.contains_key(&channel))
                                .unwrap_or(false),
                        },
                    },
                    Err(e) => crate::event::Event::SendFailed {
                        pending: post.pending,
                        community,
                        channel,
                        error: e.to_string(),
                    },
                };
                let _ = client.tell(crate::driver::Request::Emit(event));
            })
            .map(drop)
            .map_err(|e| Error::Protocol(format!("thread: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: AttachmentId = AttachmentId::from_bytes([9; 16]);

    #[test]
    fn a_file_that_is_also_a_picture_is_uploaded_once() {
        let o = MessageOptions::new()
            .file("cat.png")
            .file("notes.pdf")
            .embed(
                EmbedBuilder::new()
                    .title("t")
                    .image(Picture::file("cat.png"))
                    .thumbnail(Picture::bytes("t.webp", vec![1]))
                    .footer("f", Some(Picture::file("cat.png"))),
            )
            .embed(EmbedBuilder::new().title("u").image(A));
        let plan = plan(&o).unwrap();
        assert_eq!(
            plan.sources,
            [
                &Picture::file("cat.png"),
                &Picture::file("notes.pdf"),
                &Picture::bytes("t.webp", vec![1]),
                &Picture::attachment(A),
            ]
        );
        // An attachment already uploaded keeps its own id; the others get theirs on upload.
        let mut ids: Vec<AttachmentId> =
            (1..=3).map(|i| AttachmentId::from_bytes([i; 16])).collect();
        ids.push(A);
        let embeds = resolve(&o.embeds, &plan.sources, &ids).unwrap();
        assert_eq!(embeds[0].image, Some(ids[0]));
        assert_eq!(embeds[0].thumbnail, Some(ids[2]));
        assert_eq!(embeds[0].footer.as_ref().unwrap().icon, Some(ids[0]));
        assert_eq!(embeds[1].image, Some(A));
    }

    #[test]
    fn a_picture_must_be_an_image_that_loads_nothing_else() {
        for name in ["logo.svg", "notes.pdf", "noext"] {
            let o = MessageOptions::new()
                .embed(EmbedBuilder::new().title("t").image(Picture::file(name)));
            assert!(
                matches!(plan(&o), Err(Error::Protocol(e)) if e.contains("embeds.image")),
                "{name}"
            );
        }
        let ok = MessageOptions::new().embed(
            EmbedBuilder::new()
                .author("a", None, Some(Picture::bytes("a.JPG", vec![1])))
                .image(Picture::file("dir/cat.gif")),
        );
        assert!(plan(&ok).is_ok());
        // Any file may be attached; only pictures are held to images.
        assert!(plan(&MessageOptions::new().content("x").file("notes.pdf")).is_ok());
    }

    #[test]
    fn eleven_files_and_pictures_are_too_many() {
        let o = (0..10).fold(MessageOptions::new(), |o, i| o.file(format!("{i}.txt")));
        assert!(plan(&o).is_ok());
        let over = o.embed(EmbedBuilder::new().title("t").image(Picture::file("x.png")));
        assert!(matches!(plan(&over), Err(Error::Protocol(_))));
    }

    #[test]
    fn a_broken_embed_stops_the_post_before_any_upload() {
        let o = MessageOptions::new().file("big.bin").embed(
            EmbedBuilder::new()
                .url("https://x.org")
                .image(Picture::file("a.png")),
        );
        assert!(matches!(plan(&o), Err(Error::Protocol(e)) if e.contains("embeds")));
        let eleven = (0..11).fold(MessageOptions::new(), |o, i| {
            o.embed(EmbedBuilder::new().title(i.to_string()))
        });
        assert!(plan(&eleven).is_err());
    }
}
