//! The owner's keys (specification §4.6, §4.10): the recovery key's export, forgetting and use,
//! and approving an export bundle with the root key.

use zaun_community_protocol::ids::CommunityId;
use zeroize::Zeroizing;

use crate::client::Client;
use crate::driver::Request;
use crate::error::Result;
use crate::owner::{self, RecoveryStatus};
use crate::store::Store;

impl Client {
    fn store(&self) -> Store {
        Store::new(&self.inner_dir())
    }

    pub(crate) fn recovery_status(&self, community: CommunityId) -> RecoveryStatus {
        owner::status(&self.store(), &community)
    }

    pub(crate) fn export_recovery_key(&self, community: CommunityId) -> Result<Zeroizing<String>> {
        owner::export(&self.store(), &community, self.now_ms())
    }

    pub(crate) fn forget_recovery_key(&self, community: CommunityId, force: bool) -> Result<()> {
        owner::forget(&self.store(), &community, force)
    }

    pub(crate) fn recover_root(&self, community: CommunityId, text: Option<&str>) -> Result<u64> {
        let recovery = owner::recovery_for(&self.store(), &community, text)?;
        self.ask(
            |reply| Request::Recover {
                community,
                recovery,
                reply,
            },
            self.command_timeout(),
            "the root rotation",
        )
    }

    pub(crate) fn approve_export(
        &self,
        community: CommunityId,
        manifest_hash: &str,
    ) -> Result<String> {
        owner::approve_export(&self.store(), &community, manifest_hash, self.now_ms())
    }
}
