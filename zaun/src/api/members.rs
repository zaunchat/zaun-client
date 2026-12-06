//! Members: listing, roles, kicks, bans, timeouts, leaving.

use serde_json::json;
use zaun_community_protocol::command::object::Member;
use zaun_community_protocol::command::{community, member};
use zaun_community_protocol::ids::{CommunityId, MemberId, RoleId};

use crate::client::Client;
use crate::error::Result;

/// Members asked for per `member.list` page.
const PAGE: u32 = 100;

impl Client {
    /// Loads every member into the cache, a page at a time; returns how many there are.
    ///
    /// # Errors
    /// The host refused (no `VIEW_MEMBERS`, or a lockdown limiting the list) or did not answer.
    pub(crate) fn fetch_members(&self, community: CommunityId) -> Result<usize> {
        let mut after: Option<MemberId> = None;
        let mut total = 0;
        loop {
            let body = json!({ "after": after.map(|a| a.to_b64()), "limit": PAGE });
            let page = self.command_json::<member::List>(community, None, body)?;
            total += page.members.len();
            self.with_cache(|cache| {
                if let Some(c) = cache.get_mut(&community) {
                    for m in &page.members {
                        c.members.insert(m.member_id, m.clone());
                    }
                }
            });
            match page.next {
                Some(next) => after = Some(next),
                None => return Ok(total),
            }
        }
    }

    /// Adds and removes roles of a member (`MANAGE_ROLES`, below this member's top role).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn set_roles(
        &self,
        community: CommunityId,
        member: MemberId,
        add: &[RoleId],
        remove: &[RoleId],
    ) -> Result<Member> {
        let ids = |r: &[RoleId]| r.iter().map(RoleId::to_b64).collect::<Vec<_>>();
        let body = json!({ "member_id": member.to_b64(), "add": ids(add), "remove": ids(remove) });
        self.command_json::<member::RolesUpdate>(community, None, body)
    }

    /// Removes a member, who may come back with a new invitation (`KICK_MEMBERS`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn kick(
        &self,
        community: CommunityId,
        member: MemberId,
        reason: Option<&str>,
    ) -> Result<()> {
        let body = json!({ "member_id": member.to_b64(), "reason": reason });
        self.command_json::<member::Kick>(community, None, body)
            .map(|_| ())
    }

    /// Bans a member (`BAN_MEMBERS`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn ban(
        &self,
        community: CommunityId,
        member: MemberId,
        reason: Option<&str>,
    ) -> Result<member::Banned> {
        let body = json!({ "member_id": member.to_b64(), "reason": reason, "delete_messages_s": 0, "revoke_invites": false });
        self.command_json::<member::BanMember>(community, None, body)
    }

    /// Bans up to 100 members at once (`BAN_MEMBERS`), each checked separately: the answer
    /// lists who was banned (with the ban ids) and who was refused, and why (`self`,
    /// `hierarchy`, `not_found`, `already_banned`). Their messages of the last
    /// `delete_messages_s` seconds go too; with `revoke_invites`, their invitations.
    ///
    /// # Errors
    /// The host refused the command (no `BAN_MEMBERS`, more than 100, a repeat) or did not
    /// answer.
    pub(crate) fn ban_many(
        &self,
        community: CommunityId,
        members: &[MemberId],
        reason: Option<&str>,
        delete_messages_s: u64,
        revoke_invites: bool,
    ) -> Result<member::Banned> {
        let ids: Vec<String> = members.iter().map(MemberId::to_b64).collect();
        let body = json!({
            "member_ids": ids, "reason": reason,
            "delete_messages_s": delete_messages_s, "revoke_invites": revoke_invites,
        });
        self.command_json::<member::BanMember>(community, None, body)
    }

    /// The members who joined after `since_ms` (or asked to, while pending), oldest first,
    /// a page at a time (`member.list` `order: "joined"`): raid triage. Each goes into the cache.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn joined_after(
        &self,
        community: CommunityId,
        since_ms: u64,
    ) -> Result<Vec<Member>> {
        let mut after: Option<MemberId> = None;
        let mut all = Vec::new();
        loop {
            let body = json!({
                "after": after.map(|a| a.to_b64()), "limit": PAGE,
                "order": "joined", "joined_after": since_ms,
            });
            let page = self.command_json::<member::List>(community, None, body)?;
            self.with_cache(|cache| {
                if let Some(c) = cache.get_mut(&community) {
                    for m in &page.members {
                        c.members.insert(m.member_id, m.clone());
                    }
                }
            });
            all.extend(page.members);
            match page.next {
                Some(next) => after = Some(next),
                None => return Ok(all),
            }
        }
    }

    /// Times a member out until `until_ms`, or lifts the timeout with `None`
    /// (`MODERATE_MEMBERS`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn timeout(
        &self,
        community: CommunityId,
        member: MemberId,
        until_ms: Option<u64>,
        reason: Option<&str>,
    ) -> Result<Member> {
        let body = json!({ "member_id": member.to_b64(), "until": until_ms, "reason": reason });
        self.command_json::<member::Timeout>(community, None, body)
    }

    /// Leaves a community; once the host accepts, the driver forgets it (the host sends the
    /// leaver no `member.removed`).
    ///
    /// # Errors
    /// The host refused (the owner cannot leave) or did not answer.
    pub(crate) fn leave(&self, community: CommunityId) -> Result<()> {
        self.command_json::<community::Leave>(community, None, json!({}))
            .map(|_| ())
    }
}
