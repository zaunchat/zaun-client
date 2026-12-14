//! The cache follows events, and its permission view follows the protocol's resolver.

use serde_json::{Value, json};
use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::command::object::{Channel, Member, Role};
use zaun_community_protocol::event::{Event, Parsed};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, RoleId};

use crate::cache::CommunityData;

const ME: MemberId = MemberId::from_bytes([1; 16]);
const OTHER: MemberId = MemberId::from_bytes([2; 16]);
const GENERAL: ChannelId = ChannelId::from_bytes([3; 16]);
const MODS: RoleId = RoleId::from_bytes([4; 16]);

fn bits(p: Permissions) -> String {
    p.bits().to_string()
}

fn channel(id: ChannelId, overrides: Value) -> Channel {
    serde_json::from_value(json!({
        "channel_id": id.to_b64(), "kind": { "t": "text" }, "name": "general", "topic": null,
        "parent_id": null, "position": 0, "slowmode_s": 0, "locked": false,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "since_joined" }, "history_rev": 0,
        "distribution": { "t": "direct_simplex" }, "overrides": overrides,
    }))
    .unwrap()
}

fn role(id: RoleId, name: &str, p: Permissions, position: u32) -> Role {
    serde_json::from_value(json!({
        "role_id": id.to_b64(), "name": name, "color": null, "hoist": false,
        "mentionable": false, "position": position, "permissions": bits(p),
    }))
    .unwrap()
}

fn member(id: MemberId, roles: &[RoleId]) -> Member {
    let roles: Vec<String> = roles.iter().map(RoleId::to_b64).collect();
    serde_json::from_value(json!({
        "member_id": id.to_b64(), "display_name": "m", "role_ids": roles, "joined_at": 0,
    }))
    .unwrap()
}

fn event(kind: &str, body: Value) -> Event {
    match Event::parse(kind, &body.to_string()).unwrap() {
        Parsed::Known(e) => e,
        Parsed::Unknown => panic!("{kind} is not in the catalogue"),
    }
}

fn community() -> CommunityData {
    let mut c = CommunityData::new(CommunityId::from_bytes([9; 32]), ME, false);
    let everyone = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    c.roles.insert(
        RoleId::EVERYONE,
        role(RoleId::EVERYONE, "@everyone", everyone, 0),
    );
    c.roles
        .insert(MODS, role(MODS, "mods", Permissions::KICK_MEMBERS, 1));
    c.members.insert(ME, member(ME, &[]));
    c.members.insert(OTHER, member(OTHER, &[MODS]));
    c.channels.insert(GENERAL, channel(GENERAL, json!([])));
    c
}

#[test]
fn role_and_member_events_update_the_cache() {
    let mut c = community();
    c.apply(&event(
        "member.roles_updated",
        json!({ "member_id": ME.to_b64(), "role_ids": [MODS.to_b64()] }),
    ));
    assert_eq!(c.members[&ME].role_ids, vec![MODS]);
    c.apply(&event("role.deleted", json!({ "role_id": MODS.to_b64() })));
    assert!(!c.roles.contains_key(&MODS));
    assert!(
        c.members[&ME].role_ids.is_empty(),
        "a deleted role leaves its holders"
    );
    c.apply(&event(
        "member.left",
        json!({ "member_id": OTHER.to_b64() }),
    ));
    assert!(!c.members.contains_key(&OTHER));
}

#[test]
fn channel_events_update_the_cache() {
    let mut c = community();
    c.apply(&event(
        "channel.deleted",
        json!({ "channel_id": GENERAL.to_b64() }),
    ));
    assert!(c.channels.is_empty());
    let created = serde_json::to_value(channel(GENERAL, json!([]))).unwrap();
    c.apply(&event("channel.created", created));
    assert_eq!(
        c.channel_by_name("general").map(|ch| ch.channel_id),
        Some(GENERAL)
    );
}

#[test]
fn counted_unread_posts_and_mentions_leave_with_their_channel() {
    let mut c = community();
    c.unread.insert(GENERAL, 7);
    c.unread_posts.insert(GENERAL, 4);
    c.unread_mentions.insert(GENERAL, 1);
    assert_eq!(
        (c.unread_posts_in(&GENERAL), c.unread_mentions_in(&GENERAL)),
        (4, 1)
    );
    let json = serde_json::to_value(&c).unwrap();
    assert_eq!(
        json["unread_posts"][GENERAL.to_b64()],
        4,
        "the JS package reads it"
    );
    c.apply(&event(
        "channel.deleted",
        json!({ "channel_id": GENERAL.to_b64() }),
    ));
    assert!(c.unread.is_empty() && c.unread_posts.is_empty() && c.unread_mentions.is_empty());
    assert_eq!(c.unread_posts_in(&GENERAL), 0);
}

#[test]
fn permissions_follow_roles_and_channel_overrides() {
    let mut c = community();
    assert!(c.can(&ME, Some(&GENERAL), Permissions::SEND_MESSAGES, 0));
    assert!(!c.can(&ME, None, Permissions::KICK_MEMBERS, 0));
    assert!(c.can(&OTHER, None, Permissions::KICK_MEMBERS, 0));
    // An @everyone override denying SEND_MESSAGES in the channel.
    let deny = json!([{ "target": { "t": "role", "c": RoleId::EVERYONE.to_b64() },
        "allow": "0", "deny": bits(Permissions::SEND_MESSAGES) }]);
    c.channels.insert(GENERAL, channel(GENERAL, deny));
    assert!(!c.can(&ME, Some(&GENERAL), Permissions::SEND_MESSAGES, 0));
    assert!(c.can(&ME, Some(&GENERAL), Permissions::VIEW_CHANNEL, 0));
}

#[test]
fn a_timed_out_member_keeps_only_reading_and_unknown_members_can_nothing() {
    let mut c = community();
    c.apply(&event(
        "member.timed_out",
        json!({ "member_id": ME.to_b64(), "until": 10_000 }),
    ));
    assert!(!c.can(&ME, Some(&GENERAL), Permissions::SEND_MESSAGES, 5_000));
    assert!(c.can(&ME, Some(&GENERAL), Permissions::VIEW_CHANNEL, 5_000));
    assert!(
        c.can(&ME, Some(&GENERAL), Permissions::SEND_MESSAGES, 10_001),
        "expired"
    );
    let stranger = MemberId::from_bytes([7; 16]);
    assert!(c.permissions(&stranger, None, 0).is_none());
}

#[test]
fn the_owner_can_everything_only_for_itself() {
    let mut c = community();
    c.is_owner = true;
    assert!(c.can(&ME, Some(&GENERAL), Permissions::ADMINISTRATOR, 0));
    assert!(!c.can(&OTHER, None, Permissions::ADMINISTRATOR, 0));
}

const BOT: &str = "BBBBBBBBBBBBBBBBBBBBBA";

fn card() -> Value {
    json!({"bot_id": BOT, "member_id": OTHER.to_b64(), "app_id": "org.example.ping",
        "name": "Ping", "version": "1.0.0", "publisher": null, "signed": false,
        "kind": "hosted", "state": "enabled", "permissions": "65536", "capabilities": {},
        "installed_at": 1, "installed_by": null, "updated_at": 1, "granted_at": 1})
}

#[test]
fn a_bots_commands_are_replaced_whole_and_leave_with_the_bot() {
    let mut c = community();
    c.apply(&event("bot.updated", card()));
    let cmd = |id: u8, name: &str| {
        json!({"command_id": MemberId::from_bytes([id; 16]).to_b64(), "name": name,
            "description": "d"})
    };
    let set = |list: Value| event("command.updated", json!({"bot_id": BOT, "commands": list}));
    c.apply(&set(json!([cmd(5, "ping"), cmd(6, "echo")])));
    assert_eq!(c.commands.len(), 2);
    assert!(c.commands.values().all(|x| x.bot_id.is_some()));
    c.apply(&set(json!([cmd(5, "ping")])));
    assert_eq!(c.commands.len(), 1);
    assert_eq!(c.bots.len(), 1);
    c.apply(&event(
        "bot.removed",
        json!({"bot_id": BOT, "member_id": OTHER.to_b64()}),
    ));
    assert!(c.commands.is_empty() && c.bots.is_empty());
}

#[test]
fn using_a_command_needs_use_application_commands_and_its_default_permissions() {
    let mut c = community();
    let cmd = |perms: Value| {
        serde_json::from_value::<zaun_community_protocol::command::object::ApplicationCommand>(
            json!({"name": "ban", "description": "d", "default_member_permissions": perms}),
        )
        .unwrap()
    };
    assert!(
        !c.can_use(&ME, &GENERAL, &cmd(Value::Null), 0),
        "no USE_APPLICATION_COMMANDS"
    );
    let everyone = Permissions::VIEW_CHANNEL | Permissions::USE_APPLICATION_COMMANDS;
    c.roles.insert(
        RoleId::EVERYONE,
        role(RoleId::EVERYONE, "@everyone", everyone, 0),
    );
    assert!(c.can_use(&ME, &GENERAL, &cmd(Value::Null), 0));
    assert!(!c.can_use(
        &ME,
        &GENERAL,
        &cmd(json!(bits(Permissions::BAN_MEMBERS))),
        0
    ));
    assert!(!c.can_use(&ME, &GENERAL, &cmd(json!("0")), 0), "owner only");
    c.is_owner = true;
    assert!(c.can_use(&ME, &GENERAL, &cmd(json!("0")), 0), "owner only");
}

#[test]
fn voice_capacity_is_the_user_limit_capped_by_the_welcomes_mesh_max() {
    use zaun_community_protocol::command::object::IcePolicy;
    use zaun_community_protocol::command::session::HostVoice;

    let (lounge, big) = (
        ChannelId::from_bytes([7; 16]),
        ChannelId::from_bytes([8; 16]),
    );
    let voice = |id: ChannelId, limit: Option<u32>| -> Channel {
        let mut c = channel(id, json!([]));
        c.kind = zaun_community_protocol::model::ChannelKind::Voice;
        c.user_limit = limit;
        c
    };
    let mut c = community();
    c.channels.insert(lounge, voice(lounge, None));
    c.channels.insert(big, voice(big, Some(25)));
    assert_eq!(
        c.voice_capacity(&lounge),
        None,
        "no welcome named voice yet"
    );
    c.set_host_voice(Some(&HostVoice {
        mesh_max: 6,
        ice_policy: IcePolicy::All,
    }));
    assert_eq!(c.voice_policy, Some(IcePolicy::All));
    assert_eq!(
        c.voice_capacity(&lounge),
        Some(6),
        "mesh_max without a user_limit"
    );
    assert_eq!(
        c.voice_capacity(&big),
        Some(6),
        "a user_limit above mesh_max"
    );
    c.channels.insert(big, voice(big, Some(4)));
    assert_eq!(c.voice_capacity(&big), Some(4));
    assert_eq!(c.voice_capacity(&GENERAL), None, "not a voice channel");
    // A later welcome without voice: voice is off on that host.
    c.set_host_voice(None);
    assert_eq!((c.voice_capacity(&big), c.voice_policy), (None, None));
}
