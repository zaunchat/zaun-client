//! Any command by its wire name and JSON body, checked as the protocol's typed command
//! (`Command::parse`) and sent through `Session::send_command`, as a typed one is.

use std::collections::BTreeMap;

use serde_json::Value;
use zaun_community_protocol::client::ClientError;
use zaun_community_protocol::command::community::{ProfileResponse, Update};
use zaun_community_protocol::command::member::{AvatarReset, AvatarSet, ProfileReset, ProfileSet};
use zaun_community_protocol::command::object::Member;
use zaun_community_protocol::command::{Body, Command};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::cache::CommunityData;
use crate::driver::SendFn;

/// The send of command `name`, refusing the ones the client sends itself (`session.hello`) and
/// signals, which have no response.
pub(crate) fn named(
    name: &str,
    body: Value,
    community: CommunityId,
    channel: Option<ChannelId>,
) -> Result<(SendFn, &'static str), String> {
    if name == "session.hello" || name.starts_with("signal.") {
        return Err(format!("{name} is not sent through command()"));
    }
    let command = Command::parse(name, &body.to_string()).map_err(|e| format!("{name}: {e}"))?;
    let kind = command.name();
    let send: SendFn = Box::new(move |s, now| {
        s.send_command(&command, Some(community), channel, now)?
            .ok_or(ClientError::WrongKind(kind))
    });
    Ok((send, kind))
}

/// What the answer of command `kind`, sent by name, changes in `community`'s cache (the typed
/// calls do it themselves): an avatar's or a profile's set or reset answers with the member as
/// the host now has it, and the actor gets no `member.updated` (§8.3); `community.update`
/// answers with the profile. Without it the cache keeps the old
/// avatar, and with it the size that says whether its image comes as a file.
pub(crate) fn settle(
    cache: &mut BTreeMap<CommunityId, CommunityData>,
    community: CommunityId,
    kind: &str,
    answer: &Value,
) {
    if kind == Update::NAME {
        // `community.update`'s profile, with its pictures (§8.1).
        if let (Ok(answer), Some(d)) = (
            serde_json::from_value::<ProfileResponse>(answer.clone()),
            cache.get_mut(&community),
        ) {
            d.profile = Some(answer.profile);
        }
        return;
    }
    if ![
        AvatarSet::NAME,
        AvatarReset::NAME,
        ProfileSet::NAME,
        ProfileReset::NAME,
    ]
    .contains(&kind)
    {
        return;
    }
    let (Ok(member), Some(d)) = (
        serde_json::from_value::<Member>(answer.clone()),
        cache.get_mut(&community),
    ) else {
        return;
    };
    d.members.insert(member.member_id, member);
}

/// A response's body as JSON, or the host's refusal.
pub(crate) fn answer(
    kind: &'static str,
    r: zaun_community_protocol::client::Response,
) -> crate::Result<Value> {
    match r.result {
        Ok(raw) => serde_json::from_str(raw.get()).map_err(|_| crate::error::refused(kind, None)),
        Err(e) => Err(crate::error::refused(kind, Some(e))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zaun_community_protocol::ids::CommunityId;

    #[test]
    fn every_protocol_command_but_hello_and_signals_is_sendable_by_name() {
        let c = CommunityId::from_bytes([1; 32]);
        assert!(super::named("command.list", json!({}), c, None).is_ok());
        assert!(super::named("bot.list", json!({}), c, None).is_ok());
        assert!(super::named("session.hello", json!({}), c, None).is_err());
        assert!(super::named("signal.typing", json!({}), c, None).is_err());
        assert!(super::named("no.such", json!({}), c, None).is_err());
    }

    #[test]
    fn an_avatar_answer_updates_the_member_in_the_cache() {
        use std::collections::BTreeMap;
        use zaun_community_protocol::b64;
        use zaun_community_protocol::ids::MemberId;

        let c = CommunityId::from_bytes([1; 32]);
        let me = MemberId::from_bytes([2; 16]);
        let mut cache = BTreeMap::new();
        cache.insert(c, crate::cache::CommunityData::new(c, me, false));
        let hash = b64::encode(&[7; 32]);
        let member = |avatar: serde_json::Value| {
            json!({ "member_id": me.to_b64(), "display_name": "m", "role_ids": [],
                "joined_at": 0, "avatar": avatar })
        };
        let big = json!({ "hash": hash, "mime": "image/gif", "animated": true,
            "width": 200, "height": 200, "size": 216_458 });
        super::settle(&mut cache, c, "member.avatar.set", &member(big));
        // The size that sends a fetch of the image down the file path.
        assert_eq!(cache[&c].image_size(&[7; 32]), Some(216_458));
        // Other commands' answers leave the cache alone.
        super::settle(&mut cache, c, "member.get", &member(json!(null)));
        assert_eq!(cache[&c].image_size(&[7; 32]), Some(216_458));
        super::settle(&mut cache, c, "member.avatar.reset", &member(json!(null)));
        assert_eq!(cache[&c].image_size(&[7; 32]), None);
        // An answer that is not a member, or a community not in the cache: nothing.
        super::settle(&mut cache, c, "member.avatar.set", &json!({}));
        let other = CommunityId::from_bytes([3; 32]);
        super::settle(&mut cache, other, "member.avatar.set", &member(json!(null)));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn profile_and_picture_answers_update_the_cache() {
        use std::collections::BTreeMap;
        use zaun_community_protocol::b64;
        use zaun_community_protocol::ids::MemberId;

        let c = CommunityId::from_bytes([1; 32]);
        let me = MemberId::from_bytes([2; 16]);
        let mut cache = BTreeMap::new();
        cache.insert(c, crate::cache::CommunityData::new(c, me, false));
        let picture = |n: u8, size: u64| {
            json!({ "hash": b64::encode(&[n; 32]), "mime": "image/png", "animated": false,
                "width": 1500, "height": 500, "size": size })
        };
        let member = json!({ "member_id": me.to_b64(), "display_name": "m", "role_ids": [],
            "joined_at": 0, "bio": "hi", "banner": picture(7, 300_000), "banner_focus": 30 });
        super::settle(&mut cache, c, "member.profile.set", &member);
        let d = &cache[&c];
        assert_eq!(d.members[&me].bio.as_deref(), Some("hi"));
        assert_eq!(d.members[&me].banner_focus, Some(30));
        assert_eq!(d.image_size(&[7; 32]), Some(300_000));
        let profile = json!({ "profile": { "system_channel_id": null, "icon": picture(8, 9_000),
            "banner": picture(9, 200_000), "banner_focus": 10 } });
        super::settle(&mut cache, c, "community.update", &profile);
        let d = &cache[&c];
        assert_eq!(d.image_size(&[9; 32]), Some(200_000));
        assert_eq!(d.profile.as_ref().unwrap().banner_focus, Some(10));
        let reset = json!({ "member_id": me.to_b64(), "display_name": "m", "role_ids": [],
            "joined_at": 0 });
        super::settle(&mut cache, c, "member.profile.reset", &reset);
        assert_eq!(cache[&c].image_size(&[7; 32]), None);
    }

    #[test]
    fn bot_install_and_update_carry_a_registry_source() {
        let c = CommunityId::from_bytes([1; 32]);
        let (pkg, catalog) = ("Kc9vQ1uN2mR8sT0pW4yZ6A", "Ab9vQ1uN2mR8sT0pW4yZ6A");
        let source = json!({ "catalog": catalog, "signature": "A".repeat(4_499) });
        let install = json!({ "package": pkg, "source": source });
        assert!(super::named("bot.install", install, c, None).is_ok());
        let update = json!({ "bot_id": pkg, "package": pkg, "source": source });
        assert!(super::named("bot.update", update, c, None).is_ok());
        // The source is read, not dropped: the protocol's rules for it apply.
        let same = json!({ "package": pkg, "source": { "catalog": pkg, "signature": "A" } });
        assert!(super::named("bot.install", same, c, None).is_err());
        let blank = json!({ "package": pkg, "source": { "catalog": catalog, "signature": " " } });
        assert!(super::named("bot.install", blank, c, None).is_err());
    }
}
