//! Uploads from JS (specification §8.5): relay-only by default (the bytes go to the XFTP servers from this module's file memory, the host gets the sender description), or kept (`keep: true`, the bytes sent to the host).

use std::rc::Rc;

use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::attachment::Upload;
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};

use super::client::{ZaunClient, id, rejected};
use super::convert::error;
use super::shared::{Shared, wall_ms};
use super::upload_options::{on_progress, upload_options};
use crate::driver::{Request, UploadProgress};

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Uploads `bytes` as an attachment named `name` (`mime` guessed from the name if not
    /// given) for a post in `channel`, and resolves with its id once the host has it; post it
    /// with `sendWithAttachments` before it expires. `options`: `keep` (keep it on the host
    /// for good, `KEEP_FILES`; by default it is relay-only, on the file servers until
    /// `relay_ttl_s` of the host's welcome), and media hints for readers' placeholders:
    /// `width` and `height` (pixels, together), `durationMs`, and `preview`, a ThumbHash of
    /// at most 64 bytes (a Uint8Array or base64url) that the application computes; and
    /// `onProgress(sent, total)`, called with the file's bytes gone out as it goes up.
    #[wasm_bindgen(unchecked_return_type = "Promise<string>")]
    pub fn upload(
        &self,
        community: &str,
        channel: &str,
        bytes: Vec<u8>,
        name: &str,
        mime: Option<String>,
        #[wasm_bindgen(unchecked_param_type = "UploadOptions | null | undefined")] options: JsValue,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        let (c, ch) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let (options, call) =
            match upload_options(&options).and_then(|o| Ok((o, on_progress(&options)?))) {
                Ok(o) => o,
                Err(e) => return rejected(&e),
            };
        let shared = Rc::clone(&self.shared);
        let name = crate::files::safe_name(name);
        wasm_bindgen_futures::future_to_promise(async move {
            let mime = mime.unwrap_or_else(|| crate::files::guess_mime(&name).to_owned());
            let size = bytes.len() as u64;
            let offer = (shared.cache.lock().ok())
                .and_then(|cache| cache.get(&c).and_then(|x| x.attachments.clone()));
            if let Some(offer) = offer {
                crate::files::check_upload(&shared.upload_servers, &offer, size, options.keeps())
                    .map_err(|e| error(&e))?;
            }
            let hash = zaun_community_protocol::crypto::content_hash(&bytes);
            let body = crate::upload::declared(&name, (size, hash), &mime, &options)
                .map_err(|e| error(&e))?;
            let progress = shared.watch_upload(call, size);
            let id = if options.keeps() {
                kept(&shared, (c, ch), body, bytes, progress).await?
            } else {
                relay(&shared, (c, ch), body, bytes, progress).await?
            };
            Ok(id.to_b64().into())
        })
    }
}

/// Puts the file on the file servers, released here, then hands the host its description; a
/// refused one is taken off the servers again.
async fn relay(
    shared: &Shared,
    (c, ch): (CommunityId, ChannelId),
    body: Upload,
    bytes: Vec<u8>,
    progress: Option<UploadProgress>,
) -> Result<AttachmentId, JsValue> {
    let name = crate::driver::relay_name().map_err(|e| error(&e))?;
    let memory = name.trim_start_matches(crate::wire::RELAY_PREFIX);
    let staged = shared.sx.files_put(memory, bytes)?;
    let wait = shared.transfer_timeout_ms;
    let deadline_ms = u64::try_from(wall_ms().saturating_add(wait)).unwrap_or(0);
    let plan = crate::files::chunk_plan(&body.mime);
    let made = shared
        .answer(
            |reply| Request::RelayUpload {
                name: name.clone(),
                staged,
                deadline_ms,
                plan,
                progress,
                reply,
            },
            wait,
            "the upload",
        )
        .await;
    let file = match made {
        Ok(f) => f,
        Err(e) => {
            shared.tell_driver(Request::ForgetRelay(name));
            return Err(e);
        }
    };
    let held = file.clone();
    let body = match crate::upload::described(body, file) {
        Ok(b) => b,
        Err(e) => {
            shared.tell_driver(Request::Reclaim(held));
            return Err(error(&e));
        }
    };
    match shared.command(c, Some(ch), body).await {
        Ok(uploading) => Ok(uploading.attachment_id),
        Err(e) => {
            // Only a refusal leaves it to nobody: without an answer, or with one that did not
            // decode, the host may hold it now.
            if refused(&e) {
                shared.tell_driver(Request::Reclaim(held));
            }
            Err(e)
        }
    }
}

/// Declares the file to the host, then sends it the bytes; resolves once it stored them.
async fn kept(
    shared: &Shared,
    (c, ch): (CommunityId, ChannelId),
    body: Upload,
    bytes: Vec<u8>,
    progress: Option<UploadProgress>,
) -> Result<AttachmentId, JsValue> {
    let uploading = shared.command(c, Some(ch), body).await?;
    let id = uploading.attachment_id;
    let staged = shared.sx.files_put(&id.to_b64(), bytes)?;
    let now = u64::try_from(wall_ms()).unwrap_or(0);
    let left = i64::try_from(uploading.expires_at.saturating_sub(now) + 30_000).unwrap_or(i64::MAX);
    let wait = left.min(shared.transfer_timeout_ms);
    let done = shared
        .answer(
            |reply| Request::Upload {
                community: c,
                id,
                staged,
                progress,
                reply,
            },
            wait,
            "the upload",
        )
        .await;
    if done.is_err() {
        shared.tell_driver(Request::Forget(id));
    }
    done
}

/// Whether the host refused (its failures name the `command`), or the community is unknown.
fn refused(e: &JsValue) -> bool {
    let field = |k: &str| js_sys::Reflect::get(e, &k.into()).ok();
    field("command").is_some_and(|c| c.is_string())
        || field("code").and_then(|c| c.as_string()).as_deref() == Some("unknown_community")
}
