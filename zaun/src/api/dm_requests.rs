//! Direct messages between people (ADR-0025): requests in a community, and SimpleX contacts
//! made through them or through one-time links. A contact is a SimpleX friend; read and write
//! its chat with [`Client::simplex`](crate::Client::simplex) (`ChatRef::Direct(id)`).

use simplex_client::types::model::{Friend, Persona};
use zaun_community_protocol::client::Response;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::command::dm::{DmRequestsFrom, SettingsUpdate};
use zaun_community_protocol::command::dm_request::{
    Accept, BlockList, BlockRemove, Cancel, Decline, DmRequest, List, Requests, Send,
};
use zaun_community_protocol::ids::{CommunityId, DmRequestId, MemberId};

use crate::client::{Client, refused};
use crate::dm::DmSettings;
use crate::driver::Request;
use crate::error::Result;

impl Client {
    fn dm_answer<B: Body>(&self, r: Result<Response>) -> Result<B::Response>
    where
        B::Response: serde::de::DeserializeOwned,
    {
        r?.decode::<B>().map_err(|e| refused(B::NAME, e))
    }

    /// Asks `member` of `community` for a direct message. Once they accept, this client joins
    /// the contact by `persona` (a name and picture for that contact only; its `label` is
    /// set here) and [`Event::ContactChange`](crate::Event::ContactChange) follows.
    ///
    /// # Errors
    /// `FORBIDDEN{reason:"dms_closed"}` (requests off, blocked, or declined),
    /// `CONFLICT{reason:"duplicate"|"limit_reached"}`, `RATE_LIMITED{category:"dms"}`.
    pub fn send_dm_request(
        &self,
        community: CommunityId,
        member: MemberId,
        note: Option<String>,
        persona: Persona,
    ) -> Result<DmRequest> {
        let r = self.ask(
            |reply| Request::DmAsk {
                community,
                member,
                note,
                persona,
                reply,
            },
            self.inner_timeout(),
            Send::NAME,
        );
        self.dm_answer::<Send>(r)
    }

    /// Accepts `request` (made to this member) by `persona`: checks the requester's key
    /// against the one this client saw first and its signature, makes a one-time invitation
    /// for that person only and answers with it sealed.
    ///
    /// # Errors
    /// The checks, the invitation, or the host's answer.
    pub fn accept_dm_request(
        &self,
        community: CommunityId,
        request: &DmRequest,
        persona: Persona,
    ) -> Result<()> {
        let request = Box::new(request.clone());
        let r = self.ask(
            |reply| Request::DmAccept {
                community,
                request,
                persona,
                reply,
            },
            self.inner_timeout() * 3,
            Accept::NAME,
        );
        self.dm_answer::<Accept>(r).map(drop)
    }

    /// Declines a request made to this member, and with `block` that member's later ones.
    /// The requester is not told.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn decline_dm_request(
        &self,
        community: CommunityId,
        request: DmRequestId,
        block: bool,
    ) -> Result<()> {
        self.command(
            community,
            None,
            Decline {
                request_id: request,
                block,
            },
        )
        .map(drop)
    }

    /// Withdraws a request this member made.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn cancel_dm_request(&self, community: CommunityId, request: DmRequestId) -> Result<()> {
        self.command(
            community,
            None,
            Cancel {
                request_id: request,
            },
        )
        .map(drop)
    }

    /// This member's pending requests in `community`, both ways.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn dm_requests(&self, community: CommunityId) -> Result<Requests> {
        self.command(community, None, List {})
    }

    /// The members whose requests this member blocked in `community`.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn dm_blocks(&self, community: CommunityId) -> Result<Vec<MemberId>> {
        self.command(community, None, BlockList {})
            .map(|b| b.member_ids)
    }

    /// Takes `member` off this member's block list.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn unblock_dm(&self, community: CommunityId, member: MemberId) -> Result<()> {
        self.command(community, None, BlockRemove { member_id: member })
            .map(drop)
    }

    /// Who may send this member requests in `community`.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn set_dm_requests(
        &self,
        community: CommunityId,
        from: DmRequestsFrom,
    ) -> Result<DmSettings> {
        self.command(
            community,
            None,
            SettingsUpdate {
                dms_from_bots: None,
                dm_requests: Some(from),
            },
        )
    }

    /// A one-time SimpleX link by `persona`, for anyone (the official SimpleX app too) to
    /// connect with; the contact follows as [`Event::ContactChange`](crate::Event::ContactChange).
    ///
    /// # Errors
    /// SimpleX could not make it.
    pub fn contact_link(&self, persona: Persona) -> Result<String> {
        self.ask(
            |reply| Request::ContactLink { persona, reply },
            self.inner_timeout() * 3,
            "contact link",
        )
    }

    /// Connects through a SimpleX link (a one-time link or an address) by `persona`.
    ///
    /// # Errors
    /// Not a link, or SimpleX refused it.
    pub fn open_contact_link(&self, link: &str, persona: Persona) -> Result<()> {
        let link = link.to_owned();
        self.ask(
            |reply| Request::OpenContactLink {
                link,
                persona,
                reply,
            },
            self.inner_timeout(),
            "contact link",
        )
    }

    /// Accepts a request through the user's SimpleX address by `persona`.
    ///
    /// # Errors
    /// SimpleX refused it.
    pub fn accept_contact_request(&self, request: i64, persona: Persona) -> Result<()> {
        self.ask(
            |reply| Request::ContactAccept {
                request,
                persona,
                reply,
            },
            self.inner_timeout(),
            "contact request",
        )
    }

    /// Every contact Zaun made (by request, link or address), as SimpleX knows them.
    #[must_use]
    pub fn contacts(&self) -> Vec<Friend> {
        self.simplex()
            .friends()
            .into_iter()
            .map(|f| f.info().clone())
            .filter(|f| crate::contacts::is_contact(f.label.as_deref()))
            .collect()
    }
}
