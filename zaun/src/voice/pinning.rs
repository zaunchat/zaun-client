//! A stay's pins: read from the client's shared copy, written through the driver, which saves
//! them in `state.json` before it answers.

use zaun_community_protocol::ids::{CommunityId, MemberId};

use crate::client::Client;
use crate::driver::Request;
use crate::pins::{KeyHash, Pins, Seen};

/// One community's pins, as a voice session uses them.
pub(crate) struct HostPins {
    client: Client,
    community: CommunityId,
}

impl HostPins {
    pub(crate) const fn new(client: Client, community: CommunityId) -> Self {
        Self { client, community }
    }
}

impl Pins for HostPins {
    fn pinned(&self, member: &MemberId) -> Option<KeyHash> {
        self.client.pinned(&self.community, member)
    }

    fn pin(&mut self, member: MemberId, hash: KeyHash) -> Result<Seen, String> {
        let community = self.community;
        self.client
            .ask(
                |reply| Request::Pin {
                    community,
                    member,
                    hash,
                    reply,
                },
                self.client.command_timeout(),
                "the key pin",
            )
            .map_err(|e| e.to_string())
    }
}
