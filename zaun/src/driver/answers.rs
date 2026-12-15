//! Session outcomes: the welcome starts a join, a creation or a resume; responses reach their
//! waiters; a join's answer saves the community.

use zaun_community_protocol::client::owner::{self, DescriptorContent};
use zaun_community_protocol::client::{ClientEvent, ProtocolError, Response, WelcomeError, member};
use zaun_community_protocol::command::sync::SnapshotPart;
use zaun_community_protocol::command::{Body, community, invite};
use zaun_community_protocol::error_code::ErrorCode;
use zaun_community_protocol::event::RemovalReason;
use zaun_community_protocol::ids::{CommunityId, MemberId, RequestId};
use zaun_community_protocol::signed::{ValidPair, validate_pair};

use super::connect::{fail, fail_waiters};
use super::run::Driver;
use super::state::{Purpose, Resign, Waiter};
use crate::cache::CommunityData;
use crate::error::Error;
use crate::error::refused;
use crate::event::Event;
use crate::store::SavedPair;

impl Driver {
    pub(crate) fn on_session(&mut self, friend: i64, event: ClientEvent) {
        match event {
            ClientEvent::Welcome(w) => self.welcomed(friend, w.host_challenge),
            ClientEvent::WelcomeRejected(WelcomeError::HostAddressNotDelegated) => {
                self.not_delegated(friend);
            }
            ClientEvent::WelcomeRejected(e) => {
                if let Some(c) = self.move_on(friend) {
                    return self.move_rejected(friend, c, &e);
                }
                if let Some(c) = self.saved_rejected(friend) {
                    self.emit(Event::Warning(format!(
                        "the host's welcome failed verification ({e}); the community stays \
                         saved and is tried again after a restart"
                    )));
                    return self.emit(Event::Disconnected(c));
                }
                if let Some(link) = self.links.remove(&friend) {
                    let _ = self.sx.remove_friend(friend);
                    if let Some(p) = link.purpose {
                        fail(p, Error::HostRejected(e.to_string()));
                    }
                    fail_waiters(link.waiters, || Error::HostRejected(e.to_string()));
                }
            }
            ClientEvent::Response(r) => self.answered(friend, r),
            ClientEvent::GaveUp { request_id, kind } => {
                self.rate_gave_up(&request_id);
                if let Some(pending) = self.outbox_waiter(friend, &request_id) {
                    return self.outbox_fail(pending, "no answer from the host for a day".into());
                }
                if kind == "session.hello"
                    && let Some(c) = self.move_on(friend)
                {
                    return self.move_retry(c);
                }
                if let Some(w) = self
                    .links
                    .get_mut(&friend)
                    .and_then(|l| l.waiters.remove(&request_id))
                {
                    let mut one = std::collections::HashMap::new();
                    one.insert(request_id, w);
                    fail_waiters(one, || Error::Timeout(kind));
                }
            }
            ClientEvent::Event(e) => self.on_event(friend, *e),
            ClientEvent::ResyncRequired { stream, channel_id } => {
                self.resync_required(friend, stream, channel_id);
            }
            ClientEvent::Retrying {
                request_id,
                kind,
                error,
                retry_at_ms,
            } => {
                let pending = self.outbox_pending(friend, &request_id);
                if let Some(pending) = pending {
                    self.outbox_retrying(pending, &error, retry_at_ms);
                }
                self.rate_refused(friend, &request_id, kind, &error, retry_at_ms, pending);
            }
            ClientEvent::Gap(_) => {}
            ClientEvent::ProtocolError(ProtocolError::UncorrelatedError(e)) => {
                self.uncorrelated(friend, &e);
            }
            // Before the welcome: what the host sent while this client was away, which it
            // says again once the session is up.
            ClientEvent::ProtocolError(ProtocolError::NotReady) => {}
            ClientEvent::ProtocolError(_) => {
                self.emit(Event::Warning(
                    "ignored a malformed message from the host".into(),
                ));
            }
        }
    }

    /// A saved community's welcome failed verification (a delegation that expired, which the
    /// host then no longer offers, or a pair that does not verify): its session stops, but the
    /// connection and the saved state stay, so a later restart tries again once the owner has
    /// fixed it. Returns the community; `None` for a join or a creation, which fail as before.
    fn saved_rejected(&mut self, friend: i64) -> Option<CommunityId> {
        let link = self.links.get(&friend)?;
        let community = link.community?;
        if !matches!(link.purpose, None | Some(Purpose::Resume)) {
            return None;
        }
        let link = self.links.remove(&friend)?;
        fail_waiters(link.waiters, || Error::HostRejected("the welcome".into()));
        Some(community)
    }

    /// The first welcome on a connection sends its purpose; a later one (the host restarted,
    /// or this client did) reloads the cache.
    fn welcomed(&mut self, friend: i64, challenge: zaun_community_protocol::ids::Challenge) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        if let Some(pair) = link.session.community() {
            link.accepted = Some(pair.state().clone());
            link.pair = Some(Box::new(pair.clone()));
        }
        // The welcome's incarnation is saved with the cursors (§6.3); a new one dropped them.
        link.dirty = true;
        self.health_welcomed(friend);
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let community = link.community;
        self.keep_pair(friend);
        self.describe(friend);
        // typing: a new session (maybe a host whose clock is behind) starts its lists afresh.
        if let (Some(c), Ok(mut cache)) = (community, self.cache.lock())
            && let Some(data) = cache.get_mut(&c)
        {
            data.forget_typing();
        }
        self.presence_out.welcomed(friend);
        // Posts stored while away (or before a restart) go now, behind the catch-up.
        self.outbox_flush();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let sent = match link.purpose.take() {
            Some(Purpose::Join {
                link: inv,
                name,
                key,
                reply,
            }) => match member::redeem_body(&inv, &key, challenge, name.clone(), now) {
                Ok(body) => match link.session.send(&body, Some(inv.community_id), None, now) {
                    Ok(id) => {
                        // The snapshot goes right behind the redeem instead of after its answer:
                        // the host runs them in order, so they find the new binding.
                        link.loading = 0;
                        for part in [
                            SnapshotPart::Community,
                            SnapshotPart::Roles,
                            SnapshotPart::Channels,
                            SnapshotPart::Expressions,
                        ] {
                            if request_part(link, inv.community_id, part, None, now) {
                                link.loading += 1;
                            }
                        }
                        link.early_snapshot = link.loading > 0;
                        let resign = Resign::Join {
                            link: inv,
                            name,
                            challenge,
                        };
                        let resign = Some(resign);
                        Some((id, Waiter::Joined { key, reply, resign }))
                    }
                    Err(e) => {
                        let _ = reply.send(Err(Error::Protocol(e.to_string())));
                        None
                    }
                },
                Err(e) => {
                    let _ = reply.send(Err(Error::Protocol(e.to_string())));
                    None
                }
            },
            Some(Purpose::Create {
                host,
                name,
                display_name,
                root,
                recovery,
                key,
                reply,
            }) => {
                let made = owner::genesis(
                    &root,
                    &recovery.public_key(),
                    &key.public_key(),
                    DescriptorContent::new(name),
                    &host,
                    now,
                )
                .and_then(|g| {
                    owner::create_body(&g, &key, challenge, display_name.clone(), now)
                        .map(|body| (body, genesis_pair(&g, now), g))
                });
                match made {
                    Ok((body, pair, g)) => {
                        match link.session.send(&body, Some(g.community_id()), None, now) {
                            Ok(id) => {
                                // The host runs them in order: the snapshot goes right behind.
                                link.session
                                    .hold_pair((g.descriptor.to_json(), g.delegation.to_json()));
                                link.loading = 0;
                                for part in [
                                    SnapshotPart::Community,
                                    SnapshotPart::Roles,
                                    SnapshotPart::Channels,
                                    SnapshotPart::Expressions,
                                ] {
                                    if request_part(link, g.community_id(), part, None, now) {
                                        link.loading += 1;
                                    }
                                }
                                link.early_snapshot = link.loading > 0;
                                Some((
                                    id,
                                    Waiter::Created {
                                        root,
                                        recovery,
                                        key,
                                        pair,
                                        reply,
                                        resign: Some(Resign::Create {
                                            genesis: Box::new(g),
                                            display_name,
                                            challenge,
                                        }),
                                    },
                                ))
                            }
                            Err(e) => {
                                let _ = reply.send(Err(Error::Protocol(e.to_string())));
                                None
                            }
                        }
                    }
                    Err(e) => {
                        let _ = reply.send(Err(Error::Protocol(e.to_string())));
                        None
                    }
                }
            }
            Some(Purpose::Move(c)) => return self.move_welcomed(friend, c),
            Some(Purpose::Resume) | None => {
                if link.community.is_some() && link.session.binding().is_none() {
                    // Removed while away (zaun-host 0.4.1): `member.removed` follows.
                    link.unbound = true;
                    return;
                }
                // Unless it went behind the hello already.
                let early = std::mem::take(&mut link.early_snapshot);
                self.note_host(friend);
                if !early {
                    self.snapshot(friend);
                }
                return;
            }
        };
        if let Some((id, waiter)) = sent {
            link.waiters.insert(id, waiter);
        }
    }

    fn answered(&mut self, friend: i64, r: Response) {
        self.rate_answered(friend, &r);
        let Some(waiter) = self
            .links
            .get_mut(&friend)
            .and_then(|l| l.waiters.remove(&r.request_id))
        else {
            return;
        };
        let Some(waiter) = self.resigned(friend, waiter, &r) else {
            return;
        };
        match waiter {
            Waiter::Outbox(pending) => self.outbox_answered(pending, &r),
            Waiter::User(tx) => {
                // The host tells the leaver nothing: a successful leave ends it here.
                let left = r.kind == <community::Leave as Body>::NAME && r.result.is_ok();
                let _ = tx.send(Ok(r));
                if left && let Some(c) = self.links.get(&friend).and_then(|l| l.community) {
                    self.removed(c, RemovalReason::Left);
                }
            }
            Waiter::Joined { key, reply, .. } => {
                let result = r
                    .decode::<invite::Redeem>()
                    .map_err(|e| refused("invite.redeem", e))
                    .and_then(|a| {
                        self.bound(
                            friend,
                            a.community_id,
                            a.member_id,
                            false,
                            &[("member.key", &key)],
                        )
                    });
                let _ = reply.send(result);
            }
            Waiter::Created {
                root,
                recovery,
                key,
                pair,
                reply,
                ..
            } => {
                if let Some(link) = self.links.get_mut(&friend)
                    && let Some(pair) = pair
                {
                    link.accepted = Some(pair.state().clone());
                    link.pair = Some(pair);
                }
                let result = r
                    .decode::<community::Create>()
                    .map_err(|e| refused("community.create", e))
                    .and_then(|c| {
                        let keys = [
                            (crate::owner::ROOT, &root),
                            (crate::owner::RECOVERY, &*recovery),
                            ("member.key", &key),
                        ];
                        self.bound(friend, c.community_id, c.member_id, true, &keys)
                    });
                let _ = reply.send(result);
            }
            Waiter::Snapshot(part) => self.snapshot_page(friend, part, &r),
            Waiter::Apps(part) => self.apps_page(friend, part, &r),
            Waiter::Presences(first) => self.presences_page(friend, first, &r),
            Waiter::Reauth(c) => self.reauthed(friend, c, &r),
            Waiter::HandOff {
                community,
                host,
                made,
                reply,
            } => self.handed_off(community, host, *made, &reply, &r),
            Waiter::Recover(r0) => self.recovered(friend, *r0, &r),
            Waiter::E2ee(w) => self.e2ee_answer(friend, w, &r),
        }
    }

    /// A join or a creation refused for its registration while the session has since seen a
    /// newer challenge (a host before 0.2.1 gave a resent hello one): signs again over that
    /// one and sends a new request, once. Returns the waiter when nothing was resent.
    fn resigned(&mut self, friend: i64, waiter: Waiter, r: &Response) -> Option<Waiter> {
        let stale = matches!(&r.result, Err(e) if e.code == ErrorCode::InvalidSignature
            && e.extras.object.as_deref() == Some("registration"));
        let now = self.now();
        let link = self.links.get_mut(&friend);
        let (Some(link), true) = (link, stale) else {
            return Some(waiter);
        };
        let Some(newest) = link.session.host_challenge() else {
            return Some(waiter);
        };
        match waiter {
            Waiter::Joined {
                key,
                reply,
                resign:
                    Some(Resign::Join {
                        link: inv,
                        name,
                        challenge,
                    }),
            } if challenge != newest => {
                let sent = member::redeem_body(&inv, &key, newest, name, now)
                    .ok()
                    .and_then(|b| {
                        link.session
                            .send(&b, Some(inv.community_id), None, now)
                            .ok()
                    });
                let waiter = Waiter::Joined {
                    key,
                    reply,
                    resign: None,
                };
                resent(link, sent, waiter)
            }
            Waiter::Created {
                root,
                recovery,
                key,
                pair,
                reply,
                resign:
                    Some(Resign::Create {
                        genesis,
                        display_name,
                        challenge,
                    }),
            } if challenge != newest => {
                let sent = owner::create_body(&genesis, &key, newest, display_name, now)
                    .ok()
                    .and_then(|b| {
                        let c = Some(genesis.community_id());
                        link.session.send(&b, c, None, now).ok()
                    });
                let waiter = Waiter::Created {
                    root,
                    recovery,
                    key,
                    pair,
                    reply,
                    resign: None,
                };
                resent(link, sent, waiter)
            }
            w => Some(w),
        }
    }

    /// Writes the verified pair to `pair.json` when it changed, so the next start's hello can
    /// name it and the welcome leave it out (§6.2).
    pub(crate) fn keep_pair(&mut self, friend: i64) {
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let (Some(community), Some(pair)) = (link.community, link.pair.as_deref()) else {
            return;
        };
        let rotations = pair.chain().links();
        let key = (pair.state().descriptor_hash, rotations.len());
        if link.pair_saved == Some(key) {
            return;
        }
        let saved = SavedPair {
            descriptor: pair.descriptor().to_json(),
            delegation: pair.delegation().to_json(),
            rotations: rotations.to_vec(),
        };
        match self.store.save_pair(&community, &saved) {
            Ok(()) => link.pair_saved = Some(key),
            Err(e) => self.emit(Event::Warning(e.to_string())),
        }
    }

    /// Copies the community's name and description from the verified descriptor into the cache.
    pub(crate) fn describe(&self, friend: i64) {
        let Some(link) = self.links.get(&friend) else {
            return;
        };
        let (Some(community), Some(pair)) = (link.community, link.pair.as_deref()) else {
            return;
        };
        let d = pair.descriptor().object();
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            c.name.clone_from(&d.name);
            c.description.clone_from(&d.description);
        }
    }

    /// A join or a creation succeeded: keys and state saved, cache made, snapshot asked for.
    pub(crate) fn bound(
        &mut self,
        friend: i64,
        community: CommunityId,
        me: MemberId,
        owner: bool,
        keys: &[(&str, &zaun_community_protocol::crypto::SecretKey)],
    ) -> crate::Result<CommunityId> {
        // An earlier membership's leftovers (left, or removed while away) would block the
        // keys; the host has just accepted this one in their place.
        self.supersede(community, friend);
        for (name, key) in keys {
            self.store.create_key(&community, name, key)?;
        }
        if let Some(link) = self.links.get_mut(&friend) {
            link.community = Some(community);
            link.deadline_ms = None;
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(community, CommunityData::new(community, me, owner));
        }
        self.keep_pair(friend);
        self.describe(friend);
        self.note_host(friend);
        self.save(friend);
        let early = self
            .links
            .get_mut(&friend)
            .is_some_and(|l| std::mem::take(&mut l.early_snapshot));
        if !early {
            self.snapshot(friend);
        }
        Ok(community)
    }

    /// Copies what the host's last welcome said about attachments, capabilities, voice
    /// (`mesh_max`, `ice_policy`) and expression limits into the cache.
    pub(crate) fn note_host(&mut self, friend: i64) {
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        let welcome = link.session.welcome();
        let offer = welcome.and_then(|w| w.attachments.clone());
        let capabilities = welcome.map(|w| w.capabilities.clone()).unwrap_or_default();
        let voice = welcome.and_then(|w| w.voice.as_ref());
        let challenge = welcome.map(|w| w.host_challenge);
        let expressions = challenge.and_then(|c| link.welcome_peek.limits(&c));
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            c.attachments = offer;
            c.capabilities = capabilities;
            c.set_host_voice(voice);
            c.expression_limits = expressions;
        }
        self.rate_welcomed(friend);
    }

    /// Asks for the community, roles and channels parts; `Ready` follows the last page.
    pub(crate) fn snapshot(&mut self, friend: i64) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        link.loading = 0;
        link.resync.start();
        for part in [
            SnapshotPart::Community,
            SnapshotPart::Roles,
            SnapshotPart::Channels,
            SnapshotPart::Expressions,
        ] {
            if request_part(link, community, part, None, now) {
                link.loading += 1;
            }
        }
    }
}

/// Files `waiter` under the resent request, or returns it when nothing could be sent.
fn resent(
    link: &mut super::state::Link,
    sent: Option<RequestId>,
    waiter: Waiter,
) -> Option<Waiter> {
    match sent {
        Some(id) => {
            link.waiters.insert(id, waiter);
            None
        }
        None => Some(waiter),
    }
}

/// The genesis pair as a verifier sees it: a creator's session is unbound at its welcome, so
/// it never verified one, and a hand-off or a descriptor update starts from this.
fn genesis_pair(g: &owner::Genesis, now: u64) -> Option<Box<ValidPair>> {
    let c = g.community_id();
    let (d, l) = (g.descriptor.to_json(), g.delegation.to_json());
    validate_pair(&c, &d, &l, &[], None, now).ok().map(Box::new)
}

pub(crate) fn snapshot_body(
    part: SnapshotPart,
    after: Option<zaun_community_protocol::command::sync::PageCursor>,
) -> zaun_community_protocol::command::sync::Snapshot {
    zaun_community_protocol::command::sync::Snapshot {
        part,
        after,
        limit: None,
        rev: None,
    }
}

pub(crate) fn request_part(
    link: &mut super::state::Link,
    community: CommunityId,
    part: SnapshotPart,
    after: Option<zaun_community_protocol::command::sync::PageCursor>,
    now: u64,
) -> bool {
    let body = snapshot_body(part, after);
    match link.session.send(&body, Some(community), None, now) {
        Ok(id) => {
            link.waiters.insert(id, Waiter::Snapshot(part));
            true
        }
        Err(_) => false,
    }
}
