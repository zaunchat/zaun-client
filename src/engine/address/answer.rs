//! Accept and Reject: accepting joins the requester's invitation with our profile and makes them a friend that turns ready on `CON`; rejecting forgets the request and tells no one (Commands.hs `APIAcceptContact`, `APIRejectContact`).

use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;
use crate::engine::profile::{As, Worn, conn_info, split};
use crate::engine::records::{ConnKind, ConnRecord, FriendRecord, RequestRecord, keys};

/// Every connection this engine makes is post-quantum.
const PQ: bool = true;

impl<A: AgentPort> Engine<A> {
    pub(super) fn request_of(&self, id: i64) -> Result<RequestRecord> {
        let found = self.state.address.requests.get(&id);
        found
            .cloned()
            .ok_or_else(|| fail(Code::RequestFailed, "no such request"))
    }

    pub(crate) fn accept_request(&mut self, request: i64, as_: As) -> Result<()> {
        let req = self.request_of(request)?;
        if let Some(inv) = req.member.clone() {
            return self.accept_member_invite(req, inv);
        }
        let incognito = as_.resolve()?;
        self.accept_address_request(request, req, incognito)
            .map(|_| ())
    }

    /// A request through the address: the friend it makes, who knows the user by `incognito`
    /// when given (`APIAcceptContact` incognito).
    pub(crate) fn accept_address_request(
        &mut self,
        request: i64,
        req: RequestRecord,
        worn: Option<Worn>,
    ) -> Result<i64> {
        let me = worn
            .as_ref()
            .map_or_else(|| self.state.user.clone(), |w| w.user());
        let (incognito, incognito_picture, label) = split(worn);
        let ours = conn_info(&me)?;
        let conn = self
            .agent
            .accept_request(&mut self.store, &req.invitation, ours, PQ)?;
        let id = self.store.next_id(keys::FRIEND_SEQ)?;
        let mut f = FriendRecord::new(id, conn, self.clock.wall_ms());
        f.name = req.name;
        f.about = req.about;
        f.image = req.image;
        f.incognito = incognito;
        f.incognito_picture = incognito_picture;
        f.label = label;
        self.save_friend(f)?;
        self.save_conn(ConnRecord {
            conn,
            kind: ConnKind::Friend { id },
        })?;
        if let (Some(mut a), Some(req_id)) = (self.state.address.record.clone(), req.req_id) {
            a.accept(req_id, id, |f| self.state.friends.contains_key(&f));
            self.save_address(a)?;
        }
        self.forget_request(request, false)?;
        // Each friend made through the address gets the auto-reply once connected, however
        // accepted (Subscriber.hs `JOINED` `sendAutoReply`).
        if let Some(text) = self
            .state
            .address
            .record
            .as_ref()
            .and_then(|a| a.auto_reply.clone())
        {
            self.put(&super::settings::reply_key(id), &text)?;
        }
        Ok(id)
    }

    /// The requester is never told: the request is forgotten here and at the agent.
    pub(crate) fn reject_request(&mut self, request: i64) -> Result<()> {
        self.request_of(request)?;
        self.forget_request(request, true)
    }
}
