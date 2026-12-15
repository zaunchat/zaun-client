//! The outbox for JS: a post stored before it leaves and sent until the host has it, its
//! state, and a failed one retried or discarded (zaun's `send_pending`); and the sync counts.

use wasm_bindgen::prelude::*;
use zaun_community_protocol::client::Prepared;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::ids::{ChannelId, CommunityId, ExpressionId, MessageId};

use serde_json::Value;

use super::client::ZaunClient;
use super::convert::{failure, from_js, to_js};
use crate::driver::{PendingPost, Request};

#[wasm_bindgen(typescript_custom_section)]
const OUTBOX_TS: &str = r#"
/** A post on its way, or one that failed (`outbox()`): its text, the message it answers, who
 * it mentions (as asked) and its stickers. */
export interface OutboxEntry {
  pending: number;
  community: string;
  channel: string;
  content: string;
  reply_to: string | null;
  mentions: { everyone: boolean; members: string[]; roles: string[] };
  stickers: string[];
  created_at: number;
  state:
    | { state: "sending"; retry_at: number | null; error: string | null; hold?: RateHold | null }
    | { state: "failed"; error: string };
}
/** What `sendPending` posts: text, or `{ content?, reply_to?, mentions?, sticker_ids? }` with
 * ids as base64url. Files and embeds go through `sendMessageWith`. */
export type PendingPostBody =
  | string
  | {
      content?: string;
      reply_to?: string | null;
      mentions?: { everyone?: boolean; members?: string[]; roles?: string[] } | null;
      sticker_ids?: string[];
    };
"#;

fn ids(community: &str, channel: &str) -> Result<(CommunityId, ChannelId), JsValue> {
    let id = |s: &str| Value::String(s.to_owned());
    let c =
        serde_json::from_value(id(community)).map_err(|_| failure("bad_argument", "community"))?;
    let ch = serde_json::from_value(id(channel)).map_err(|_| failure("bad_argument", "channel"))?;
    Ok((c, ch))
}

/// `field` of `body` as `T`, or `T`'s default when absent or `null`.
fn field<T: serde::de::DeserializeOwned + Default>(body: &Value, name: &str) -> Result<T, JsValue> {
    match body.get(name) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| failure("bad_argument", format!("{name}: {e}"))),
    }
}

/// `sendPending`'s post as `message.send`: text, a reply, mentions and stickers. Files and
/// embeds are refused: the outbox keeps no bytes to upload, and embeds are bots' (`send`).
fn pending_body(post: &JsValue) -> Result<message::Send, JsValue> {
    if let Some(text) = post.as_string() {
        return Ok(text_body(text, None, None, Vec::new()));
    }
    let body = from_js(post);
    if !body.is_object() {
        return Err(failure(
            "bad_argument",
            "sendPending takes text or a post object",
        ));
    }
    for name in ["attachments", "embeds", "files"] {
        if body
            .get(name)
            .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()))
        {
            return Err(failure(
                "bad_argument",
                format!(
                    "{name}: the outbox carries text, a reply, mentions and stickers; send files and embeds with send"
                ),
            ));
        }
    }
    let content: String = field(&body, "content")?;
    let reply_to: Option<MessageId> = field(&body, "reply_to")?;
    let mentions: Option<Mentions> = field(&body, "mentions")?;
    let stickers: Vec<ExpressionId> = field(&body, "sticker_ids")?;
    Ok(text_body(content, reply_to, mentions, stickers))
}

fn text_body(
    content: String,
    reply_to: Option<MessageId>,
    mentions: Option<Mentions>,
    sticker_ids: Vec<ExpressionId>,
) -> message::Send {
    message::Send {
        components: Vec::new(),
        flags: None,
        content,
        reply_to,
        mentions,
        attachments: Vec::new(),
        embeds: Vec::new(),
        sticker_ids,
        sealed: None,
    }
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Posts through the outbox and returns its `pending` number at once: text, or
    /// `{ content, reply_to, mentions, sticker_ids }` (`PendingPostBody`). The post is stored
    /// before it leaves, waits while the community is not connected, survives a restart, and is
    /// sent with the same request id until the host answers. Its outcome is the `messageSent`
    /// or `messageSendFailed` event with that number. Files and embeds are refused: they go
    /// through `sendMessageWith`.
    ///
    /// # Errors
    /// Bad ids, a community this client is not in, files or embeds, stickers that are not
    /// this community's (at most 3, none twice), or a body the protocol refuses.
    #[wasm_bindgen(js_name = sendPending)]
    pub fn send_pending(
        &self,
        community: &str,
        channel: &str,
        #[wasm_bindgen(unchecked_param_type = "PendingPostBody")] post: &JsValue,
    ) -> Result<f64, JsValue> {
        let (c, ch) = ids(community, channel)?;
        let body = pending_body(post)?;
        let author = {
            let cache = self
                .shared
                .cache
                .lock()
                .map_err(|_| failure("closed", "the client is closed"))?;
            let data = cache
                .get(&c)
                .ok_or_else(|| failure("unknown_community", community))?;
            data.check_stickers(&body.sticker_ids)
                .map_err(|e| super::convert::error(&e))?;
            data.me
        };
        let prepared =
            Prepared::new(&body, Some(c), Some(ch)).map_err(|e| failure("protocol", e))?;
        let pending = crate::outbox::new_pending();
        let post = PendingPost {
            pending,
            channel: ch,
            author,
            content: body.content.clone(),
            embeds: Vec::new(),
            reply_to: body.reply_to,
            mentions: body.mentions.clone().unwrap_or_default(),
            stickers: body.sticker_ids.clone(),
        };
        let created = u64::try_from(super::shared::wall_ms()).unwrap_or(0);
        self.shared.tell_driver(Request::Post {
            prepared: Box::new(prepared),
            post,
            created,
        });
        #[allow(clippy::cast_precision_loss, reason = "pending numbers are below 2^53")]
        Ok(pending as f64)
    }

    /// The posts on their way and the failed ones, oldest first.
    #[wasm_bindgen(unchecked_return_type = "OutboxEntry[]")]
    pub fn outbox(&self) -> JsValue {
        let Ok(driver) = self.shared.driver.try_borrow() else {
            return to_js(&Value::Array(Vec::new()));
        };
        let entries = driver
            .as_ref()
            .map(|d| d.outbox_view.lock().map(|v| v.clone()).unwrap_or_default())
            .unwrap_or_default();
        to_js(&serde_json::to_value(entries).unwrap_or_default())
    }

    /// Sends failed post `pending` again, as a new post.
    #[wasm_bindgen(js_name = retryPost, unchecked_return_type = "Promise<void>")]
    pub fn retry_post(&self, pending: f64) -> js_sys::Promise {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pending number"
        )]
        let pending = pending as u64;
        let wait = self.shared.timeout_ms;
        self.shared.ask(
            |reply| Request::RetryPost { pending, reply },
            |()| Ok(JsValue::UNDEFINED),
            wait,
            "the outbox",
        )
    }

    /// Drops failed post `pending` from the outbox.
    #[wasm_bindgen(js_name = discardPost, unchecked_return_type = "Promise<void>")]
    pub fn discard_post(&self, pending: f64) -> js_sys::Promise {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pending number"
        )]
        let pending = pending as u64;
        let wait = self.shared.timeout_ms;
        self.shared.ask(
            |reply| Request::DiscardPost { pending, reply },
            |()| Ok(JsValue::UNDEFINED),
            wait,
            "the outbox",
        )
    }

    /// What this client sent and received on its community connections so far (SimpleX
    /// messages and frames out, frames in, and the sessions' resends, acks, catch-ups, gaps).
    #[wasm_bindgen(js_name = syncStats)]
    pub fn sync_stats(&self) -> JsValue {
        let Ok(driver) = self.shared.driver.try_borrow() else {
            return JsValue::NULL;
        };
        let Some(s) = driver.as_ref().map(|d| d.stats.snapshot()) else {
            return JsValue::NULL;
        };
        to_js(&serde_json::json!({
            "messages_out": s.messages_out,
            "frames_out": s.frames_out,
            "frames_in": s.frames_in,
            "resends": s.resends,
            "acks": s.acks,
            "resumes": s.resumes,
            "gaps": s.gaps,
        }))
    }
}
