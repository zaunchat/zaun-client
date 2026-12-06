//! Following a community to its new host (migration.md, "How clients learn about the new
//! host"): a verified `community.descriptor_updated` naming another host, or the owner's word
//! ([`Community::follow`](crate::Community::follow)), starts a move. The client dials the new host,
//! checks its welcome, re-authenticates with its member key (`migration.reauth`), resumes its
//! streams from its own cursors and drops the old host.

use std::time::Duration;

use crossbeam_channel::Sender;
use zaun_community_protocol::client::member::{self, ReauthTarget};
use zaun_community_protocol::client::owner::{self, HostInfo};
use zaun_community_protocol::client::{ExpectedHost, Response, WelcomeError};
use zaun_community_protocol::command::community::DescriptorPublish;
use zaun_community_protocol::command::migration;
use zaun_community_protocol::crypto::{self, SecretKey};
use zaun_community_protocol::event::DescriptorUpdated;
use zaun_community_protocol::ids::{ChannelId, CommunityId, HostId, MemberId};
use zaun_community_protocol::keys::PublicKey;
use zaun_community_protocol::signed::{
    AcceptedState, SignedRootRotation, ValidPair, validate_pair,
};

use super::connect::{dialled, fail_waiters, session};
use super::run::Driver;
use super::state::{Link, Purpose, Waiter};
use crate::api::HandOff;
use crate::error::refused;
use crate::error::{Error, Result};
use crate::event::Event;
use crate::store::{Saved, SavedAccepted, SavedMove};

/// First wait before retrying a move; doubles per attempt up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(2);
/// Longest wait between move attempts: the new host may still be importing the community.
const RETRY_MAX: Duration = Duration::from_secs(30);

/// Error codes after which a move is given up: this member is not welcome at the new host.
const FINAL: [&str; 3] = ["BANNED", "NOT_FOUND", "FORBIDDEN"];

/// A move in progress.
pub(crate) struct Move {
    pub(crate) member: MemberId,
    pub(crate) host_key: PublicKey,
    pub(crate) addresses: Vec<String>,
    /// The delegation epoch the verified descriptor update named; the new host's welcome must
    /// prove at least this one. `None` when the owner named the host directly: then the
    /// welcome's own pair, checked against `accepted`, is the proof.
    pub(crate) epoch: Option<u64>,
    pub(crate) accepted: Option<AcceptedState>,
    pub(crate) member_seq: u64,
    pub(crate) channel_seqs: Vec<(ChannelId, u64)>,
    /// The old host's connection, dropped once the new one is bound.
    pub(crate) old_friend: Option<i64>,
    /// The new host's connection, once it accepted this client.
    pub(crate) friend: Option<i64>,
    /// The address of `addresses` last dialled: the new host's welcome must name it.
    pub(crate) dialled: Option<String>,
    pub(crate) next_try_ms: u64,
    pub(crate) attempts: u32,
    pub(crate) reply: Option<Sender<Result<HostId>>>,
}

impl Move {
    fn host_id(&self) -> HostId {
        crypto::host_id(&self.host_key)
    }

    pub(crate) fn saved(&self) -> SavedMove {
        SavedMove {
            host_public: self.host_key.clone(),
            addresses: self.addresses.clone(),
            epoch: self.epoch,
        }
    }

    fn backoff(&mut self, now: u64) {
        let wait = RETRY_FIRST
            .saturating_mul(1 << self.attempts.min(5))
            .min(RETRY_MAX);
        self.attempts = self.attempts.saturating_add(1);
        self.next_try_ms = now + u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    }
}

/// The delegation epoch a verified pair carries.
fn epoch_of(pair: &ValidPair) -> u64 {
    pair.delegation().object().epoch
}

impl Driver {
    /// A `community.descriptor_updated` from a community's current host: verified against
    /// the accepted state (a rollback is refused) and, when it names another host, followed.
    pub(crate) fn descriptor_updated(
        &mut self,
        friend: i64,
        community: CommunityId,
        update: &DescriptorUpdated,
    ) {
        let now = self.now();
        let Some(link) = self.links.get(&friend) else {
            return;
        };
        let (Some(current), Some(accepted)) = (
            link.session.welcome().map(|w| w.host_id),
            link.accepted
                .clone()
                .or_else(|| link.session.community().map(|p| p.state().clone())),
        ) else {
            return;
        };
        // The chain the current pair verified with; the update may embed the next rotation.
        let chain = link
            .pair
            .as_deref()
            .or_else(|| link.session.community())
            .map(|p| p.chain().links().to_vec())
            .unwrap_or_default();
        match member::moved(&community, update, &chain, &accepted, current, now) {
            Err(e) => self.emit(Event::Warning(format!("refused a descriptor update: {e}"))),
            Ok(None) => {}
            Ok(Some(moved)) => {
                let target = HostInfo::new(moved.host_public_key, moved.host_addresses);
                self.start_move(
                    community,
                    target,
                    Some(moved.delegation_epoch),
                    Some(moved.pair.state().clone()),
                    None,
                );
            }
        }
    }

    /// `Client::follow`: the owner named the new host; its welcome proves the delegation.
    pub(crate) fn follow(
        &mut self,
        community: CommunityId,
        host: HostInfo,
        reply: Sender<Result<HostId>>,
    ) {
        let accepted = self
            .links
            .values()
            .find(|l| l.community == Some(community))
            .and_then(|l| l.accepted.clone())
            .or_else(|| {
                self.store
                    .load_all()
                    .into_iter()
                    .find(|s| s.community_id == community)
                    .and_then(|s| s.accepted.map(|a| a.state()))
            });
        self.start_move(community, host, None, accepted, Some(reply));
    }

    /// Records the move (saved, so a restart carries on), reports it and tries at once.
    fn start_move(
        &mut self,
        community: CommunityId,
        host: HostInfo,
        epoch: Option<u64>,
        accepted: Option<AcceptedState>,
        reply: Option<Sender<Result<HostId>>>,
    ) {
        let saved = self
            .store
            .load_all()
            .into_iter()
            .find(|s| s.community_id == community);
        let (Some(saved), false) = (saved, host.addresses.is_empty()) else {
            if let Some(r) = reply {
                let _ = r.send(Err(Error::UnknownCommunity));
            }
            return;
        };
        let old = self.links.values().find(|l| l.community == Some(community));
        let (member_seq, channel_seqs) = match old {
            Some(l) => {
                let channels: Vec<ChannelId> = saved.channel_seqs.iter().map(|(c, _)| *c).collect();
                let mut seqs = l.channel_seqs(&channels);
                for (c, s) in &saved.channel_seqs {
                    if !seqs.iter().any(|(k, _)| k == c) {
                        seqs.push((*c, *s));
                    }
                }
                (l.session.cursors().member().max(saved.member_seq), seqs)
            }
            None => (saved.member_seq, saved.channel_seqs.clone()),
        };
        let old_friend = old.map(|l| l.friend).or(Some(saved.friend));
        if let Some(prev) = self.moves.remove(&community) {
            self.drop_move_link(prev.friend);
            if let Some(r) = prev.reply {
                let _ = r.send(Err(Error::Protocol("superseded by a newer move".into())));
            }
        }
        let mv = Move {
            member: saved.member_id,
            host_key: host.public_key,
            addresses: host.addresses,
            epoch,
            accepted: accepted.or_else(|| saved.accepted.as_ref().map(SavedAccepted::state)),
            member_seq,
            channel_seqs,
            old_friend,
            friend: None,
            dialled: None,
            next_try_ms: 0,
            attempts: 0,
            reply,
        };
        let host_id = mv.host_id();
        let record = Saved {
            accepted: mv.accepted.as_ref().map(SavedAccepted::from),
            moving: Some(mv.saved()),
            member_seq,
            channel_seqs: mv.channel_seqs.clone(),
            ..saved
        };
        if let Err(e) = self.store.save(&record) {
            self.emit(Event::Warning(e.to_string()));
        }
        self.moves.insert(community, mv);
        self.emit(Event::Moving {
            community,
            host: host_id,
        });
        self.try_moves();
    }

    /// After a restart: a saved, unfinished move carries on instead of the old host.
    pub(crate) fn resume_move(&mut self, saved: &Saved, moving: &SavedMove) {
        let mv = Move {
            member: saved.member_id,
            host_key: moving.host_public.clone(),
            addresses: moving.addresses.clone(),
            epoch: moving.epoch,
            accepted: saved.accepted.as_ref().map(SavedAccepted::state),
            member_seq: saved.member_seq,
            channel_seqs: saved.channel_seqs.clone(),
            old_friend: Some(saved.friend),
            friend: None,
            dialled: None,
            next_try_ms: 0,
            attempts: 0,
            reply: None,
        };
        self.moves.insert(saved.community_id, mv);
    }

    /// Dials the new host of the next due move, or says hello again on its connection.
    pub(crate) fn try_moves(&mut self) {
        let now = self.now();
        let due: Vec<CommunityId> = self
            .moves
            .iter()
            .filter(|(_, m)| m.next_try_ms <= now)
            .map(|(c, _)| *c)
            .collect();
        for community in due {
            let Some(mv) = self.moves.get_mut(&community) else {
                continue;
            };
            mv.next_try_ms = u64::MAX;
            match mv.friend {
                Some(friend) => {
                    // The connection stays; a fresh session asks again (the host may have
                    // imported the community since).
                    let s = move_session(community, mv, rotations(&self.store, community));
                    if let Some(mut link) = self.links.remove(&friend) {
                        link.session = s;
                        link.purpose = Some(Purpose::Move(community));
                        self.hello(&mut link);
                        self.links.insert(friend, link);
                    } else {
                        mv.friend = None;
                        mv.next_try_ms = now;
                    }
                }
                None if self.pending.is_none() => {
                    let index = usize::try_from(mv.attempts).unwrap_or(0) % mv.addresses.len();
                    let address = mv.addresses[index].clone();
                    mv.dialled = Some(address.clone());
                    self.dial(&address, Purpose::Move(community));
                    if self.pending.is_none() {
                        self.move_retry(community);
                    }
                }
                None => mv.next_try_ms = now,
            }
        }
    }

    /// The new host accepted the connection: a session that expects that host.
    pub(crate) fn move_opened(&mut self, friend: i64, community: CommunityId, deadline_ms: u64) {
        let Some(mv) = self.moves.get_mut(&community) else {
            let _ = self.sx.remove_friend(friend);
            return;
        };
        if mv
            .friend
            .is_some_and(|f| f != friend && self.links.contains_key(&f))
        {
            // One connection per move: a second acceptance is surplus.
            let _ = self.sx.remove_friend(friend);
            return;
        }
        mv.friend = Some(friend);
        let s = move_session(community, mv, rotations(&self.store, community));
        let mut link = Link::new(friend, s, Some(Purpose::Move(community)));
        link.address.clone_from(&mv.dialled);
        link.deadline_ms = Some(deadline_ms);
        self.hello(&mut link);
        self.links.insert(friend, link);
    }

    /// The new host's welcome verified (its key, and a delegation naming it): re-authenticate.
    pub(crate) fn move_welcomed(&mut self, friend: i64, community: CommunityId) {
        let now = self.now();
        let Some(want) = self.moves.get(&community).map(|m| m.epoch) else {
            return;
        };
        let Some(proved) = self.links.get(&friend).and_then(|l| {
            let w = l.session.welcome()?;
            let pair = w.community.as_ref()?;
            Some((
                w.host_id,
                w.host_challenge,
                epoch_of(pair),
                pair.state().clone(),
            ))
        }) else {
            return self.move_retry(community);
        };
        let (host_id, host_challenge, epoch, state) = proved;
        if want.is_some_and(|e| epoch < e) {
            self.emit(Event::Warning(
                "the new host proved an older delegation; retrying".into(),
            ));
            return self.move_retry(community);
        }
        let target = ReauthTarget {
            community_id: community,
            host_id,
            delegation_epoch: epoch,
            host_challenge,
        };
        let body = self
            .store
            .load_key(&community, "member.key")
            .and_then(|key| {
                member::reauth_body(&key, target, now).map_err(|e| Error::Protocol(e.to_string()))
            });
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        link.accepted = Some(state);
        link.deadline_ms = None;
        let sent = body.and_then(|body| {
            link.session
                .send(&body, Some(community), None, now)
                .map_err(|e| Error::Protocol(e.to_string()))
        });
        match sent {
            Ok(id) => {
                link.waiters.insert(id, Waiter::Reauth(community));
            }
            Err(e) => self.move_done(community, Err(e)),
        }
    }

    /// The new host's welcome failed verification, or never came: try again later on the
    /// same connection. A host that is not delegated (yet) answers this way.
    pub(crate) fn move_rejected(&mut self, friend: i64, community: CommunityId, e: &WelcomeError) {
        if let Some(link) = self.links.get_mut(&friend) {
            link.deadline_ms = None;
        }
        if matches!(e, WelcomeError::Host | WelcomeError::HostId) {
            // Another host answered at the signed address: never this one.
            self.drop_move_link(Some(friend));
            if let Some(mv) = self.moves.get_mut(&community) {
                mv.friend = None;
            }
        }
        self.move_retry(community);
    }

    /// The answer to `migration.reauth`.
    pub(crate) fn reauthed(&mut self, friend: i64, community: CommunityId, r: &Response) {
        match r.decode::<migration::Reauth>() {
            Ok(a) if Some(a.member_id) == self.moves.get(&community).map(|m| m.member) => {
                self.moved_in(friend, community);
            }
            Ok(_) => self.move_done(
                community,
                Err(Error::Protocol(
                    "the new host bound another member id".into(),
                )),
            ),
            Err(e) => {
                let e = refused("migration.reauth", e);
                let fatal =
                    matches!(&e, Error::Refused { code, .. } if FINAL.contains(&code.as_str()));
                if fatal {
                    let code = match &e {
                        Error::Refused { code, .. } => code.clone(),
                        _ => String::new(),
                    };
                    self.drop_move_link(Some(friend));
                    self.emit(Event::MoveRefused { community, code });
                    self.move_done(community, Err(e));
                } else {
                    self.move_retry(community);
                }
            }
        }
    }

    /// Bound at the new host: cursors carried over, streams resumed, the old host dropped.
    fn moved_in(&mut self, friend: i64, community: CommunityId) {
        let now = self.now();
        let Some(mv) = self.moves.get(&community) else {
            return;
        };
        let (old, member_seq, seqs, host) = (
            mv.old_friend,
            mv.member_seq,
            mv.channel_seqs.clone(),
            mv.host_id(),
        );
        if let Some(old) = old.filter(|o| *o != friend) {
            if let Some(link) = self.links.remove(&old) {
                fail_waiters(link.waiters, || Error::Closed);
            }
            let _ = self.sx.remove_friend(old);
        }
        if let Some(link) = self.links.get_mut(&friend) {
            link.community = Some(community);
            link.purpose = None;
            link.deadline_ms = None;
            link.session.cursors_mut().set_member(member_seq);
            for (c, s) in &seqs {
                link.session.cursors_mut().set_channel(*c, *s);
            }
            if link.session.resume_request(now).is_err() {
                self.emit(Event::Warning("sync.resume could not be sent".into()));
            }
        }
        self.note_host(friend);
        self.save(friend);
        self.snapshot(friend);
        self.emit(Event::Moved { community, host });
        self.move_done(community, Ok(host));
    }

    /// Ends a move and answers whoever asked for it.
    pub(super) fn move_done(&mut self, community: CommunityId, result: Result<HostId>) {
        if let Some(mv) = self.moves.remove(&community)
            && let Some(reply) = mv.reply
        {
            let _ = reply.send(result);
        }
        if let Some(mut saved) = self
            .store
            .load_all()
            .into_iter()
            .find(|s| s.community_id == community)
            && saved.moving.is_some()
        {
            saved.moving = None;
            if let Err(e) = self.store.save(&saved) {
                self.emit(Event::Warning(e.to_string()));
            }
        }
    }

    /// Schedules the next attempt of a move.
    pub(crate) fn move_retry(&mut self, community: CommunityId) {
        let now = self.now();
        if let Some(mv) = self.moves.get_mut(&community) {
            mv.backoff(now);
        }
    }

    /// The move whose new host is on connection `friend`, if any.
    pub(crate) fn move_on(&self, friend: i64) -> Option<CommunityId> {
        self.moves
            .iter()
            .find(|(_, m)| m.friend == Some(friend))
            .map(|(c, _)| *c)
    }

    /// A move still waiting for its new host to accept a connection.
    pub(crate) fn unconnected_move(&self) -> Option<CommunityId> {
        self.moves
            .iter()
            .find(|(_, m)| m.friend.is_none())
            .map(|(c, _)| *c)
    }

    /// The new host's connection closed: dial again later.
    pub(crate) fn move_closed(&mut self, community: CommunityId) {
        if let Some(mv) = self.moves.get_mut(&community) {
            mv.friend = None;
        }
        self.move_retry(community);
    }

    pub(super) fn drop_move_link(&mut self, friend: Option<i64>) {
        if let Some(f) = friend {
            self.links.remove(&f);
            let _ = self.sx.remove_friend(f);
        }
    }

    /// `Client::hand_off`: delegation epoch + 1 to `host`, the next descriptor revision
    /// naming it, signed with the root key and published on the current host.
    pub(crate) fn hand_off(
        &mut self,
        community: CommunityId,
        host: &HostInfo,
        root: &SecretKey,
        reply: Sender<Result<HandOff>>,
    ) {
        let now = self.now();
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(community))
        else {
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        };
        let Some(pair) = link.pair.as_deref() else {
            let _ = reply.send(Err(Error::Protocol(
                "no verified descriptor yet; wait for the community to be ready".into(),
            )));
            return;
        };
        let epoch = epoch_of(pair).saturating_add(1);
        let descriptor = owner::next_revision(pair.descriptor().object(), now);
        let made = owner::delegate(root, community, host, epoch, None, now).and_then(|g| {
            owner::publish_body(descriptor, root, Some(&g), None).map(|(d, body)| (d, g, body))
        });
        let (descriptor, delegation, body) = match made {
            Ok(m) => m,
            Err(e) => {
                let _ = reply.send(Err(Error::Protocol(e.to_string())));
                return;
            }
        };
        let made = HandOff {
            descriptor: descriptor.to_json(),
            delegation: delegation.to_json(),
            epoch,
        };
        match link.session.send(&body, Some(community), None, now) {
            Ok(id) => {
                link.waiters.insert(
                    id,
                    Waiter::HandOff {
                        community,
                        host: host.clone(),
                        made: Box::new(made),
                        reply,
                    },
                );
            }
            Err(e) => {
                let _ = reply.send(Err(Error::Protocol(e.to_string())));
            }
        }
    }

    /// The old host's answer to the hand-off's `community.descriptor.publish`. The old host
    /// ends the publisher's binding without sending it the update, so the owner's client
    /// starts its own move here, from the pair it signed (verified like any update).
    pub(crate) fn handed_off(
        &mut self,
        community: CommunityId,
        host: HostInfo,
        made: HandOff,
        reply: &Sender<Result<HandOff>>,
        r: &Response,
    ) {
        if let Err(e) = r.decode::<DescriptorPublish>() {
            let _ = reply.send(Err(refused("community.descriptor.publish", e)));
            return;
        }
        let now = self.now();
        let accepted = self
            .links
            .values()
            .find(|l| l.community == Some(community))
            .and_then(|l| l.accepted.clone());
        let pair = validate_pair(
            &community,
            &made.descriptor,
            &made.delegation,
            &[],
            accepted.as_ref(),
            now,
        );
        match pair {
            Ok(pair) => {
                let state = pair.state().clone();
                self.start_move(community, host, Some(made.epoch), Some(state), None);
            }
            Err(e) => self.emit(Event::Warning(format!("the hand-off did not verify: {e}"))),
        }
        let _ = reply.send(Ok(made));
    }
}

/// A session for the new host: its key pinned, the community named, the accepted state as
/// the anti-rollback floor, the rotation chain known so far, and no binding yet
/// (`migration.reauth` makes it).
fn move_session(
    community: CommunityId,
    mv: &Move,
    rotations: Vec<SignedRootRotation>,
) -> zaun_community_protocol::client::Session {
    let accepted = mv.accepted.clone();
    session(ExpectedHost::Key(mv.host_key.clone()), |c| {
        c.community_id = Some(community);
        c.accepted = accepted;
        c.rotations = rotations;
        c.dialled = dialled(mv.dialled.as_deref());
    })
}

/// The rotation chain saved with the community's pair (none when it never rotated).
fn rotations(store: &crate::store::Store, community: CommunityId) -> Vec<SignedRootRotation> {
    store
        .load_pair(&community)
        .map(|p| p.rotations)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_up_to_the_cap() {
        let key = SecretKey::generate().unwrap().public_key();
        let mut mv = Move {
            member: MemberId::from_bytes([1; 16]),
            host_key: key,
            addresses: vec!["a".into()],
            epoch: Some(2),
            accepted: None,
            member_seq: 0,
            channel_seqs: Vec::new(),
            old_friend: None,
            friend: None,
            dialled: None,
            next_try_ms: 0,
            attempts: 0,
            reply: None,
        };
        let waits: Vec<u64> = (0..8)
            .map(|_| {
                mv.backoff(1_000);
                mv.next_try_ms - 1_000
            })
            .collect();
        assert_eq!(
            waits,
            [2_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000, 30_000]
        );
    }
}
