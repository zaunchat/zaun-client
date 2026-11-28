//! Voice through a real TURN relay (coturn) on loopback: members who did not opt into direct
//! paths are relayed, and their media stops when the relay stops, so it never went direct.
//!
//! ```sh
//! # a LOCAL relay and TURN server only; the credential is a test-only one
//! turnserver -n --listening-ip=127.0.0.1 --relay-ip=127.0.0.1 --listening-port=3478 \
//!   --lt-cred-mech --user=zaun:test-only --realm=zaun.test --allow-loopback-peers \
//!   --no-tls --no-dtls --no-cli --pidfile="$DIR/turn.pid" &
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>
//! export ZAUN_LIVE_TURN=turn:127.0.0.1:3478 ZAUN_LIVE_TURN_PIDFILE="$DIR/turn.pid"
//! cargo test -p zaun-client --test live_turn -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use zaun_client::protocol::command::object::{IcePolicy, IceServer};
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::ids::{CommunityId, MemberId};
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Event, VoiceEvent, VoiceOptions, VoiceSession};
use zaun_community_engine::{CreationPolicy, VoiceConfig};
use zaun_host::{Host, HostConfig, Passphrase};

/// The test-only credential the coturn above is started with.
const TURN_USER: &str = "zaun";
const TURN_CREDENTIAL: &str = "test-only";

fn local(var: &str, host_of: impl Fn(&str) -> &str) -> Option<String> {
    let v = std::env::var(var).ok()?;
    assert!(
        host_of(&v).starts_with("127.0.0.1:"),
        "live tests only use local servers, got {var}={v}"
    );
    Some(v)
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

fn ready(c: &Client, community: CommunityId) {
    let deadline = c.now_ms() + 60_000;
    while c.now_ms() < deadline {
        if let Some(Event::Ready(id)) = c.next_event(Duration::from_millis(200))
            && id == community
        {
            return;
        }
    }
    panic!("no Ready within 60 s");
}

/// Each member's socket on its own loopback address, so a leaked direct path would have an
/// address of its own (the relay is 127.0.0.1).
fn on(ip: u8, allow_direct: bool) -> VoiceOptions {
    VoiceOptions {
        allow_direct,
        host_ip: Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, ip))),
        ..VoiceOptions::default()
    }
}

/// Sends numbered frames from `from` for up to `within`; the first number `to` hears from
/// `speaker`, and when.
fn heard(
    clock: &Client,
    from: &VoiceSession,
    to: &VoiceSession,
    speaker: MemberId,
    tag: &str,
    within: Duration,
) -> Option<(u32, u64)> {
    let start = clock.now_ms();
    let end = start + u64::try_from(within.as_millis()).unwrap();
    let mut n = 0u32;
    while clock.now_ms() < end {
        n += 1;
        from.send_audio(format!("{tag} {n}").as_bytes());
        while let Some(e) = to.next_event(Duration::from_millis(20)) {
            if let VoiceEvent::Audio { member, frame } = &e
                && *member == speaker
            {
                let text = String::from_utf8(frame.clone()).unwrap();
                if let Some((t, k)) = text.rsplit_once(' ')
                    && t == tag
                {
                    return Some((k.parse().unwrap(), clock.now_ms() - start));
                }
            }
        }
    }
    None
}

fn signal(pid: &str, sig: &str) {
    let ok = Command::new("kill")
        .args([sig, pid])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill {sig} {pid}");
}

#[test]
#[ignore = "needs a local smp-server and coturn: set ZAUN_LIVE_SMP, ZAUN_LIVE_TURN"]
fn members_talk_through_a_turn_relay_and_never_directly_unless_they_opted_in() {
    let Some(smp) = local("ZAUN_LIVE_SMP", |v| {
        v.rsplit_once('@').map_or("", |(_, h)| h)
    }) else {
        return;
    };
    let Some(turn) = local("ZAUN_LIVE_TURN", |v| v.strip_prefix("turn:").unwrap_or("")) else {
        return;
    };
    let pid = std::fs::read_to_string(std::env::var("ZAUN_LIVE_TURN_PIDFILE").unwrap())
        .unwrap()
        .trim()
        .to_owned();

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
    // `all`: relays, and direct paths for members who accept them.
    config.voice = Some(VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![turn],
            username: Some(TURN_USER.into()),
            credential: Some(TURN_CREDENTIAL.into()),
        }],
        ice_policy: IcePolicy::All,
    });
    let host = Host::start(config).unwrap();

    let owner = client(dir.path(), "owner", &smp);
    let id = owner
        .create_community(host.address(), host_public, "Relayed", "Owner")
        .unwrap();
    ready(&owner, id);
    let lounge = owner
        .create_channel(id, "lounge", ChannelKind::Voice, None)
        .unwrap()
        .channel_id;
    let a = client(dir.path(), "a", &smp);
    let c = client(dir.path(), "c", &smp);
    for (who, name) in [(&a, "A"), (&c, "C")] {
        let link = owner.create_invite(id, 0, None).unwrap();
        assert_eq!(who.join(&link, name).unwrap(), id);
        ready(who, id);
    }
    let (me_a, me_b, me_c) = (
        a.community(&id).unwrap().me,
        owner.community(&id).unwrap().me,
        c.community(&id).unwrap().me,
    );

    // B and C take the default: relayed only. A also accepts a direct path.
    let t0 = owner.now_ms();
    let vb = owner.join_voice(id, lounge, on(3, false)).unwrap();
    let join_b = owner.now_ms() - t0;
    let vc = c.join_voice(id, lounge, on(4, false)).unwrap();
    let (k, ms) = heard(&c, &vb, &vc, me_b, "b-to-c", Duration::from_secs(30))
        .expect("C never heard B through the relay");
    println!(
        "turn: B joined (allocation included) in {join_b} ms; C heard B's frame {k} after {ms} ms"
    );
    heard(&owner, &vc, &vb, me_c, "c-to-b", Duration::from_secs(30))
        .expect("B never heard C through the relay");

    // A relayed member and one that also offers a direct path still connect.
    let va = a.join_voice(id, lounge, on(2, true)).unwrap();
    let (_, ms) = heard(&a, &vb, &va, me_b, "b-to-a", Duration::from_secs(30))
        .expect("A (direct allowed) never heard B (relayed)");
    println!("turn: A, with a direct path too, heard relayed B after {ms} ms");
    heard(&owner, &va, &vb, me_a, "a-to-b", Duration::from_secs(30))
        .expect("B (relayed) never heard A (direct allowed)");

    // Freeze the relay: B and C's media stops, so it only ever went through it.
    signal(&pid, "-STOP");
    std::thread::sleep(Duration::from_millis(300));
    while vc.next_event(Duration::from_millis(20)).is_some() {}
    let leaked = heard(&c, &vb, &vc, me_b, "frozen", Duration::from_secs(3));
    signal(&pid, "-CONT");
    assert_eq!(
        leaked, None,
        "C heard B while the relay was frozen: a direct path"
    );
    let back = heard(&c, &vb, &vc, me_b, "thawed", Duration::from_secs(20));
    println!("turn: with the relay back, C heard B again: {back:?}");

    va.leave().unwrap();
    vc.leave().unwrap();
    vb.leave().unwrap();
    owner.close();
    a.close();
    c.close();
    host.stop();
}

#[test]
#[ignore = "needs a local smp-server and coturn: set ZAUN_LIVE_SMP, ZAUN_LIVE_TURN"]
fn a_relay_that_refuses_the_credential_fails_the_join_and_never_goes_direct() {
    let Some(smp) = local("ZAUN_LIVE_SMP", |v| {
        v.rsplit_once('@').map_or("", |(_, h)| h)
    }) else {
        return;
    };
    let Some(turn) = local("ZAUN_LIVE_TURN", |v| v.strip_prefix("turn:").unwrap_or("")) else {
        return;
    };
    let wrong = "not-the-test-credential";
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
    config.voice = Some(VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![turn],
            username: Some(TURN_USER.into()),
            credential: Some(wrong.into()),
        }],
        ice_policy: IcePolicy::Relay,
    });
    let host = Host::start(config).unwrap();
    let owner = client(dir.path(), "owner", &smp);
    let id = owner
        .create_community(host.address(), host_public, "Refused", "Owner")
        .unwrap();
    ready(&owner, id);
    let lounge = owner
        .create_channel(id, "lounge", ChannelKind::Voice, None)
        .unwrap()
        .channel_id;

    // Even with a direct path accepted, `relay` allows none: the join fails.
    for direct in [false, true] {
        let t0 = owner.now_ms();
        let text = match owner.join_voice(id, lounge, on(3, direct)) {
            Err(zaun_client::Error::Voice(text)) => text,
            Err(e) => panic!("expected a relay refusal, got {e}"),
            Ok(_) => panic!("joined without a relay"),
        };
        println!("turn: refused in {} ms: {text}", owner.now_ms() - t0);
        assert!(text.contains("TURN relay"), "{text}");
        assert!(
            !text.contains("127.0.0.1") && !text.contains(wrong),
            "{text}"
        );
    }
    // The member left again: the roster is empty.
    let deadline = owner.now_ms() + 10_000;
    let mut roster = None;
    while owner.now_ms() < deadline {
        let _ = owner.next_event(Duration::from_millis(100));
        roster = owner
            .community(&id)
            .unwrap()
            .channels
            .get(&lounge)
            .map(|ch| ch.voice_participants.clone().unwrap_or_default());
        if roster.as_ref().is_some_and(Vec::is_empty) {
            break;
        }
    }
    assert_eq!(roster.map(|r| r.len()), Some(0), "still in the channel");
    owner.close();
    host.stop();
}
