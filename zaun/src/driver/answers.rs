//! Session outcomes: the welcome starts a join, a creation or a resume; responses reach their
//! waiters; a join's answer saves the community.

use zaun_community_protocol::client::owner::{self, DescriptorContent};
use zaun_community_protocol::client::{ClientEvent, Response, member};
use zaun_community_protocol::command::sync::SnapshotPart;
use zaun_community_protocol::command::{community, invite};
use zaun_community_protocol::ids::{CommunityId, MemberId};
use zaun_community_protocol::signed::{ValidPair, validate_pair};

use super::connect::{fail, fail_waiters};
use super::run::Driver;
use super::state::{Purpose, Waiter};
use crate::cache::CommunityData;
use crate::error::Error;
use crate::error::refused;
use crate::event::Event;

impl Driver {
    pub(crate) fn on_session(&mut self, friend: i64, event: ClientEvent) {
        match event {
            ClientEvent::Welcome(w) => self.welcomed(friend, w.host_challenge),
            ClientEvent::WelcomeRejected(e) => {
                if let Some(c) = self.move_on(friend) {
                    return self.move_rejected(friend, c, &e);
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
            ClientEvent::ResyncRequired { stream, .. } => {
                if stream == zaun_community_protocol::command::object::Stream::Member {
                    self.snapshot(friend);
                }
            }
            ClientEvent::Retrying { .. } | ClientEvent::Gap(_) => {}
            ClientEvent::ProtocolError(_) => {
                self.emit(Event::Warning(
                    "ignored a malformed message from the host".into(),
                ));
            }
        }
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
        self.describe(friend);
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let sent = match link.purpose.take() {
            Some(Purpose::Join {
                link: inv,
                name,
                key,
                reply,
            }) => match member::redeem_body(&inv, &key, challenge, name, now) {
                Ok(body) => match link.session.send(&body, Some(inv.community_id), None, now) {
                    Ok(id) => Some((id, Waiter::Joined { key, reply })),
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
                key,
                reply,
            }) => {
                let made = owner::genesis(
                    &root,
                    &key.public_key(),
                    DescriptorContent::new(name),
                    &host,
                    now,
                )
                .and_then(|g| {
                    owner::create_body(&g, &key, challenge, display_name, now)
                        .map(|body| (g.community_id(), body, genesis_pair(&g, now)))
                });
                match made {
                    Ok((cid, body, pair)) => match link.session.send(&body, Some(cid), None, now) {
                        Ok(id) => Some((
                            id,
                            Waiter::Created {
                                root,
                                key,
                                pair,
                                reply,
                            },
                        )),
                        Err(e) => {
                            let _ = reply.send(Err(Error::Protocol(e.to_string())));
                            None
                        }
                    },
                    Err(e) => {
                        let _ = reply.send(Err(Error::Protocol(e.to_string())));
                        None
                    }
                }
            }
            Some(Purpose::Move(c)) => return self.move_welcomed(friend, c),
            Some(Purpose::Resume) | None => {
                self.note_host(friend);
                self.snapshot(friend);
                return;
            }
        };
        if let Some((id, waiter)) = sent {
            link.waiters.insert(id, waiter);
        }
    }

    fn answered(&mut self, friend: i64, r: Response) {
        let Some(waiter) = self
            .links
            .get_mut(&friend)
            .and_then(|l| l.waiters.remove(&r.request_id))
        else {
            return;
        };
        match waiter {
            Waiter::User(tx) => {
                let _ = tx.send(Ok(r));
            }
            Waiter::Joined { key, reply } => {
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
                key,
                pair,
                reply,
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
                        let keys = [("root.key", &root), ("member.key", &key)];
                        self.bound(friend, c.community_id, c.member_id, true, &keys)
                    });
                let _ = reply.send(result);
            }
            Waiter::Snapshot(part) => self.snapshot_page(friend, part, &r),
            Waiter::Reauth(c) => self.reauthed(friend, c, &r),
            Waiter::HandOff {
                community,
                host,
                made,
                reply,
            } => self.handed_off(community, host, *made, &reply, &r),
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
    fn bound(
        &mut self,
        friend: i64,
        community: CommunityId,
        me: MemberId,
        owner: bool,
        keys: &[(&str, &zaun_community_protocol::crypto::SecretKey)],
    ) -> crate::Result<CommunityId> {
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
        self.describe(friend);
        self.note_host(friend);
        self.save(friend);
        self.snapshot(friend);
        Ok(community)
    }

    /// Copies what the host's last welcome said about attachments and capabilities into the
    /// cache.
    pub(crate) fn note_host(&self, friend: i64) {
        let Some(link) = self.links.get(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        let welcome = link.session.welcome();
        let offer = welcome.and_then(|w| w.attachments.clone());
        let capabilities = welcome.map(|w| w.capabilities.clone()).unwrap_or_default();
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            c.attachments = offer;
            c.capabilities = capabilities;
        }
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
        for part in [
            SnapshotPart::Community,
            SnapshotPart::Roles,
            SnapshotPart::Channels,
        ] {
            if request_part(link, community, part, None, now) {
                link.loading += 1;
            }
        }
    }
}

/// The genesis pair as a verifier sees it: a creator's session is unbound at its welcome, so
/// it never verified one, and a hand-off or a descriptor update starts from this.
fn genesis_pair(g: &owner::Genesis, now: u64) -> Option<Box<ValidPair>> {
    let c = g.community_id();
    let (d, l) = (g.descriptor.to_json(), g.delegation.to_json());
    validate_pair(&c, &d, &l, &[], None, now).ok().map(Box::new)
}

pub(crate) fn request_part(
    link: &mut super::state::Link,
    community: CommunityId,
    part: SnapshotPart,
    after: Option<zaun_community_protocol::command::sync::PageCursor>,
    now: u64,
) -> bool {
    let body = zaun_community_protocol::command::sync::Snapshot {
        part,
        after,
        limit: None,
    };
    match link.session.send(&body, Some(community), None, now) {
        Ok(id) => {
            link.waiters.insert(id, Waiter::Snapshot(part));
            true
        }
        Err(_) => false,
    }
}
