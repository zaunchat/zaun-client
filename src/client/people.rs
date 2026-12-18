//! Friends and the user: links, requests, security codes and the profile.

use std::sync::PoisonError;

use super::error::{Result, unexpected};
use super::handle::Client;
use super::waiters::{Answer, Want};
use crate::types::model::{ChatProfile, Persona};
use crate::types::{Event, Request, RequestKind};

impl Client {
    /// A one-time invitation link for one person.
    pub fn create_invite(&self) -> Result<String> {
        let Answer::Event(Event::Invite(link)) = self.ask(Want::Invite, Request::CreateInvite)?
        else {
            return Err(unexpected(RequestKind::CreateInvite));
        };
        Ok(link)
    }

    /// The user's long-lived address, made on first use; anyone may ask to connect through it.
    pub fn create_address(&self) -> Result<String> {
        let Answer::Event(Event::Address(Some(link))) =
            self.ask(Want::Address, Request::CreateAddress)?
        else {
            return Err(unexpected(RequestKind::Address));
        };
        Ok(link)
    }

    /// The address stops working; requests waiting on it are forgotten.
    pub fn delete_address(&self) -> Result<()> {
        self.request(Request::DeleteAddress)
    }

    /// Connects through an invitation, an address, a group link or a channel link (`/c#`).
    ///
    /// A channel is joined as `observer` through each relay its link names; the group shows
    /// up once the first relay connects, with the relays' history replay after. A channel is
    /// not end-to-end encrypted: its relay connections have no post-quantum KEM (see
    /// `ChannelRelay::pq`) and the relays read and keep every post. A relay's own address
    /// (`/r#`) is refused, as 7.1.4 refuses it.
    pub fn connect(&self, link: &str) -> Result<()> {
        self.request(Request::Connect(link.to_owned()))
    }

    /// Connects through an invitation or an address with a new connection, even when the
    /// user is connected through that link already (`connect` does nothing then).
    pub fn connect_new(&self, link: &str) -> Result<()> {
        self.request(Request::ConnectNew(link.to_owned()))
    }

    /// [`connect_new`](Self::connect_new) by a random name of its own: whoever answers two
    /// such connections cannot tell they are the same user. Never falls back to the user's
    /// profile.
    pub fn connect_new_incognito(&self, link: &str) -> Result<()> {
        self.request(Request::ConnectNewIncognito(link.to_owned()))
    }

    /// An invitation whoever joins knows the user by a random name only.
    pub fn create_incognito_invite(&self) -> Result<String> {
        let Answer::Event(Event::Invite(link)) =
            self.ask(Want::Invite, Request::CreateIncognitoInvite)?
        else {
            return Err(unexpected(RequestKind::CreateInvite));
        };
        Ok(link)
    }

    /// An invitation whoever joins knows the user by `persona` only: a name and picture for
    /// that one friend. The user's own profile, line, address and preferences stay out.
    pub fn create_invite_as(&self, persona: Persona) -> Result<String> {
        let Answer::Event(Event::Invite(link)) =
            self.ask(Want::Invite, Request::CreateInviteAs(persona))?
        else {
            return Err(unexpected(RequestKind::CreateInvite));
        };
        Ok(link)
    }

    /// [`connect_new`](Self::connect_new) by `persona` only.
    pub fn connect_new_as(&self, link: &str, persona: Persona) -> Result<()> {
        self.request(Request::ConnectNewAs {
            link: link.to_owned(),
            persona,
        })
    }

    /// Accepts a request by `persona` only.
    pub fn accept_as(&self, request: i64, persona: Persona) -> Result<()> {
        self.request(Request::AcceptAs { request, persona })
    }

    /// Connects through `link` by a random name only.
    pub fn connect_incognito(&self, link: &str) -> Result<()> {
        self.request(Request::ConnectIncognito(link.to_owned()))
    }

    /// Accepts a request by a random name only.
    pub fn accept_incognito(&self, request: i64) -> Result<()> {
        self.request(Request::AcceptIncognito(request))
    }

    /// Accepts a request by its id; `Event::Request` carries one that can `accept` itself.
    pub fn accept(&self, request: i64) -> Result<()> {
        self.request(Request::Accept(request))
    }

    pub fn reject(&self, request: i64) -> Result<()> {
        self.request(Request::Reject(request))
    }

    pub fn remove_friend(&self, friend: i64) -> Result<()> {
        self.request(Request::RemoveFriend(friend))
    }

    /// The security code to compare with the friend's, out of band.
    pub fn show_code(&self, friend: i64) -> Result<String> {
        let Answer::Event(Event::Code { code, .. }) =
            self.ask(Want::Code(friend), Request::ShowCode(friend))?
        else {
            return Err(unexpected(RequestKind::Code));
        };
        Ok(code)
    }

    pub fn set_name(&self, name: &str) -> Result<()> {
        let mut profile = self.profile();
        name.clone_into(&mut profile.name);
        self.set_profile(profile)
    }

    /// Replaces the profile; friends get the new one.
    pub fn set_profile(&self, profile: ChatProfile) -> Result<()> {
        // Cached now, so a `set_name` right after builds on this profile, not the old one.
        self.remember_profile(&profile);
        self.request(Request::SetProfile(profile))
    }

    fn remember_profile(&self, profile: &ChatProfile) {
        let p = self.inner.shared.profile.lock();
        profile.clone_into(&mut p.unwrap_or_else(PoisonError::into_inner));
    }
}
