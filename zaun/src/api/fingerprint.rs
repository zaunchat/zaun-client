//! Member key fingerprints, for people to compare out of band what this client pinned.

use zaun_community_protocol::ids::{CommunityId, MemberId};

use crate::client::Client;
use crate::pins;
use crate::store::Store;

impl Client {
    /// The fingerprint of `member`'s key in `community`: 12 groups of 4 hex digits of the
    /// key's SHA3-256, as this client pinned it on first sight (in a voice channel). For this
    /// client's own member it is the fingerprint of its own key, to read out to the others.
    /// Two people comparing what they see confirms the host did not put a key of its own in.
    ///
    /// `None` when no key has been seen for that member yet.
    #[must_use]
    pub(crate) fn member_key_fingerprint(
        &self,
        community: CommunityId,
        member: MemberId,
    ) -> Option<String> {
        let me = self.data(&community).map(|c| c.me);
        let hash = if me == Some(member) {
            let key = Store::new(&self.inner_dir())
                .load_key(&community, "member.key")
                .ok()?;
            pins::key_hash(&key.public_key())
        } else {
            self.pinned(&community, &member)?
        };
        Some(pins::fingerprint(&hash))
    }
}
