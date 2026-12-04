//! Permissions as the cache sees them, through the protocol's own resolver (permissions.md §3).
//!
//! The view leaves out what the cache does not hold: an active lockdown, the admission policy's
//! newcomer restrictions and waiting period, and whether a member other than this client is
//! the owner. It can therefore show more than the host allows, never less for the owner. Use
//! it to hide controls, and let the host decide.

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::ids::{ChannelId, MemberId, RoleId};
use zaun_community_protocol::model::MembershipState;
use zaun_community_protocol::permissions::{
    Channel, Context, Override, OverrideTarget, Resolved, Resolver, Role, Subject,
};

use crate::cache::CommunityData;

fn to_input(o: &zaun_community_protocol::command::object::Override) -> Override {
    use zaun_community_protocol::command::object::OverrideTarget as Wire;
    Override {
        target: match o.target {
            Wire::Role(id) => OverrideTarget::Role(id),
            Wire::Member(id) => OverrideTarget::Member(id),
        },
        allow: o.allow,
        deny: o.deny,
    }
}

impl CommunityData {
    /// What `member` may do in `channel` (or community-wide with `None`) at `now_ms`, or `None`
    /// when the member or the channel is not in the cache.
    #[must_use]
    pub fn permissions(
        &self,
        member: &MemberId,
        channel: Option<&ChannelId>,
        now_ms: u64,
    ) -> Option<Resolved> {
        let m = self.members.get(member)?;
        let roles: Vec<Role> = m
            .role_ids
            .iter()
            .filter_map(|id| self.roles.get(id))
            .map(|r| Role {
                id: r.role_id,
                permissions: r.permissions,
                position: r.position,
            })
            .collect();
        let everyone = self
            .roles
            .get(&RoleId::EVERYONE)
            .map_or(Permissions::empty(), |r| r.permissions);
        let subject = Subject {
            id: *member,
            is_owner: self.is_owner && *member == self.me,
            state: m.state.unwrap_or(MembershipState::Active),
            roles: &roles,
            timeout_until_ms: m.timeout_until,
            admitted_at_ms: m.joined_at,
        };
        let ctx = Context {
            now_ms,
            everyone,
            newcomer_restrictions: Permissions::empty(),
            waiting_period_ms: 0,
            lockdown: None,
        };
        let resolver = Resolver::new(subject, &ctx);
        let Some(id) = channel else {
            return Some(resolver.community());
        };
        let ch = self.channels.get(id)?;
        let own: Vec<Override> = ch.overrides.iter().map(to_input).collect();
        let parent: Option<Vec<Override>> = ch
            .parent_id
            .and_then(|p| self.channels.get(&p))
            .map(|p| p.overrides.iter().map(to_input).collect());
        Some(resolver.channel(&Channel {
            kind: ch.kind,
            overrides: &own,
            parent_overrides: parent.as_deref(),
            sync_with_parent: ch.sync_with_parent,
            locked: ch.locked,
            // DMs live in `dms`, never in `channels`, so a cached channel has no participants.
            participants: None,
        }))
    }

    /// Whether `member` has every bit of `bits` in `channel` at `now_ms` (see
    /// [`permissions`](Self::permissions)); `false` when the cache does not know.
    #[must_use]
    pub fn can(
        &self,
        member: &MemberId,
        channel: Option<&ChannelId>,
        bits: Permissions,
        now_ms: u64,
    ) -> bool {
        self.permissions(member, channel, now_ms)
            .is_some_and(|r| r.has(bits))
    }
}

impl CommunityData {
    /// Whether `member` may use bot command `command` in `channel` (§8.14): `VIEW_CHANNEL` and
    /// `USE_APPLICATION_COMMANDS` there, plus the command's `default_member_permissions`
    /// (`"0"`: the owner only). As the rest of this view, it can show more than the host allows.
    #[must_use]
    pub fn can_use(
        &self,
        member: &MemberId,
        channel: &ChannelId,
        command: &zaun_community_protocol::command::object::ApplicationCommand,
        now_ms: u64,
    ) -> bool {
        let Some(r) = self.permissions(member, Some(channel), now_ms) else {
            return false;
        };
        let base = Permissions::VIEW_CHANNEL | Permissions::USE_APPLICATION_COMMANDS;
        let owner = self.is_owner && *member == self.me;
        match command.default_member_permissions {
            _ if !r.has(base) => false,
            None => true,
            Some(bits) if bits.is_empty() => owner,
            Some(bits) => owner || r.has(bits),
        }
    }
}
