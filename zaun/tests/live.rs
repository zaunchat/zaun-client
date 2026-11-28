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

fn local_xftp() -> Option<String> {
    let xftp = std::env::var("ZAUN_LIVE_XFTP").ok()?;
    let host = xftp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local file server, got {host}"
    );
    Some(xftp)
}

fn files_client(dir: &Path, name: &str, smp: &str, xftp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .relay(xftp)
        .log(std::io::sink())
        .transfer_timeout(Duration::from_secs(120))
        .start()
        .unwrap()
}

#[test]
#[ignore = "needs a local smp-server and xftp-server: set ZAUN_LIVE_SMP and ZAUN_LIVE_XFTP"]
fn an_attachment_is_uploaded_posted_and_downloaded_through_a_real_host() {
    let (Some(smp), Some(xftp)) = (local_smp(), local_xftp()) else {
        return;
    };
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
    config.xftp_servers = vec![xftp.clone()];
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    let owner = files_client(dir.path(), "owner", &smp, &xftp);
    let id = owner
        .create_community(host.address(), host_public, "Files", "Owner")
        .unwrap();
    ready(&owner, id);
    let general = owner.community(&id).unwrap().ordered_channels()[0].channel_id;
    let link = owner.create_invite(id, 0, None).unwrap();
    let member = files_client(dir.path(), "member", &smp, &xftp);
    member.join(&link, "Member").unwrap();
    ready(&member, id);
    // The welcome named the host's one file server; a client uploading elsewhere is
    // refused before anything is declared or sent.
    let offer = member.community(&id).unwrap().attachments.unwrap();
    assert_eq!(offer.file_servers.len(), 1);
    let elsewhere = "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1";
    let stranger = files_client(dir.path(), "stranger", &smp, elsewhere);
    stranger
        .join(&owner.create_invite(id, 0, None).unwrap(), "Stranger")
        .unwrap();
    ready(&stranger, id);
    let tiny = dir.path().join("tiny.txt");
    std::fs::write(&tiny, b"hi").unwrap();
    let refused = stranger.upload(id, general, &tiny);
    assert!(
        matches!(refused, Err(zaun_client::Error::Transfer(_))),
        "{refused:?}"
    );
    stranger.close();

    // 300 KiB of bytes that are not all alike, so a mixed-up chunk would show.
    let bytes: Vec<u8> = (0..300 * 1024u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let src = dir.path().join("photo.png");
    std::fs::write(&src, &bytes).unwrap();
    let started = owner.now_ms();
    let upload = owner.upload(id, general, &src).unwrap();
    let upload_ms = owner.now_ms() - started;
    let sent = owner
        .send_with_attachments(id, general, "a photo", &[upload])
        .unwrap();

    let m = wait(&member, 30, "the post with the photo", |e| match e {
        Event::Message(m) if m.id == sent.message_id => Some(m),
        _ => None,
    });
    assert_eq!(m.attachments.len(), 1);
    let a = &m.attachments[0];
    assert_eq!(
        (a.name.as_str(), a.mime.as_str()),
        ("photo.png", "image/png")
    );
    assert_eq!(a.size, bytes.len() as u64);

    let out = dir.path().join("downloads");
    let started = member.now_ms();
    let saved = member.download(id, general, a, &out).unwrap();
    let download_ms = member.now_ms() - started;
    assert_eq!(saved, out.join("photo.png"));
    assert_eq!(std::fs::read(&saved).unwrap(), bytes);
    eprintln!("300 KiB: upload {upload_ms} ms, download {download_ms} ms");

    // History carries it too; deleting the message removes it at the host.
    let page = member.history(id, general, None, 10).unwrap();
    let posted = page
        .messages
        .iter()
        .find(|h| h.message_id == sent.message_id)
        .unwrap();
    assert_eq!(posted.attachments[0].attachment_id, upload);
    owner.delete_message(id, general, sent.message_id).unwrap();
    let gone = member.download(id, general, a, &out);
    assert!(
        matches!(&gone, Err(zaun_client::Error::Refused { code, .. }) if code == "NOT_FOUND"),
        "{gone:?}"
    );

    owner.close();
    member.close();
    drop(host);
}
