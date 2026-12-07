//! Keeping a relay-only attachment from JS (`attachment.keep`, specification §8.5).

use std::rc::Rc;

use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::attachment::Keep;
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};

use super::client::{ZaunClient, id, rejected};
use super::convert::plain;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Keeps a relay-only attachment (its id) of a message in `channel` on the host for good
    /// (`KEEP_FILES`), and resolves with the attachment as the host has it now (`relay` while
    /// the host fetches it). Everyone who reads the channel then hears an `update` of type
    /// `attachment.updated` with it `stored` and without `expires_at`; or this member alone,
    /// with it still `relay` and a `failure`, when keeping it failed.
    #[wasm_bindgen(js_name = keepAttachment, unchecked_return_type = "Promise<any>")]
    pub fn keep_attachment(
        &self,
        community: &str,
        channel: &str,
        attachment: &str,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community").and_then(|c| {
            Ok((
                c,
                id::<ChannelId>(channel, "channel")?,
                id::<AttachmentId>(attachment, "attachment")?,
            ))
        });
        let (c, ch, a) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let body = Keep { attachment_id: a };
            let kept = shared.command(c, Some(ch), body).await?;
            Ok(plain(&kept))
        })
    }
}
