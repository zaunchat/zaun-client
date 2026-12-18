//! New connections: a join or a creation dials the host, and the host's acceptance opens a
//! session. Also commands, closures and deadlines.

use zaun_community_protocol::client::member::generate_member_key;
use zaun_community_protocol::client::{
    Dialled, ExpectedHost, Session, SessionConfig, SessionState,
};
use zaun_community_protocol::command::sync::SnapshotPart;

use super::answers::snapshot_body;
use super::run::Driver;
use super::state::{Delivery, Link, Pending, Purpose, Request, Waiter};
use crate::budget::TEXT_BUDGET;
use crate::error::Error;

pub(crate) fn session(host: ExpectedHost, config: impl FnOnce(&mut SessionConfig)) -> Session {
    Session::new(session_config(host, config))
}

/// Every session's configuration: this client's text budget and the capabilities it offers in
/// `session.hello` (the protocol's, `frag`, `ack.prompt`, `push.hold`, `activity.counts`,
/// `profiles.extended` and `interaction.options`,
/// plus `embeds` and `members.lazy`),
/// then `config`'s changes.
pub(super) fn session_config(
    host: ExpectedHost,
    config: impl FnOnce(&mut SessionConfig),
) -> SessionConfig {
    let mut c = SessionConfig::new(host, None);
    c.text_budget = TEXT_BUDGET;
    for cap in crate::embed::CAPABILITIES
        .iter()
        .chain([&crate::lazy::CAPABILITY])
    {
        if !c.capabilities.iter().any(|have| have == cap) {
            c.capabilities.push((*cap).to_owned());
        }
    }
    config(&mut c);
    c
}

/// The address a connection was dialled at, as the session checks it; an unknown one refuses
/// every welcome that proves a community (specification §4.2 field 5).
pub(crate) fn dialled(address: Option<&str>) -> Dialled {
    address.map_or(Dialled::Unknown, |a| Dialled::Address(a.to_owned()))
}

impl Driver {
    pub(crate) fn on_request(&mut self, request: Request) {
        match request {
            Request::Join { link, name, reply } => {
                if let Some(why) = self.join_refused(link.community_id) {
                    let _ = reply.send(Err(Error::Protocol(why.into())));
                    return;
                }
                let address = link.host_address.clone();
                let Ok(key) = generate_member_key() else {
                    let _ = reply.send(Err(Error::Protocol("no randomness".into())));
                    return;
                };
                self.dial(
                    &address,
                    Purpose::Join {
                        link,
                        name,
                        key,
                        reply,
                    },
                );
            }
            Request::Create {
                host,
                name,
                display_name,
                root,
                recovery,
                reply,
            } => {
                let Some(address) = host.addresses.first().cloned() else {
                    let _ = reply.send(Err(Error::Protocol("the host has no address".into())));
                    return;
                };
                let Ok(key) = generate_member_key() else {
                    let _ = reply.send(Err(Error::Protocol("no randomness".into())));
                    return;
                };
                let purpose = Purpose::Create {
                    host,
                    name,
                    display_name,
                    root,
                    recovery: Box::new(recovery),
                    key,
                    reply,
                };
                self.dial(&address, purpose);
            }
            Request::Command {
                community,
                kind,
                channel,
                send,
                reply,
            } => self.command(community, kind, channel, send, reply),
            Request::Upload {
                community,
                id,
                staged,
                progress,
                reply,
            } => self.upload(community, id, staged, progress, reply),
            Request::Expect {
                community,
                attachment,
                dest,
                reply,
            } => self.expect(community, *attachment, Delivery::File { dest, reply }),
            Request::ExpectImage {
                community,
                sha3,
                size,
                reply,
            } => self.expect_image(community, sha3, size, reply),
            Request::ForgetImage(sha3) => {
                self.images.remove(&sha3);
            }
            Request::ExpectStream {
                community,
                attachment,
                reply,
            } => self.expect(community, *attachment, Delivery::Stream(reply)),
            Request::RelayUpload {
                name,
                staged,
                deadline_ms,
                plan,
                progress,
                reply,
            } => self.relay_upload(name, staged, (deadline_ms, plan), progress, reply),
            Request::ForgetRelay(name) => self.forget_relay(&name),
            Request::Reclaim(file) => self.reclaim(
                simplex_client::types::model::SenderDescription::new(file.description.clone()),
                file.expires_at
                    .map(|ms| i64::try_from(ms / 1_000).unwrap_or(i64::MAX)),
            ),
            Request::Forget(id) => self.forget(id),
            Request::Follow {
                community,
                host,
                reply,
            } => self.follow(community, host, reply),
            Request::HandOff {
                community,
                host,
                root,
                reply,
            } => self.hand_off(community, &host, &root, reply),
            Request::Recover {
                community,
                recovery,
                reply,
            } => self.recover_root(community, recovery, reply),
            Request::Pin {
                community,
                member,
                hash,
                reply,
            } => {
                let _ = reply.send(self.pin(community, member, hash));
            }
            Request::Typing { community, channel } => self.typing(community, channel),
            Request::StopTyping { community, channel } => self.stop_typing(community, channel),
            Request::Viewing { community, channel } => self.set_viewing(community, channel),
            Request::Presence { status, activity } => self.set_presence(status, activity),
            Request::Post {
                prepared,
                post,
                created,
            } => self.outbox_add(&prepared, post, created),
            Request::RetryPost { pending, reply } => {
                let _ = reply.send(self.outbox_retry(pending));
            }
            Request::DiscardPost { pending, reply } => {
                let _ = reply.send(self.outbox_discard(pending));
            }
            Request::Repair { community, reply } => {
                let _ = reply.send(self.repair_now(community));
            }
            Request::Details { community, reply } => {
                let _ = reply.send(self.details(community));
            }
            Request::Emit(e) => self.emit(e),
            Request::DmAsk {
                community,
                member,
                note,
                persona,
                reply,
            } => self.send_dm_request(community, member, note, persona, reply),
            Request::DmAccept {
                community,
                request,
                persona,
                reply,
            } => self.accept_dm_request(community, request, persona, reply),
            Request::ContactLink { persona, reply } => self.contact_link(persona, reply),
            Request::OpenContactLink {
                link,
                persona,
                reply,
            } => self.open_contact_link(&link, persona, reply),
            Request::ContactAccept {
                request,
                persona,
                reply,
            } => self.accept_contact_request(request, persona, reply),
            Request::Stop => {}
        }
    }

    /// Asks SimpleX to connect to a host address; the next new friend is that host.
    pub(crate) fn dial(&mut self, address: &str, purpose: Purpose) {
        if self.pending.is_some() {
            fail(
                purpose,
                Error::Protocol("another join is in progress".into()),
            );
            return;
        }
        // Always a new connection: each community is its own session with the host, and a
        // second community on a host this client knows would otherwise get no connection.
        // Always incognito: each connection shows a random profile of its own, never the
        // user's, so a host (or whoever answers its address) cannot link communities.
        if let Err(e) = self.sx.connect_new_incognito(address) {
            fail(purpose, Error::Simplex(e));
            return;
        }
        let deadline_ms = self.now() + self.join_timeout_ms;
        self.pending = Some(Pending {
            purpose,
            deadline_ms,
            address: address.to_owned(),
        });
    }

    pub(crate) fn opened(&mut self, friend: i64, pq: bool) {
        if self.links.contains_key(&friend) {
            return self.changed(friend, pq);
        }
        let Some(pending) = self.pending.take() else {
            // A new host that accepted after its dial timed out: a waiting move takes it, and
            // the welcome still has to prove that host's key.
            if pq && let Some(c) = self.unconnected_move() {
                let deadline = self.now() + self.join_timeout_ms;
                self.move_opened(friend, c, deadline);
            }
            return;
        };
        if !pq {
            let _ = self.sx.remove_friend(friend);
            if let Purpose::Move(c) = pending.purpose {
                self.emit(crate::event::Event::Warning(
                    "the new host's connection is not post-quantum; refused".into(),
                ));
                return self.move_retry(c);
            }
            return fail(pending.purpose, Error::NotPostQuantum);
        }
        let dialled = Dialled::Address(pending.address.clone());
        let session = match &pending.purpose {
            Purpose::Join { link, .. } => session(ExpectedHost::Id(link.host_id), |c| {
                c.community_id = Some(link.community_id);
                c.dialled = dialled;
            }),
            Purpose::Create { host, .. } => {
                session(ExpectedHost::Key(host.public_key.clone()), |c| {
                    c.dialled = dialled;
                })
            }
            Purpose::Resume => return,
            Purpose::Move(c) => return self.move_opened(friend, *c, pending.deadline_ms),
        };
        let mut link = Link::new(friend, session, Some(pending.purpose));
        link.address = Some(pending.address);
        link.deadline_ms = Some(pending.deadline_ms);
        self.hello(&mut link);
        self.links.insert(friend, link);
    }

    pub(crate) fn hello(&self, link: &mut Link) {
        let now = self.now();
        if link.community.is_some() {
            link.health.waiting_since.get_or_insert(now);
        }
        if link.session.hello(now).is_err() {
            self.emit(crate::event::Event::Warning(
                "session.hello could not be sent".into(),
            ));
            return;
        }
        // A bound connection coming back asks for the snapshot right behind the hello
        // (specification §6.3 "Pipelined resumption"); its answers count once the welcome
        // verified.
        let resuming = matches!(link.purpose, Some(Purpose::Resume) | None);
        if resuming && link.community.is_some() && link.session.binding().is_some() {
            link.loading = 0;
            for part in [
                SnapshotPart::Community,
                SnapshotPart::Roles,
                SnapshotPart::Channels,
                SnapshotPart::Expressions,
            ] {
                // The catalogue names the revision held, so an unchanged one is an empty page.
                let mut body = snapshot_body(part, None);
                if part == SnapshotPart::Expressions {
                    body.rev = self.held_expressions_rev(link.community);
                }
                if let Ok(id) = link.session.send_behind_hello(&body, now) {
                    link.waiters.insert(id, Waiter::Snapshot(part));
                    link.loading += 1;
                }
            }
            link.early_snapshot = link.loading > 0;
        }
    }

    /// A connection that loses post-quantum protection (a ratchet re-sync) is kept but carries
    /// nothing until the KEM is on in both directions again (ADR-0017): its frames wait in the
    /// session's queue (at most [`PQ_HELD_TEXTS`]), resends pause, and frames from it are
    /// dropped. The agents' content-free `EREADY` exchange brings it back; if it is not back
    /// within [`PQ_WAIT_MS`] the connection is closed (`pq.rs`). A saved connection that
    /// becomes ready after a restart says hello then.
    pub(crate) fn changed(&mut self, friend: i64, pq: bool) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        if !pq {
            link.pq_off_since.get_or_insert(now);
            link.session.set_transport(false, now);
            return;
        }
        let was_off = link.pq_off_since.take().is_some();
        if was_off {
            link.session.set_transport(true, now);
        }
        if let Some(mut link) = self.links.remove(&friend) {
            if *link.session.state() == SessionState::Idle {
                self.hello(&mut link);
            }
            self.links.insert(friend, link);
        }
        // Back after a re-sync: a saved community still waiting says hello again now.
        if was_off {
            self.rehello(friend);
        }
    }

    pub(crate) fn closed(&mut self, friend: i64) {
        if let Some(c) = self.move_on(friend) {
            self.links.remove(&friend);
            return self.move_closed(c);
        }
        let Some(link) = self.links.remove(&friend) else {
            return;
        };
        if let Some(purpose) = link.purpose {
            fail(
                purpose,
                Error::Protocol("the host closed the connection".into()),
            );
        }
        fail_waiters(link.waiters, || Error::Closed);
        if let Some(community) = link.community {
            self.outbox_closed(community);
            self.rate_closed(community);
            crate::voice::end(&self.voice, community);
            self.emit(crate::event::Event::Disconnected(community));
        }
    }

    /// Fails a join that the host never accepted, or never answered, in time.
    pub(crate) fn expire(&mut self, now: u64) {
        if self.pending.as_ref().is_some_and(|p| now >= p.deadline_ms)
            && let Some(p) = self.pending.take()
        {
            if let Purpose::Move(c) = p.purpose {
                self.move_retry(c);
            } else {
                fail(
                    p.purpose,
                    Error::Timeout("the host to accept the connection"),
                );
            }
        }
        let late: Vec<i64> = self
            .links
            .values()
            .filter(|l| l.deadline_ms.is_some_and(|d| now >= d))
            .map(|l| l.friend)
            .collect();
        for friend in late {
            if let Some(link) = self.links.remove(&friend) {
                let _ = self.sx.remove_friend(friend);
                if let Some(Purpose::Move(c)) = link.purpose {
                    self.move_closed(c);
                } else if let Some(purpose) = link.purpose {
                    fail(purpose, Error::Timeout("the host's welcome"));
                }
                fail_waiters(link.waiters, || {
                    Error::Timeout("the host to admit this member")
                });
            }
        }
    }
}

/// How long a connection that lost post-quantum waits for it before it is closed.
pub(crate) const PQ_WAIT_MS: u64 = 60_000;
/// Texts held for a connection waiting for post-quantum, at most; the oldest go first.
pub(crate) const PQ_HELD_TEXTS: usize = 256;

pub(crate) fn fail(purpose: Purpose, error: Error) {
    match purpose {
        Purpose::Join { reply, .. } | Purpose::Create { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        Purpose::Resume | Purpose::Move(_) => {}
    }
}

pub(crate) fn fail_waiters(
    waiters: std::collections::HashMap<zaun_community_protocol::ids::RequestId, Waiter>,
    error: impl Fn() -> Error,
) {
    for (_, w) in waiters {
        match w {
            Waiter::User(tx) => {
                let _ = tx.send(Err(error()));
            }
            Waiter::Joined { reply, .. } | Waiter::Created { reply, .. } => {
                let _ = reply.send(Err(error()));
            }
            Waiter::HandOff { reply, .. } => {
                let _ = reply.send(Err(error()));
            }
            Waiter::Recover(r) => {
                let _ = r.reply.send(Err(error()));
            }
            Waiter::Snapshot(_)
            | Waiter::Apps(_)
            | Waiter::Presences(_)
            | Waiter::Reauth(_)
            | Waiter::Outbox(_)
            | Waiter::E2ee(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use zaun_community_protocol::ids::HostId;

    use super::*;

    #[test]
    fn the_hello_offers_embeds_and_lazy_members_beside_the_protocols_own_capabilities() {
        let c = session_config(ExpectedHost::Id(HostId::from_bytes([7; 32])), |_| {});
        assert_eq!(
            c.capabilities,
            [
                "frag",
                "ack.prompt",
                "push.hold",
                "activity.counts",
                "profiles.extended",
                "interaction.options",
                "dms.members",
                "embeds",
                "members.lazy"
            ]
        );
    }
}
