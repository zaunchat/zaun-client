//! Uploading a custom emoji or sticker from JS (specification §8.16): the image is prepared,
//! then its pieces and the `expression.create` are all sent before any answer is awaited.

use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure};
use super::shared::Shared;
use crate::expressions::prepare;

fn community_id(text: &str) -> Result<CommunityId, JsValue> {
    CommunityId::from_b64(text).map_err(|_| failure("bad_argument", "community is not a valid id"))
}

/// Sends the image's pieces and `create` together and resolves with the expression.
fn upload_and_create(
    shared: &Rc<Shared>,
    c: CommunityId,
    bytes: &[u8],
    sha3: &str,
    create: Value,
) -> js_sys::Promise {
    let all = js_sys::Array::new();
    for (i, piece) in bytes.chunks(UPLOAD_CHUNK_MAX).enumerate() {
        let body = json!({"sha3_256": sha3, "size": bytes.len(), "offset": i * UPLOAD_CHUNK_MAX,
            "data": zaun_community_protocol::b64::encode(piece)});
        all.push(&super::client::named(
            shared,
            c,
            None,
            "expression.upload",
            body,
        ));
    }
    let created = super::client::named(shared, c, None, "expression.create", create);
    all.push(&created);
    wasm_bindgen_futures::future_to_promise(async move {
        wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&all)).await?;
        wasm_bindgen_futures::JsFuture::from(created).await
    })
}

impl ZaunClient {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create(
        &self,
        community: &str,
        kind: ExpressionKind,
        name: &str,
        description: Option<String>,
        tag: Option<String>,
        bytes: &[u8],
        mime: &str,
    ) -> js_sys::Promise {
        let made = community_id(community).and_then(|c| {
            let p = prepare(kind, bytes, mime).map_err(|e| error(&e))?;
            Ok((c, p))
        });
        let (c, p) = match made {
            Ok(m) => m,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let sha3 = zaun_community_protocol::b64::encode(&p.sha3_256);
        let mut create = json!({"kind": kind, "name": name, "sha3_256": sha3, "mime": p.mime});
        if let Some(d) = description {
            create["description"] = d.into();
        }
        if let Some(t) = tag {
            create["tag"] = t.into();
        }
        upload_and_create(&self.shared, c, &p.bytes, &sha3, create)
    }
}
