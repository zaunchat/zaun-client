//! The outbox for JS: a post stored before it leaves and sent until the host has it, its
//! state, and a failed one retried or discarded (zaun's `send_pending`); and the sync counts.

use wasm_bindgen::prelude::*;
use zaun_community_protocol::client::Prepared;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::client::ZaunClient;
use super::convert::{failure, to_js};
use crate::driver::{PendingPost, Request};

#[wasm_bindgen(typescript_custom_section)]
const OUTBOX_TS: &str = r#"
/** A post on its way, or one that failed (`outbox()`). */
export interface OutboxEntry {
  pending: number;
  community: string;
  channel: string;
  content: string;
  created_at: number;
  state:
    | { state: "sending"; retry_at: number | null; error: string | null }
    | { state: "failed"; error: string };
}
"#;

fn ids(community: &str, channel: &str) -> Result<(CommunityId, ChannelId), JsValue> {
    let id = |s: &str| serde_json::Value::String(s.to_owned());
    let c =
        serde_json::from_value(id(community)).map_err(|_| failure("bad_argument", "community"))?;
    let ch = serde_json::from_value(id(channel)).map_err(|_| failure("bad_argument", "channel"))?;
    Ok((c, ch))
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Posts `content` through the outbox and returns its `pending` number at once: the post
    /// is stored before it leaves, waits while the community is not connected, survives a
    /// restart, and is sent with the same request id until the host answers. Its outcome is
    /// the `messageSent` or `messageSendFailed` event with that number.
    ///
    /// # Errors
    /// Bad ids, a community this client is not in, or a body the protocol refuses.
    #[wasm_bindgen(js_name = sendPending)]
    pub fn send_pending(
        &self,
        community: &str,
        channel: &str,
        content: &str,
    ) -> Result<f64, JsValue> {
        let (c, ch) = ids(community, channel)?;
        let author = (self.shared.cache.lock().ok())
            .and_then(|cache| cache.get(&c).map(|x| x.me))
            .ok_or_else(|| failure("unknown_community", community))?;
        let body = message::Send {
            components: Vec::new(),
            flags: None,
            content: content.to_owned(),
            reply_to: None,
            mentions: None,
            attachments: Vec::new(),
            embeds: Vec::new(),
            sticker_ids: Vec::new(),
        };
        let prepared =
            Prepared::new(&body, Some(c), Some(ch)).map_err(|e| failure("protocol", e))?;
        let pending = crate::outbox::new_pending();
        let post = PendingPost {
            pending,
            channel: ch,
            author,
            content: content.to_owned(),
            embeds: Vec::new(),
            reply_to: None,
            mentions: Mentions::default(),
            stickers: Vec::new(),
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
            return to_js(&serde_json::Value::Array(Vec::new()));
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
