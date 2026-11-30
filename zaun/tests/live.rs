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
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Community, Event};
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

fn ready(c: &Client, community: &Community) {
    wait(c, 60, "Ready", |e| {
        matches!(e, Event::Ready(r) if r == *community).then_some(())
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

    // The owner creates the community; it comes back loaded.
    let owner = client(dir.path(), "owner", &smp);
    let community = owner
        .create_community(host.address(), host_public, "Live", "Owner")
        .unwrap();
    assert_eq!(community.name(), "Live");
    assert!(community.is_owner());
    let general = community.channels()[0].clone();

    // A member joins with an invitation.
    let link = community.create_invite(0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    let joined = member.join(&link, "Member").unwrap();
    assert_eq!(joined, community);
    assert_eq!(
        joined.channel_by_name(&general.name()),
        Some(joined.channel(general.id()))
    );
    let me = joined.me().unwrap();

    // A post reaches the owner as an event, and a reply comes back.
    let sent = joined
        .channel(general.id())
        .send("hello from the member")
        .unwrap();
    let m = wait(&owner, 30, "the member's post", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(m),
        _ => None,
    });
    assert_eq!(
        (m.author().id(), m.content()),
        (me.id(), "hello from the member")
    );
    assert_eq!(m.author().display_name(), "Member");
    m.reply("welcome").unwrap();
    wait(&member, 30, "the owner's reply", |e| match e {
        Event::MessageCreate(r) if r.reply_to() == Some(m.id()) => Some(()),
        _ => None,
    });
    let history = joined.channel(general.id()).messages(None, 10).unwrap();
    assert!(history.iter().any(|h| h.content() == "welcome"));

    // Roles: the cache's permission view follows the host's events.
    assert_eq!(community.fetch_members().unwrap().len(), 2);
    let mods = community
        .create_role("mods", Permissions::KICK_MEMBERS)
        .unwrap();
    assert!(!me.can(Permissions::KICK_MEMBERS, None));
    community.member(me.id()).add_role(&mods).unwrap();
    wait(&member, 30, "the role update", |e| match e {
        Event::MemberUpdate(m) if m == me => me.can(Permissions::KICK_MEMBERS, None).then_some(()),
        _ => None,
    });
    assert_eq!(me.roles().iter().filter(|r| r.name() == "mods").count(), 1);
    let news = community
        .create_channel("news", ChannelKind::Announcement)
        .unwrap();
    assert_eq!(news.name(), "news");

    // The member restarts and reconnects from its saved state.
    member.close();
    drop((member, joined, me));
    let member = client(dir.path(), "member", &smp);
    ready(&member, &community);
    assert_eq!(member.communities(), vec![member.community(community.id())]);
    let back = member.community(community.id());
    let me = back.me().unwrap();
    back.channel(general.id()).send("back again").unwrap();

    // The owner kicks the member, who forgets the community.
    community.member(me.id()).kick(Some("test over")).unwrap();
    wait(&member, 30, "the removal", |e| {
        matches!(e, Event::CommunityDelete { community: c, .. } if c == back).then_some(())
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
    let community = owner
        .create_community(host.address(), host_public, "Files", "Owner")
        .unwrap();
    let general = community.channels()[0].clone();
    let link = community.create_invite(0, None).unwrap();
    let member = files_client(dir.path(), "member", &smp, &xftp);
    let theirs = member.join(&link, "Member").unwrap();
    // The welcome named the host's one file server; a client uploading elsewhere is
    // refused before anything is declared or sent.
    let offer = theirs.data().unwrap().attachments.unwrap();
    assert_eq!(offer.file_servers.len(), 1);
    let elsewhere = "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1";
    let stranger = files_client(dir.path(), "stranger", &smp, elsewhere);
    let strangers = stranger
        .join(&community.create_invite(0, None).unwrap(), "Stranger")
        .unwrap();
    let tiny = dir.path().join("tiny.txt");
    std::fs::write(&tiny, b"hi").unwrap();
    let refused = strangers.channel(general.id()).send_files("hi", &[&tiny]);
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
    let sent = general.send_files("a photo", &[&src]).unwrap();
    let upload_ms = owner.now_ms() - started;

    let m = wait(&member, 30, "the post with the photo", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(m),
        _ => None,
    });
    let files = m.attachments();
    assert_eq!(files.len(), 1);
    let a = &files[0];
    assert_eq!((a.name(), a.content_type()), ("photo.png", "image/png"));
    assert_eq!(a.size(), bytes.len() as u64);

    let out = dir.path().join("downloads");
    let started = member.now_ms();
    let saved = a.download(&out).unwrap();
    let download_ms = member.now_ms() - started;
    assert_eq!(saved, out.join("photo.png"));
    assert_eq!(std::fs::read(&saved).unwrap(), bytes);
    eprintln!("300 KiB: upload and post {upload_ms} ms, download {download_ms} ms");

    // History carries it too; deleting the message removes it at the host.
    let history = theirs.channel(general.id()).messages(None, 10).unwrap();
    let posted = history.iter().find(|h| h.id() == sent.id()).unwrap();
    assert_eq!(posted.attachments()[0].id(), a.id());
    sent.delete().unwrap();
    let gone = a.download(&out);
    assert!(
        matches!(&gone, Err(zaun_client::Error::Refused { code, .. }) if code == "NOT_FOUND"),
        "{gone:?}"
    );

    owner.close();
    member.close();
    drop(host);
}
