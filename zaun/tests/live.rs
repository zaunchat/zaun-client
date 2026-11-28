//! A real `zaun-host` and two `zaun-client`s over a local `smp-server`: create, invite, join,
//! post, roles and permissions, restart and kick.
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::time::Duration;

use zaun_client::protocol::bits::Permissions;
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::ids::CommunityId;
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    let host = smp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local relay, got {host}"
    );
    Some(smp)
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .log(std::io::sink())
        .start()
        .unwrap()
}

/// Waits up to `secs` for an event `pick` accepts, skipping others.
fn wait<T>(c: &Client, secs: u64, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        if let Some(found) = c.next_event(Duration::from_millis(200)).and_then(&mut pick) {
            return found;
        }
    }
    panic!("no {what} within {secs} s");
}

fn ready(c: &Client, community: CommunityId) {
    wait(c, 60, "Ready", |e| {
        matches!(e, Event::Ready(id) if id == community).then_some(())
    });
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn an_owner_and_a_member_use_a_community_through_a_real_host() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key,
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    // The owner creates the community; the cache loads.
    let owner = client(dir.path(), "owner", &smp);
    let id = owner
        .create_community(host.address(), host_public, "Live", "Owner")
        .unwrap();
    ready(&owner, id);
    let general = owner.community(&id).unwrap().ordered_channels()[0].channel_id;
    assert!(owner.community(&id).unwrap().is_owner);

    // A member joins with an invitation.
    let link = owner.create_invite(id, 0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    assert_eq!(member.join(&link, "Member").unwrap(), id);
    ready(&member, id);
    let me = member.community(&id).unwrap().me;

    // A post reaches the owner as an event, and a reply comes back.
    let sent = member
        .send_message(id, general, "hello from the member")
        .unwrap();
    let m = wait(&owner, 30, "the member's post", |e| match e {
        Event::Message(m) if m.id == sent.message_id => Some(m),
        _ => None,
    });
    assert_eq!(
        (m.author, m.content.as_str()),
        (me, "hello from the member")
    );
    owner.reply(id, general, m.id, "welcome").unwrap();
    wait(&member, 30, "the owner's reply", |e| match e {
        Event::Message(r) if r.reply_to == Some(m.id) => Some(()),
        _ => None,
    });
    let page = member.history(id, general, None, 10).unwrap();
    assert!(page.messages.iter().any(|h| h.content == "welcome"));

    // Roles: the cache's permission view follows the host's events.
    assert_eq!(owner.fetch_members(id).unwrap(), 2);
    let mods = owner
        .create_role(id, "mods", Permissions::KICK_MEMBERS)
        .unwrap();
    assert!(!member.community(&id).unwrap().can(
        &me,
        None,
        Permissions::KICK_MEMBERS,
        member.now_ms()
    ));
    owner.set_roles(id, me, &[mods.role_id], &[]).unwrap();
    wait(&member, 30, "the role update", |e| match e {
        Event::Update { .. } => member
            .community(&id)
            .unwrap()
            .can(&me, None, Permissions::KICK_MEMBERS, member.now_ms())
            .then_some(()),
        _ => None,
    });
    let announcements = owner
        .create_channel(id, "news", ChannelKind::Announcement, None)
        .unwrap();
    assert_eq!(announcements.name, "news");

    // The member restarts and reconnects from its saved state.
    member.close();
    drop(member);
    let member = client(dir.path(), "member", &smp);
    ready(&member, id);
    assert_eq!(member.communities(), vec![id]);
    member.send_message(id, general, "back again").unwrap();

    // The owner kicks the member, who forgets the community.
    owner.kick(id, me, Some("test over")).unwrap();
    wait(&member, 30, "the removal", |e| {
        matches!(e, Event::Removed { community, .. } if community == id).then_some(())
    });
    assert!(member.communities().is_empty());
    owner.close();
    member.close();
    host.stop();
}
