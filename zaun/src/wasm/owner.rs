//! An owner's keys in JS (specification §4.6, §4.10): the recovery key's status, export,
//! forgetting and use, and approving an export bundle with the root key.

use wasm_bindgen::prelude::*;
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure, plain};
use super::shared::wall_ms;
use crate::driver::Request;
use crate::owner;
use crate::store::Store;

fn community(text: &str) -> Result<CommunityId, JsValue> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|_| failure("bad_argument", "community is not a valid id"))
}

fn now() -> u64 {
    u64::try_from(wall_ms()).unwrap_or(0)
}

fn store(client: &ZaunClient) -> Store {
    Store::new(client.shared.port.clone())
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// `{ held, exported_at }`: whether this store holds `community`'s recovery key, and when
    /// it was last exported (`null`: never, so ask the user to).
    #[wasm_bindgen(js_name = recoveryStatus, unchecked_return_type = "any")]
    pub fn recovery_status(&self, community_id: &str) -> Result<JsValue, JsValue> {
        let c = community(community_id)?;
        Ok(plain(&owner::status(&store(self), &c)))
    }

    /// The recovery key as text, for offline storage; records the export.
    #[wasm_bindgen(js_name = exportRecoveryKey)]
    pub fn export_recovery_key(&self, community_id: &str) -> Result<String, JsValue> {
        let c = community(community_id)?;
        owner::export(&store(self), &c, now())
            .map(|t| t.to_string())
            .map_err(|e| error(&e))
    }

    /// Deletes the recovery key from this store; refused unless exported, or `force`.
    #[wasm_bindgen(js_name = forgetRecoveryKey)]
    pub fn forget_recovery_key(&self, community_id: &str, force: bool) -> Result<(), JsValue> {
        let c = community(community_id)?;
        owner::forget(&store(self), &c, force).map_err(|e| error(&e))
    }

    /// Rotates the root key to the recovery key (the exported `text`, or the one held here)
    /// and publishes it; resolves with the new descriptor revision.
    #[wasm_bindgen(js_name = recoverRoot, unchecked_return_type = "Promise<number>")]
    pub fn recover_root(&self, community_id: &str, text: Option<String>) -> js_sys::Promise {
        let recovery = community(community_id).and_then(|c| {
            owner::recovery_for(&store(self), &c, text.as_deref())
                .map(|k| (c, k))
                .map_err(|e| error(&e))
        });
        let (c, recovery) = match recovery {
            Ok(r) => r,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        self.shared.ask(
            |reply| Request::Recover {
                community: c,
                recovery,
                reply,
            },
            |revision: u64| {
                Ok(JsValue::from_f64(f64::from(
                    u32::try_from(revision).unwrap_or(u32::MAX),
                )))
            },
            self.shared.timeout_ms,
            "the root rotation",
        )
    }

    /// The root key's approval of the export bundle whose manifest hash `zaun-host export`
    /// printed: JSON `{"bytes", "sig"}` for `zaun-host import --approval`.
    #[wasm_bindgen(js_name = approveExport)]
    pub fn approve_export(
        &self,
        community_id: &str,
        manifest_hash: &str,
    ) -> Result<String, JsValue> {
        let c = community(community_id)?;
        owner::approve_export(&store(self), &c, manifest_hash, now()).map_err(|e| error(&e))
    }
}
