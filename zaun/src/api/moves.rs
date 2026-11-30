//! Moving a community to a new host (migration.md): the owner's hand-off, and following the
//! owner's word when no descriptor update arrived. Members follow a verified
//! `community.descriptor_updated` on their own ([`Event::CommunityMoving`](crate::Event::CommunityMoving)).

use serde::Serialize;
#[cfg(not(target_arch = "wasm32"))]
use zaun_community_protocol::client::owner::HostInfo;
#[cfg(not(target_arch = "wasm32"))]
use zaun_community_protocol::ids::{CommunityId, HostId};
use zaun_community_protocol::json::SignedJson;
#[cfg(not(target_arch = "wasm32"))]
use zaun_community_protocol::keys::PublicKey;

#[cfg(not(target_arch = "wasm32"))]
use crate::client::Client;
#[cfg(not(target_arch = "wasm32"))]
use crate::driver::Request;
#[cfg(not(target_arch = "wasm32"))]
use crate::error::{Error, Result};
#[cfg(not(target_arch = "wasm32"))]
use crate::store::Store;

/// What a hand-off signed and published: the new delegation and the descriptor naming it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HandOff {
    /// The descriptor, next revision, referencing `delegation`.
    pub descriptor: SignedJson,
    /// The delegation to the new host.
    pub delegation: SignedJson,
    /// Its epoch.
    #[serde(skip)]
    pub epoch: u64,
}

impl HandOff {
    /// `{"descriptor": …, "delegation": …}`, the file `zaun-host import --descriptor` takes
    /// for a bundle exported before the hand-off.
    #[must_use]
    pub fn import_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Client {
    /// As the community's owner, hands `community` to the host at `host_address` whose key is
    /// `host_key` (what `zaun-host id` and `zaun-host address` print on the new host). The
    /// root key signs delegation epoch + 1 to that host and the next descriptor revision
    /// naming it, and both are published on the current host, which stops serving the
    /// community and tells every member; their clients move by themselves.
    ///
    /// Then the operators move the data: `zaun-host export` on the old host, `zaun-host
    /// import` on the new one ([`HandOff::import_json`] for `--descriptor` when the bundle
    /// was exported before this call).
    ///
    /// # Errors
    /// No root key here (not the owner), the community is not ready, or the host refused.
    pub(crate) fn hand_off(
        &self,
        community: CommunityId,
        host_address: &str,
        host_key: PublicKey,
    ) -> Result<HandOff> {
        let root = Store::new(&self.inner_dir())
            .load_key(&community, "root.key")
            .map_err(|_| Error::Protocol("this client does not hold the root key".into()))?;
        let host = HostInfo::new(host_key, vec![host_address.to_owned()]);
        self.ask(
            |reply| Request::HandOff {
                community,
                host,
                root,
                reply,
            },
            self.command_timeout(),
            "the hand-off",
        )
    }

    /// Follows `community` to the host the owner named (address and key), for a member who
    /// missed the descriptor update. That host's welcome must carry a descriptor and
    /// delegation signed by the community's root, newer than what this client accepted, and
    /// naming that host; then this client re-authenticates with its member key. Retries while
    /// the host does not have the community yet, until `join_timeout` passes.
    ///
    /// # Errors
    /// Unknown community, the new host refused this member ([`Error::Refused`] with
    /// `BANNED` or `NOT_FOUND`), or a timeout.
    pub(crate) fn follow(
        &self,
        community: CommunityId,
        host_address: &str,
        host_key: PublicKey,
    ) -> Result<HostId> {
        let host = HostInfo::new(host_key, vec![host_address.to_owned()]);
        self.ask(
            |reply| Request::Follow {
                community,
                host,
                reply,
            },
            self.join_timeout(),
            "the move to the new host",
        )
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn import_json_is_the_shape_zaun_host_import_reads() {
        let d = SignedJson {
            bytes: vec![1, 2],
            sig: vec![3],
        };
        let h = HandOff {
            descriptor: d.clone(),
            delegation: d,
            epoch: 2,
        };
        let v: serde_json::Value = serde_json::from_str(&h.import_json()).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["delegation", "descriptor"]);
        assert_eq!(v["descriptor"]["bytes"], "AQI");
    }
}
