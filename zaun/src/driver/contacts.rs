//! Direct messages between people (`crate::contacts`, ADR-0025) in the driver: sending and
//! answering requests, the requester joining the answer, one-time links, and what SimpleX says
//! about contacts.
//!
//! Every invitation this client makes goes through [`DmState::invites`], one at a time: SimpleX
//! makes one invitation at a time and names none of them, so the first link it reports is the
//! first one asked for.

use std::collections::{HashMap, VecDeque};

use crossbeam_channel::Sender;
use simplex_client::types::Request as SxRequest;
use simplex_client::types::model::{Friend, FriendRequest, Persona};
use zaun_community_protocol::b64;
use zaun_community_protocol::client::Response;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::command::dm_request::{Accept, DmRequest, Send as RequestSend};
use zaun_community_protocol::command::object::Opaque;
use zaun_community_protocol::event::{DmRequestAccepted, DmRequestClosed};
use zaun_community_protocol::ids::{CommunityId, DmRequestId, MemberId};

use super::run::Driver;
use super::state::SendFn;
use crate::contacts::{self, ContactOrigin, Kept};
use crate::error::{Error, Result};
use crate::event::Event;

/// How long an invitation may take to be made before its asker is told it failed.
const INVITE_WAIT_MS: u64 = 60_000;

/// What an invitation being made is for.
pub(crate) enum InviteFor {
    /// Answering a request: seal the link and send `dm.request.accept`.
    Answer {
        community: CommunityId,
        request: Box<DmRequest>,
        reply: Sender<Result<Response>>,
    },
    /// A one-time link for the user to share.
    Link(Sender<Result<String>>),
}

struct Asked {
    persona: Persona,
    what: InviteFor,
    since_ms: Option<u64>,
}

/// The driver's direct-message state.
#[derive(Default)]
pub(crate) struct DmState {
    /// Invitations asked for, the first being made.
    invites: VecDeque<Asked>,
    /// Requests this member made, by id: to whom (to forget the kept key when one ends).
    outgoing: HashMap<DmRequestId, (CommunityId, MemberId)>,
}

impl Driver {
    fn member_of(&self, community: CommunityId) -> Option<MemberId> {
        self.cache.lock().ok()?.get(&community).map(|c| c.me)
    }

    fn pins_of(&self, community: CommunityId) -> crate::pins::PinMap {
        self.pins
            .lock()
            .ok()
            .and_then(|b| b.get(&community).cloned())
            .unwrap_or_default()
    }

    /// `Request::DmAsk`: makes the request's key, keeps it with `persona` and sends
    /// `dm.request.send`; the answer is the host's.
    pub(crate) fn send_dm_request(
        &mut self,
        community: CommunityId,
        member: MemberId,
        note: Option<String>,
        persona: Persona,
        reply: Sender<Result<Response>>,
    ) {
        let prepared = (|| {
            let me = self.member_of(community).ok_or(Error::UnknownCommunity)?;
            let key = self.store.load_key(&community, "member.key")?;
            let p = contacts::prepare(&key, community, me, member)?;
            let kept = Kept {
                to: member,
                seed: b64::encode(p.key.seed()),
                persona,
            };
            let bytes = serde_json::to_vec(&kept).map_err(|e| Error::Protocol(e.to_string()))?;
            self.store
                .put_private(&community, &kept_name(member), &bytes)?;
            Ok::<_, Error>(RequestSend {
                member_id: member,
                note,
                kem_pk: Opaque(p.key.public_key().to_vec()),
                sig: Opaque(p.sig),
            })
        })();
        match prepared {
            Ok(body) => {
                let send: SendFn =
                    Box::new(move |s, now| s.send(&body, Some(community), None, now));
                self.command(community, RequestSend::NAME, None, send, reply);
            }
            Err(e) => {
                let _ = reply.send(Err(e));
            }
        }
    }

    /// `Request::DmAccept`: checks the request, then asks for an invitation by
    /// `persona` to answer it with.
    pub(crate) fn accept_dm_request(
        &mut self,
        community: CommunityId,
        request: Box<DmRequest>,
        persona: Persona,
        reply: Sender<Result<Response>>,
    ) {
        if self.member_of(community) != Some(request.to) {
            let _ = reply.send(Err(Error::Protocol("not a request to this member".into())));
            return;
        }
        if let Err(e) = contacts::check_request(&self.pins_of(community), community, &request) {
            let _ = reply.send(Err(e));
            return;
        }
        let persona = contacts::labelled(
            persona,
            ContactOrigin::Request {
                community,
                member: request.from,
            },
        );
        self.ask_invite(
            persona,
            InviteFor::Answer {
                community,
                request,
                reply,
            },
        );
    }

    /// `Request::ContactLink`: a one-time link by `persona` for the user to share.
    pub(crate) fn contact_link(&mut self, persona: Persona, reply: Sender<Result<String>>) {
        let persona = contacts::labelled(persona, ContactOrigin::Link);
        self.ask_invite(persona, InviteFor::Link(reply));
    }

    /// `Request::OpenContactLink`: joins a link (one-time or an address) by `persona`.
    pub(crate) fn open_contact_link(
        &mut self,
        link: &str,
        persona: Persona,
        reply: Sender<Result<()>>,
    ) {
        let persona = contacts::labelled(persona, ContactOrigin::Link);
        let r = self
            .sx
            .request(SxRequest::ConnectNewAs {
                link: link.trim().to_owned(),
                persona,
            })
            .map_err(Error::Simplex);
        let _ = reply.send(r);
    }

    /// `Request::ContactAccept`: accepts a request through the user's address.
    pub(crate) fn accept_contact_request(
        &mut self,
        request: i64,
        persona: Persona,
        reply: Sender<Result<()>>,
    ) {
        let persona = contacts::labelled(persona, ContactOrigin::Address);
        let r = self
            .sx
            .request(SxRequest::AcceptAs { request, persona })
            .map_err(Error::Simplex);
        let _ = reply.send(r);
    }

    fn ask_invite(&mut self, persona: Persona, what: InviteFor) {
        self.dm.invites.push_back(Asked {
            persona,
            what,
            since_ms: None,
        });
        self.next_invite();
    }

    /// Asks SimpleX for the first waiting invitation, when none is being made.
    fn next_invite(&mut self) {
        let now = self.now();
        let Some(first) = self.dm.invites.front_mut() else {
            return;
        };
        if first.since_ms.is_some() {
            return;
        }
        first.since_ms = Some(now);
        let persona = first.persona.clone();
        if let Err(e) = self.sx.request(SxRequest::CreateInviteAs(persona)) {
            self.invite_failed(Error::Simplex(e));
        }
    }

    fn invite_failed(&mut self, e: Error) {
        if let Some(asked) = self.dm.invites.pop_front() {
            match asked.what {
                InviteFor::Answer { reply, .. } => {
                    let _ = reply.send(Err(e));
                }
                InviteFor::Link(reply) => {
                    let _ = reply.send(Err(e));
                }
            }
        }
        self.next_invite();
    }

    /// `Wire::Invite`: the invitation asked for first was made.
    pub(crate) fn invite_made(&mut self, link: String) {
        let Some(asked) = self.dm.invites.pop_front() else {
            return;
        };
        match asked.what {
            InviteFor::Link(reply) => {
                let _ = reply.send(Ok(link));
            }
            InviteFor::Answer {
                community,
                request,
                reply,
            } => {
                let sealed = self
                    .store
                    .load_key(&community, "member.key")
                    .and_then(|key| contacts::answer(&key, community, &request, &link));
                match sealed {
                    Ok(sealed) => {
                        let body = Accept {
                            request_id: request.request_id,
                            sealed_link: Opaque(sealed),
                        };
                        let send: SendFn =
                            Box::new(move |s, now| s.send(&body, Some(community), None, now));
                        self.command(community, Accept::NAME, None, send, reply);
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
        }
        self.next_invite();
    }

    /// A refusal from SimpleX: one of an invitation fails the invitation being made.
    pub(crate) fn invite_refused(&mut self, detail: &str) {
        let making = self
            .dm
            .invites
            .front()
            .is_some_and(|a| a.since_ms.is_some());
        if making && detail.starts_with("CreateInvite") {
            self.invite_failed(Error::Protocol(format!("SimpleX: {detail}")));
        }
    }

    /// The tick: an invitation that takes too long fails.
    pub(crate) fn dm_tick(&mut self) {
        let now = self.now();
        let late = self
            .dm
            .invites
            .front()
            .and_then(|a| a.since_ms)
            .is_some_and(|since| now.saturating_sub(since) > INVITE_WAIT_MS);
        if late {
            self.invite_failed(Error::Timeout("the invitation"));
        }
    }

    /// `dm.request.created`: told to the app; one this member made is noted.
    pub(crate) fn dm_request_created(&mut self, community: CommunityId, request: &DmRequest) {
        if self.member_of(community) == Some(request.from) {
            self.dm
                .outgoing
                .insert(request.request_id, (community, request.to));
        }
        self.emit(Event::DmRequestAdded {
            community,
            request: Box::new(request.clone()),
        });
    }

    /// `dm.request.accepted`: for a request this member made, open the answer and join it.
    pub(crate) fn dm_request_accepted(&mut self, community: CommunityId, a: &DmRequestAccepted) {
        let me = self.member_of(community);
        let other = if me == Some(a.from) { a.to } else { a.from };
        self.dm.outgoing.remove(&a.request_id);
        if let (Some(sealed), Some(to_key), true) = (&a.sealed_link, &a.to_key, me == Some(a.from))
        {
            let name = kept_name(a.to);
            // None kept: this answer was joined already (the event came again on a resume).
            let Some(kept) = self
                .store
                .get_private(&community, &name)
                .and_then(|b| serde_json::from_slice::<Kept>(&b).ok())
            else {
                return;
            };
            let joined = (|| {
                let link = contacts::open(
                    &self.pins_of(community),
                    community,
                    a.from,
                    &kept,
                    to_key.as_bytes(),
                    sealed.as_bytes(),
                )?;
                let persona = contacts::labelled(
                    kept.persona,
                    ContactOrigin::Request {
                        community,
                        member: a.to,
                    },
                );
                self.sx
                    .request(SxRequest::ConnectNewAs { link, persona })
                    .map_err(Error::Simplex)
            })();
            let _ = self.store.delete_private(&community, &name);
            if let Err(e) = joined {
                self.emit(Event::DmRequestFailed {
                    community,
                    request: a.request_id,
                    detail: e.to_string(),
                });
                return;
            }
        }
        self.emit(Event::DmRequestAccepted {
            community,
            request: a.request_id,
            member: other,
        });
    }

    /// `dm.request.closed`: a request this member made forgets its key.
    pub(crate) fn dm_request_closed(&mut self, community: CommunityId, c: &DmRequestClosed) {
        if let Some((cid, to)) = self.dm.outgoing.remove(&c.request_id)
            && cid == community
        {
            let _ = self.store.delete_private(&community, &kept_name(to));
        }
        self.emit(Event::DmRequestClosed {
            community,
            request: c.request_id,
            reason: c.reason,
        });
    }

    /// `Wire::Contact`.
    pub(crate) fn contact_told(&mut self, friend: Friend, removed: bool) {
        if removed {
            self.emit(Event::ContactRemoved(friend.id));
        } else {
            self.emit(Event::ContactChanged(Box::new(friend)));
        }
    }

    /// `Wire::Direct`: a contact's message is the app's; a host connection's goes on as before.
    pub(crate) fn direct_told(
        &mut self,
        message: Box<simplex_client::ChatMessage>,
        update: bool,
        rest: super::super::wire::Wire,
    ) {
        let simplex_client::ChatRef::Direct(friend) = message.chat else {
            return self.on_wire(rest);
        };
        if !self.links.contains_key(&friend) && self.is_contact(friend) {
            self.emit(Event::ContactMessage { message, update });
        } else {
            self.on_wire(rest);
        }
    }

    /// `Wire::AddressRequest`.
    pub(crate) fn address_request(&mut self, r: FriendRequest) {
        self.emit(Event::ContactRequest(r));
    }

    /// Whether SimpleX friend `id` is a contact Zaun made.
    fn is_contact(&self, id: i64) -> bool {
        crate::sx::friend_label(&self.sx, id).is_some_and(|l| contacts::is_contact(Some(&l)))
    }
}

/// The private file of the key kept for a request to `to` (one pending request per pair).
fn kept_name(to: MemberId) -> String {
    format!("dm-request.{}", b64::encode(to.as_bytes()))
}
