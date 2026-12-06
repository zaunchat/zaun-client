//! Voice over a real `zaun-host` and a local `smp-server`: three members in a voice channel,
//! WebRTC between them over 127.0.0.1, every frame sealed end to end (ADR-0018).
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live_voice -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::time::Duration;

use zaun_client::protocol::command::object::IcePolicy;
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::ids::{CommunityId, MemberId};
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Error, Event, VoiceEvent, VoiceOptions, VoiceSession};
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
        .all_channels(true)
        .start()
        .unwrap()
}

fn ready(c: &Client, community: CommunityId) {
    let deadline = c.now_ms() + 60_000;
    while c.now_ms() < deadline {
        if let Some(Event::Ready(c)) = c.next_event(Duration::from_millis(200))
            && c.id() == community
        {
            return;
        }
    }
    panic!("no Ready within 60 s");
}

/// Direct paths over loopback: this test's network has nothing else.
fn direct() -> VoiceOptions {
    VoiceOptions {
        allow_direct: true,
        host_ip: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        consent: Some(IcePolicy::Direct),
        ..VoiceOptions::default()
    }
}

/// Sends numbered frames from `from` until `to` hears one from `speaker`; returns its number
/// and the time it took. Other events at `to` are handed to `seen`.
fn until_heard(
    clock: &Client,
    from: &VoiceSession,
    to: &VoiceSession,
    speaker: MemberId,
    tag: &str,
    mut seen: impl FnMut(&VoiceEvent),
) -> (u32, u64) {
    let start = clock.now_ms();
    let mut n = 0u32;
    while clock.now_ms() < start + 30_000 {
        n += 1;
        from.send_audio(format!("{tag} {n}").as_bytes());
        while let Some(e) = to.next_event(Duration::from_millis(20)) {
            if let VoiceEvent::Audio { member, frame } = &e
                && *member == speaker
            {
                let text = String::from_utf8(frame.clone()).unwrap();
                let (t, k) = text.rsplit_once(' ').unwrap();
                if t == tag {
                    let k: u32 = k.parse().unwrap();
                    assert!(k <= n, "a frame that was never sent: {text}");
                    return (k, clock.now_ms() - start);
                }
            }
            seen(&e);
        }
    }
    panic!("no {tag} frame within 30 s");
}

fn drain_events(s: &VoiceSession) -> Vec<VoiceEvent> {
    let mut all = Vec::new();
    while let Some(e) = s.next_event(Duration::from_millis(50)) {
        all.push(e);
    }
    all
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn three_members_talk_in_a_voice_channel_end_to_end_encrypted() {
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

    let owner = client(dir.path(), "owner", &smp);
    let id = owner
        .create_community(host.address(), host_public, "Voice", "Owner")
        .unwrap()
        .id();
    ready(&owner, id);
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let a = client(dir.path(), "a", &smp);
    let c = client(dir.path(), "c", &smp);
    for (who, name) in [(&a, "A"), (&c, "C")] {
        let link = owner.community(id).create_invite(0, None).unwrap();
        assert_eq!(who.join(&link, name).unwrap().id(), id);
        ready(who, id);
    }
    let (me_a, me_b, me_c) = (
        a.community(id).me().unwrap().id(),
        owner.community(id).me().unwrap().id(),
        c.community(id).me().unwrap().id(),
    );

    // The host has no TURN relay: without the application's consent the join is refused,
    // and the member is not left in the channel.
    match a.community(id).channel(lounge).join_with(VoiceOptions {
        consent: Some(IcePolicy::Direct),
        ..VoiceOptions::default()
    }) {
        Err(Error::Voice(text)) => assert!(text.contains("IP address"), "{text}"),
        Err(e) => panic!("expected a local refusal, got {e}"),
        Ok(_) => panic!("a direct join without consent was accepted"),
    }

    // A joins, then B (the owner): B offers A a connection and both rekey.
    let t0 = a.now_ms();
    let va = a.community(id).channel(lounge).join_with(direct()).unwrap();
    let join_a = a.now_ms() - t0;
    let t1 = owner.now_ms();
    let vb = owner
        .community(id)
        .channel(lounge)
        .join_with(direct())
        .unwrap();
    let join_b = owner.now_ms() - t1;
    let (k, b_heard_a) = until_heard(&owner, &va, &vb, me_a, "a-to-b", |_| {});
    let first_frame_ms = owner.now_ms() - t1;
    println!(
        "voice: A joined in {join_a} ms, B in {join_b} ms; B heard A's frame {k} \
         {b_heard_a} ms after A started sending, {first_frame_ms} ms after B's join began"
    );
    let (_, a_heard_b) = until_heard(&a, &vb, &va, me_b, "b-to-a", |_| {});
    println!("voice: A heard B {a_heard_b} ms after B started sending");
    // The application never sees key material in its events.
    assert!(drain_events(&va).iter().all(|e| match e {
        VoiceEvent::Joined(p) | VoiceEvent::Updated(p) =>
            p.key_package.is_none() && p.member_public_key.is_none(),
        _ => true,
    }));

    // C joins: A rekeys for it, and C hears A.
    let mut a_epochs = Vec::new();
    let vc = c.community(id).channel(lounge).join_with(direct()).unwrap();
    let (_, c_heard_a) = until_heard(&c, &va, &vc, me_a, "a-to-c", |_| {});
    println!("voice: C heard A {c_heard_a} ms after A started sending to it");
    for e in drain_events(&va) {
        if let VoiceEvent::Rekeyed(epoch) = e {
            a_epochs.push(epoch);
        }
    }
    let joined_epoch = *a_epochs.last().expect("A rekeyed when C joined");

    // C leaves: A rekeys without it, and B still hears A under the new epoch.
    vc.leave().unwrap();
    let deadline = a.now_ms() + 30_000;
    let mut left_epoch = None;
    while left_epoch.is_none() && a.now_ms() < deadline {
        match va.next_event(Duration::from_millis(100)) {
            Some(VoiceEvent::Rekeyed(e)) if e > joined_epoch => left_epoch = Some(e),
            Some(VoiceEvent::Left { member, .. }) => assert_eq!(member, me_c),
            _ => {}
        }
    }
    let left_epoch = left_epoch.expect("A rekeyed when C left");
    std::thread::sleep(Duration::from_millis(600)); // B says it has the keys, then they seal
    let (_, after) = until_heard(&owner, &va, &vb, me_a, "after-c-left", |_| {});
    println!("voice: after C left, A moved to epoch {left_epoch}; B heard A within {after} ms");

    // The cache shows the roster without key material.
    let roster = owner.community(id).channel(lounge).participants();
    assert!(roster.iter().any(|p| p.member_id == me_a));
    assert!(roster.iter().all(|p| p.key_package.is_none()));

    // Each member pinned the keys it saw, on disk, and the fingerprints people would compare
    // match each member's own.
    for (seer, seen, who) in [(&owner, me_a, &a), (&a, me_c, &c), (&c, me_b, &owner)] {
        let pinned = seer.community(id).member(seen).fingerprint();
        assert!(pinned.is_some(), "no pin for {seen:?}");
        assert_eq!(pinned, who.community(id).member(seen).fingerprint());
    }
    assert_eq!(
        a.community(id)
            .member(MemberId::from_bytes([0; 16]))
            .fingerprint(),
        None
    );
    let state = std::fs::read_to_string(
        dir.path()
            .join("c")
            .join("zaun")
            .join(id.to_b64())
            .join("state.json"),
    )
    .unwrap();
    assert!(
        state.contains(&me_a.to_b64()) && state.contains(&me_b.to_b64()),
        "{state}"
    );
    // After a restart C still holds the same pins.
    let pinned_a = c.community(id).member(me_a).fingerprint();
    c.close();
    let c = client(dir.path(), "c", &smp);
    let deadline = c.now_ms() + 30_000;
    while !c.communities().iter().any(|x| x.id() == id) && c.now_ms() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(c.community(id).member(me_a).fingerprint(), pinned_a);

    // Epochs seal only once their peers have them: no frame failed through the joins and
    // the leave.
    assert_eq!((va.frames_refused(), vb.frames_refused()), (0, 0));

    vb.leave().unwrap();
    va.leave().unwrap();
    owner.close();
    a.close();
    c.close();
    host.stop();
}
