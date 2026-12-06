//! Root rotation with the recovery key (specification §4.6): the owner reveals the committed
//! next root key, which signs the rotation, the next descriptor revision and the current
//! delegation again, and gets a fresh recovery key. The same rotation recovers a lost or stolen
//! root key and replaces one for any other reason. Both new keys are staged before the publish
//! goes out, so a crash after the host took it loses neither, and a retry before the host is
//! heard from again rotates to the same staged next key.

use crossbeam_channel::Sender;
use zaun_community_protocol::client::Response;
use zaun_community_protocol::client::owner::{self, Rotated};
use zaun_community_protocol::command::community::DescriptorPublish;
use zaun_community_protocol::crypto::{self, SecretKey};
use zaun_community_protocol::envelope::Reason;
use zaun_community_protocol::error_code::ErrorCode;
use zaun_community_protocol::ids::{CommunityId, RequestId};
use zaun_community_protocol::signed::{
    CommunityDescriptor, HostDelegation, Signed, SignedRootRotation, validate_pair,
};

use super::run::Driver;
use super::staged::restaged;
use super::state::Waiter;
use crate::error::{Error, Result, refused};
use crate::event::Event;
use crate::owner::{EXPORTED, RECOVERY, ROOT, STAGED_RECOVERY, STAGED_ROOT};

/// Revisions tried past a `CONFLICT{stale_revision}` (the host holds a newer one).
const BUMPS: u64 = 3;

/// A rotation sent, waiting for the host.
pub(crate) struct Recovering {
    community: CommunityId,
    /// The recovery key revealed: the new root key.
    recovery: SecretKey,
    rotated: Rotated,
    /// The descriptor the rotation follows, and the delegation it carries over.
    base: CommunityDescriptor,
    delegation: HostDelegation,
    /// The chain the base descriptor verified with.
    chain: Vec<SignedRootRotation>,
    /// Revisions added past the base's next one.
    bump: u64,
    /// The descriptor and delegation last sent, kept once the host takes them.
    sent: Option<(Signed<CommunityDescriptor>, Signed<HostDelegation>)>,
    pub(crate) reply: Sender<Result<u64>>,
}

impl Driver {
    /// `Community::recover_root`: rotate `community`'s root to `recovery`.
    pub(crate) fn recover_root(
        &mut self,
        community: CommunityId,
        recovery: SecretKey,
        reply: Sender<Result<u64>>,
    ) {
        let now = self.now();
        let Some(pair) = self
            .links
            .values()
            .find(|l| l.community == Some(community))
            .and_then(|l| l.pair.as_deref())
        else {
            let _ = reply.send(Err(Error::Protocol(
                "no verified descriptor yet; wait for the community to be ready".into(),
            )));
            return;
        };
        let base = pair.descriptor().object().clone();
        let delegation = pair.delegation().object().clone();
        let chain = pair.chain().links().to_vec();
        // A rotation whose answer was lost, that the host has since shown: keep its keys.
        if self.staged_shown(community, &base) {
            let done = self.commit(community);
            let _ = reply.send(done.map(|()| base.revision));
            return;
        }
        if crypto::next_root_hash(&recovery.public_key()) != base.next_root_hash {
            let _ = reply.send(Err(Error::Protocol(
                "not this community's recovery key".into(),
            )));
            return;
        }
        // A rotation staged before and not settled (its answer lost, the host not heard
        // from since) commits to the staged next key: rotate to the same one again, so that
        // key is never replaced while the host may hold it.
        let rotated = match self.staged_next(community, &recovery) {
            Ok(Some(next)) => restaged(&base, &recovery, next, now),
            Ok(None) => owner::rotate_root(&base, &recovery, now)
                .map_err(|e| Error::Protocol(e.to_string()))
                .and_then(|r| {
                    self.store
                        .put_private(&community, STAGED_ROOT, recovery.expose_secret())?;
                    let fresh = r.recovery.expose_secret();
                    self.store.put_private(&community, STAGED_RECOVERY, fresh)?;
                    Ok(r)
                }),
            Err(e) => Err(e),
        };
        let rotated = match rotated {
            Ok(r) => r,
            Err(e) => {
                let _ = reply.send(Err(e));
                return;
            }
        };
        let r = Recovering {
            community,
            recovery,
            rotated,
            base,
            delegation,
            chain,
            bump: 0,
            sent: None,
            reply,
        };
        self.send_recovery(r);
    }

    /// Sends the rotated revision (base + 1 + bump) on the community's connection.
    fn send_recovery(&mut self, mut r: Recovering) {
        let now = self.now();
        let mut descriptor = owner::rotated_revision(&r.base, &r.rotated, now);
        descriptor.revision = descriptor.revision.saturating_add(r.bump);
        let built = owner::resign_delegation(&r.recovery, &r.delegation).and_then(|d| {
            owner::publish_body(descriptor, &r.recovery, Some(&d), None).map(|(s, b)| (s, d, b))
        });
        let body = match built {
            Ok((signed, delegation, body)) => {
                r.sent = Some((signed, delegation));
                body
            }
            Err(e) => {
                let _ = r.reply.send(Err(Error::Protocol(e.to_string())));
                return;
            }
        };
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(r.community))
        else {
            let _ = r.reply.send(Err(Error::UnknownCommunity));
            return;
        };
        let sent: std::result::Result<RequestId, _> =
            link.session.send(&body, Some(r.community), None, now);
        match sent {
            Ok(id) => {
                link.waiters.insert(id, Waiter::Recover(Box::new(r)));
            }
            Err(e) => {
                let _ = r.reply.send(Err(Error::Protocol(e.to_string())));
            }
        }
    }

    /// The host's answer to the rotation's `community.descriptor.publish`.
    pub(crate) fn recovered(&mut self, friend: i64, mut r: Recovering, answer: &Response) {
        let published = match answer.decode::<DescriptorPublish>() {
            Ok(p) => p,
            Err(Some(e))
                if e.code == ErrorCode::Conflict
                    && e.extras.reason == Some(Reason::StaleRevision)
                    && r.bump < BUMPS =>
            {
                // The host holds a newer revision: the same rotation, a later revision.
                r.bump += 1;
                return self.send_recovery(r);
            }
            Err(e) => {
                let _ = r
                    .reply
                    .send(Err(refused("community.descriptor.publish", e)));
                return;
            }
        };
        let done = self.commit(r.community);
        self.adopt(friend, &r);
        let _ = r.reply.send(done.map(|()| published.revision));
    }

    /// The next recovery key of a rotation to `recovery` staged before and not settled;
    /// `None` when none is staged. A rotation staged to another key is refused: its next key
    /// may be the only one the host's descriptor commits to.
    fn staged_next(
        &self,
        community: CommunityId,
        recovery: &SecretKey,
    ) -> Result<Option<SecretKey>> {
        let Ok(root) = self.store.load_key(&community, STAGED_ROOT) else {
            return Ok(None);
        };
        if root.public_key() != recovery.public_key() {
            return Err(Error::Protocol(
                "another rotation is staged and not settled; reconnect, then try again".into(),
            ));
        }
        self.store.load_key(&community, STAGED_RECOVERY).map(Some)
    }

    /// Whether the staged keys are those of the descriptor the host now shows: a rotation
    /// whose answer never arrived.
    fn staged_shown(&self, community: CommunityId, shown: &CommunityDescriptor) -> bool {
        let root = self.store.load_key(&community, STAGED_ROOT);
        let fresh = self.store.load_key(&community, STAGED_RECOVERY);
        matches!((root, fresh), (Ok(root), Ok(fresh))
            if root.public_key() == shown.root_public_key
                && crypto::next_root_hash(&fresh.public_key()) == shown.next_root_hash)
    }

    /// The staged keys become the root and recovery keys; the new recovery key was never
    /// exported.
    fn commit(&self, community: CommunityId) -> Result<()> {
        let s = &self.store;
        let root = s.load_key(&community, STAGED_ROOT)?;
        let fresh = s.load_key(&community, STAGED_RECOVERY)?;
        s.put_private(&community, RECOVERY, fresh.expose_secret())?;
        s.put_private(&community, ROOT, root.expose_secret())?;
        s.delete_private(&community, EXPORTED)?;
        s.delete_private(&community, STAGED_ROOT)?;
        s.delete_private(&community, STAGED_RECOVERY)
    }

    /// Verifies the published pair with the chain extended by the new rotation and keeps it as
    /// the community's newest, so a later rotation follows it.
    fn adopt(&mut self, friend: i64, r: &Recovering) {
        let now = self.now();
        let mut chain = r.chain.clone();
        chain.push(r.rotated.link.clone());
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let pair = r.sent.as_ref().and_then(|(s, d)| {
            validate_pair(
                &r.community,
                &s.to_json(),
                &d.to_json(),
                &chain,
                link.accepted.as_ref(),
                now,
            )
            .ok()
        });
        match pair {
            Some(pair) => {
                link.accepted = Some(pair.state().clone());
                link.pair = Some(Box::new(pair));
                self.keep_pair(friend);
            }
            None => self.emit(Event::Warning(
                "the recovered descriptor did not verify here; the next welcome brings it".into(),
            )),
        }
    }
}
