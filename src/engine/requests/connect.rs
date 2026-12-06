//! Connect: join a friend's invitation link, an address or a group's link. A bad link never reaches
//! the network; the user's own link connects nothing, and a link already joined only reads the list
//! again (codec `on_plan`; Commands.hs `connectViaContact`).

use crate::agent::links::{ConnShortLink, ConnectionLink, ConnectionRequestUri, ContactConnType};
use crate::chat::random_profile::random_name;
use crate::crypto::random_vec;
use crate::engine::address::contact_conn_info;
use crate::engine::agent_port::{AgentFailure, AgentPort};
use crate::engine::error::{Code, EngineError, Result, fail};
use crate::engine::groups::group_contact_info;
use crate::engine::machine::Engine;
use crate::engine::profile::{conn_info, incognito_user};
use crate::engine::records::{ConnKind, ConnRecord, FriendRecord, keys};

use super::invite::PQ;

/// The `simplex:` form, so the same link from a page or a QR code compares equal.
fn canonical(link: ConnectionLink) -> ConnectionLink {
    match link {
        ConnectionLink::Full(f) => ConnectionLink::Full(f.into_simplex()),
        ConnectionLink::Short(s) => ConnectionLink::Short(s.into_simplex()),
    }
}

fn parse(text: &str) -> Option<ConnectionLink> {
    ConnectionLink::parse(text).ok().map(canonical)
}

/// What a link joins: a friend's one-time invitation (we send `x.info`), an address (we send
/// `x.contact`), a group's link (the same, PQ off) or a channel's (through its relays).
enum Kind {
    Invitation,
    Address,
    Group,
    Channel,
}

/// A contact link whose client data names a group is a group link (`CRDataGroup`).
fn is_group_data(client_data: Option<&str>) -> bool {
    client_data
        .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
        .is_some_and(|v| v.get("groupLinkId").is_some())
}

/// A relay's own address is not joined by a client (`CCTRelay`: "chat relay links are not
/// supported", Commands.hs `connectPlan`).
fn kind_of(link: &ConnectionLink) -> Result<Kind> {
    let refused = || Err(fail(Code::BadLink, "chat relay links are not joined"));
    match link {
        ConnectionLink::Full(ConnectionRequestUri::Invitation { .. })
        | ConnectionLink::Short(ConnShortLink::Invitation { .. }) => Ok(Kind::Invitation),
        ConnectionLink::Full(ConnectionRequestUri::Contact { data, .. }) => {
            if is_group_data(data.client_data.as_deref()) {
                Ok(Kind::Group)
            } else {
                Ok(Kind::Address)
            }
        }
        ConnectionLink::Short(ConnShortLink::Contact { contact_type, .. }) => match contact_type {
            ContactConnType::Contact => Ok(Kind::Address),
            ContactConnType::Group => Ok(Kind::Group),
            ContactConnType::Channel => Ok(Kind::Channel),
            ContactConnType::Relay => refused(),
        },
    }
}

fn request_id() -> Result<Vec<u8>> {
    random_vec(16).map_err(|_| fail(Code::RequestFailed, "no randomness"))
}

fn connect_error(e: AgentFailure) -> EngineError {
    match e {
        AgentFailure::Network(d) => fail(Code::NoConnection, d),
        AgentFailure::BadLink(d) | AgentFailure::Other(d) => fail(Code::BadLink, d),
    }
}

impl<A: AgentPort> Engine<A> {
    /// Connects through `text`; a link already joined is only read back unless `new`, which
    /// makes another connection through an invitation or address (not a group or channel).
    pub(crate) fn connect(&mut self, text: &str, incognito: bool, new: bool) -> Result<()> {
        let text = text.trim();
        if text.is_empty() || text.chars().any(char::is_whitespace) {
            return Err(fail(Code::BadLink, "empty or contains spaces"));
        }
        let link = parse(text).ok_or_else(|| fail(Code::BadLink, "not a link"))?;
        let kind = kind_of(&link)?;
        if self.is_own(&link) {
            return Err(fail(Code::BadLink, "the user's own link"));
        }
        let uri = link.to_uri();
        let new = new && matches!(kind, Kind::Invitation | Kind::Address);
        if !new
            && self
                .state
                .friends
                .values()
                .any(|f| f.link.as_deref() == Some(&uri))
        {
            self.state.chats_dirty = true;
            return Ok(());
        }
        // Incognito, whoever answers knows the user only by a random name (`APIConnect`). Groups
        // would get the user's own profile from their members, so none is joined incognito here.
        if incognito && matches!(kind, Kind::Group | Kind::Channel) {
            return Err(fail(
                Code::NotAllowed,
                "a group is not joined incognito here",
            ));
        }
        if matches!(kind, Kind::Channel) {
            return self.join_channel(&uri);
        }
        // Asked for incognito, the user's own profile is never the fallback.
        let incognito = match incognito.then(random_name) {
            Some(None) => return Err(fail(Code::RequestFailed, "no random name")),
            Some(name) => name,
            None => None,
        };
        let me = incognito
            .as_deref()
            .map_or_else(|| self.state.user.clone(), incognito_user);
        let info = match kind {
            Kind::Invitation => conn_info(&me)?,
            Kind::Address => contact_conn_info(&me, request_id()?)?,
            Kind::Group => group_contact_info(&self.state.user, request_id()?)?,
            Kind::Channel => return Ok(()),
        };
        // Group connections are PQ off.
        let pq = !matches!(kind, Kind::Group);
        let conn = self
            .agent
            .join(&mut self.store, &link, info, PQ && pq)
            .map_err(connect_error)?;
        let id = self.store.next_id(keys::FRIEND_SEQ)?;
        let mut friend = FriendRecord::new(id, conn, self.clock.wall_ms());
        friend.link = Some(uri);
        friend.incognito = incognito;
        self.save_friend(friend)?;
        self.save_conn(ConnRecord {
            conn,
            kind: ConnKind::Friend { id },
        })?;
        self.state.chats_dirty = true;
        Ok(())
    }

    /// One of our invitations, answered or not, our address, or one of our group links.
    fn is_own(&self, link: &ConnectionLink) -> bool {
        let same = |own: &String| parse(own).as_ref() == Some(link);
        let open = self.state.conns.values().any(|c| match &c.kind {
            ConnKind::Invitation { full, short, .. } => {
                [full, short].into_iter().flatten().any(same)
            }
            ConnKind::Friend { .. }
            | ConnKind::Member { .. }
            | ConnKind::GroupLink { .. }
            | ConnKind::Lookup(_)
            | ConnKind::RelayTest(_) => false,
        });
        let group_link = self
            .state
            .groups
            .values()
            .any(|g| g.link.as_ref().is_some_and(same));
        let address = self
            .state
            .address
            .record
            .iter()
            .any(|a| same(&a.full) || a.short.as_ref().is_some_and(same));
        open || address
            || group_link
            || self
                .state
                .friends
                .values()
                .any(|f| f.invited_with.iter().any(same))
    }
}
