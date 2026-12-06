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
use zaun_client::{
    AudioPlayer, AudioPlayerEvent, AudioPlayerStatus, AudioResource, Client, Error, Event,
    FfmpegOptions, VoiceEvent, VoiceOptions, VoiceSession,
};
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

/// Each member's socket on its own loopback address, so a leaked direct path would have an
/// address of its own (the relay is 127.0.0.1).
fn on(ip: u8, allow_direct: bool) -> VoiceOptions {
    VoiceOptions {
        allow_direct,
        host_ip: Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, ip))),
        consent: Some(IcePolicy::Direct),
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

    // B and C take the default: relayed only. A also accepts a direct path.
    let t0 = owner.now_ms();
    let vb = owner
        .community(id)
        .channel(lounge)
        .join_with(on(3, false))
        .unwrap();
    let join_b = owner.now_ms() - t0;
    let vc = c
        .community(id)
        .channel(lounge)
        .join_with(on(4, false))
        .unwrap();
    let (k, ms) = heard(&c, &vb, &vc, me_b, "b-to-c", Duration::from_secs(30))
        .expect("C never heard B through the relay");
    println!(
        "turn: B joined (allocation included) in {join_b} ms; C heard B's frame {k} after {ms} ms"
    );
    heard(&owner, &vc, &vb, me_c, "c-to-b", Duration::from_secs(30))
        .expect("B never heard C through the relay");

    // A relayed member and one that also offers a direct path still connect.
    let va = a
        .community(id)
        .channel(lounge)
        .join_with(on(2, true))
        .unwrap();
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
        .unwrap()
        .id();
    ready(&owner, id);
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();

    // Even with a direct path accepted, `relay` allows none: the join fails.
    for direct in [false, true] {
        let t0 = owner.now_ms();
        let text = match owner.community(id).channel(lounge).join_with(on(3, direct)) {
            Err(Error::Voice(text)) => text,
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
            .community(id)
            .channel(lounge)
            .data()
            .map(|ch| ch.voice_participants.unwrap_or_default());
        if roster.as_ref().is_some_and(Vec::is_empty) {
            break;
        }
    }
    assert_eq!(roster.map(|r| r.len()), Some(0), "still in the channel");
    owner.close();
    host.stop();
}

/// A host whose only relay is `url`, relay-only, with an owner and one more member in a voice
/// channel: (host, owner, other, community, channel).
fn relayed_host(
    dir: &Path,
    smp: &str,
    url: &str,
) -> (
    Host,
    Client,
    Client,
    CommunityId,
    zaun_client::protocol::ids::ChannelId,
) {
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(dir.join("host"), host_key, passphrase, vec![smp.into()]);
    config.creation = CreationPolicy::Open;
    config.voice = Some(VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![url.into()],
            username: Some(TURN_USER.into()),
            credential: Some(TURN_CREDENTIAL.into()),
        }],
        ice_policy: IcePolicy::Relay,
    });
    let host = Host::start(config).unwrap();
    let owner = client(dir, "owner", smp);
    let id = owner
        .create_community(host.address(), host_public, "Over TCP", "Owner")
        .unwrap()
        .id();
    ready(&owner, id);
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let other = client(dir, "other", smp);
    let link = owner.community(id).create_invite(0, None).unwrap();
    assert_eq!(other.join(&link, "Other").unwrap().id(), id);
    ready(&other, id);
    (host, owner, other, id, lounge)
}

#[test]
#[ignore = "needs a local smp-server and coturn with TLS: set ZAUN_LIVE_SMP, ZAUN_LIVE_TURN, \
            ZAUN_LIVE_TURNS, ZAUN_LIVE_TURNS_CA"]
fn members_talk_through_a_turn_relay_over_tls_and_over_tcp() {
    let Some(smp) = local("ZAUN_LIVE_SMP", |v| {
        v.rsplit_once('@').map_or("", |(_, h)| h)
    }) else {
        return;
    };
    let Some(turn) = local("ZAUN_LIVE_TURN", |v| v.strip_prefix("turn:").unwrap_or("")) else {
        return;
    };
    let Some(turns) = local("ZAUN_LIVE_TURNS", |v| {
        v.strip_prefix("turns:").unwrap_or("")
    }) else {
        return;
    };
    // The test's own authority (made for this run, never committed); DER.
    let ca = std::fs::read(std::env::var("ZAUN_LIVE_TURNS_CA").unwrap()).unwrap();
    let pid = std::fs::read_to_string(std::env::var("ZAUN_LIVE_TURN_PIDFILE").unwrap())
        .unwrap()
        .trim()
        .to_owned();
    let tcp = format!("{turn}?transport=tcp");

    for (leg, url) in [("tls", &turns), ("tcp", &tcp)] {
        let dir = tempfile::tempdir().unwrap();
        let (host, owner, other, id, lounge) = relayed_host(dir.path(), &smp, url);
        let opts = |ip| VoiceOptions {
            turn_tls_roots: vec![ca.clone()],
            ..on(ip, false)
        };
        let t0 = owner.now_ms();
        let vb = owner
            .community(id)
            .channel(lounge)
            .join_with(opts(3))
            .unwrap();
        let join_b = owner.now_ms() - t0;
        let vc = other
            .community(id)
            .channel(lounge)
            .join_with(opts(4))
            .unwrap();
        let me_b = owner.community(id).me().unwrap().id();
        let me_c = other.community(id).me().unwrap().id();
        let (k, ms) = heard(&other, &vb, &vc, me_b, "b-to-c", Duration::from_secs(30))
            .unwrap_or_else(|| panic!("{leg}: C never heard B through the relay"));
        println!("turn {leg}: B joined in {join_b} ms; C heard B's frame {k} after {ms} ms");
        heard(&owner, &vc, &vb, me_c, "c-to-b", Duration::from_secs(30))
            .unwrap_or_else(|| panic!("{leg}: B never heard C through the relay"));

        // Frozen, the relay carries nothing, and there is no other path.
        signal(&pid, "-STOP");
        std::thread::sleep(Duration::from_millis(300));
        while vc.next_event(Duration::from_millis(20)).is_some() {}
        let leaked = heard(&other, &vb, &vc, me_b, "frozen", Duration::from_secs(3));
        signal(&pid, "-CONT");
        assert_eq!(leaked, None, "{leg}: C heard B while the relay was frozen");
        assert_eq!((vb.frames_refused(), vc.frames_refused()), (0, 0));
        vc.leave().unwrap();

        if leg == "tls" {
            // Without the test's authority the relay's certificate does not verify: the join
            // is refused, and the text names neither the address nor the credential.
            let text = match other.community(id).channel(lounge).join_with(on(5, false)) {
                Err(Error::Voice(text)) => text,
                Err(e) => panic!("expected a refusal, got {e}"),
                Ok(_) => panic!("joined through a relay whose certificate does not verify"),
            };
            println!("turn tls: untrusted relay refused: {text}");
            assert!(text.contains("certificate"), "{text}");
            assert!(!text.contains("127.0.0.1") && !text.contains(TURN_CREDENTIAL));
        }
        vb.leave().unwrap();
        owner.close();
        other.close();
        host.stop();
    }
}

/// The ffmpeg processes this test process started.
fn ffmpeg_children() -> usize {
    let me = std::process::id().to_string();
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("stat")).ok())
        .filter(|stat| {
            let Some((comm, rest)) = stat.split_once(") ") else {
                return false;
            };
            let ppid = rest.split(' ').nth(1).unwrap_or("");
            comm.ends_with("(ffmpeg") && ppid == me
        })
        .count()
}

/// Audio frames `to` hears from `speaker` within `within`, with when each arrived.
fn frames_from(
    clock: &Client,
    to: &VoiceSession,
    speaker: MemberId,
    within: Duration,
) -> Vec<(Vec<u8>, u64)> {
    let end = clock.now_ms() + u64::try_from(within.as_millis()).unwrap();
    let mut out = Vec::new();
    while clock.now_ms() < end {
        if let Some(VoiceEvent::Audio { member, frame }) = to.next_event(Duration::from_millis(20))
            && member == speaker
        {
            out.push((frame, clock.now_ms()));
        }
    }
    out
}

#[test]
#[ignore = "needs a local smp-server, coturn and ffmpeg: set ZAUN_LIVE_SMP, ZAUN_LIVE_TURN"]
fn a_bot_plays_files_into_a_relayed_voice_channel() {
    let Some(smp) = local("ZAUN_LIVE_SMP", |v| {
        v.rsplit_once('@').map_or("", |(_, h)| h)
    }) else {
        return;
    };
    let Some(turn) = local("ZAUN_LIVE_TURN", |v| v.strip_prefix("turn:").unwrap_or("")) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    // A 2 s tone as Ogg Opus, 20 ms packets.
    let tone = dir.path().join("tone.opus");
    let made = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
        ])
        .args([
            "-c:a",
            "libopus",
            "-b:a",
            "64k",
            "-frame_duration",
            "20",
            "-ar",
            "48000",
            "-ac",
            "2",
        ])
        .arg(&tone)
        .status()
        .unwrap();
    assert!(made.success());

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
            credential: Some(TURN_CREDENTIAL.into()),
        }],
        ice_policy: IcePolicy::Relay,
    });
    let host = Host::start(config).unwrap();
    let bot = client(dir.path(), "bot", &smp);
    let id = bot
        .create_community(host.address(), host_public, "Music", "Bot")
        .unwrap()
        .id();
    ready(&bot, id);
    let lounge = bot
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let general = bot
        .community(id)
        .create_channel("general", ChannelKind::Text)
        .unwrap()
        .id();
    let c = client(dir.path(), "c", &smp);
    let link = bot.community(id).create_invite(0, None).unwrap();
    assert_eq!(c.join(&link, "C").unwrap().id(), id);
    ready(&c, id);
    let me_bot = bot.community(id).me().unwrap().id();

    // `.join()` on a voice channel; a text channel is not one.
    let community = bot.community(id);
    assert!(matches!(
        community.channel(general).join(),
        Err(Error::Voice(_))
    ));
    assert_eq!(community.voice_channels().len(), 1);
    let channel = community.channel_by_name("lounge").unwrap();
    assert!(channel.is_voice());
    let vbot = channel.join_with(agreed()).unwrap();
    let vc = c.community(id).channel(lounge).join_with(agreed()).unwrap();
    let deadline = c.now_ms() + 30_000;
    while c.now_ms() < deadline {
        if let Some(VoiceEvent::Connected(m)) = vc.next_event(Duration::from_millis(50))
            && m == me_bot
        {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(600)); // the first epoch activates

    // The Ogg Opus file is sent as it is, in real time.
    let player = AudioPlayer::new().unwrap();
    vbot.subscribe(&player);
    player.play(AudioResource::file(&tone, FfmpegOptions::default()).unwrap());
    let got = frames_from(&c, &vc, me_bot, Duration::from_secs(4));
    let sound: Vec<_> = got
        .iter()
        .filter(|(f, _)| f[..] != [0xf8, 0xff, 0xfe])
        .collect();
    let span = sound.last().unwrap().1 - sound.first().unwrap().1;
    println!(
        "player: C heard {} packets of the 2 s file over {span} ms, then {} silence",
        sound.len(),
        got.len() - sound.len()
    );
    assert!((95..=101).contains(&sound.len()), "{}", sound.len());
    assert!((1_700..=2_600).contains(&span), "{span} ms");
    let mut ended = false;
    while let Some(e) = player.next_event(Duration::from_millis(200)) {
        ended |= matches!(e, AudioPlayerEvent::TrackEnd { title } if title.as_deref() == Some("tone.opus"));
    }
    assert!(ended);
    assert_eq!(player.status(), AudioPlayerStatus::Idle);

    // Through ffmpeg (a gain asks for it): pause holds it, unpause resumes, stop ends it and
    // the ffmpeg process is gone.
    let gain = FfmpegOptions {
        volume: Some(0.5),
        ..FfmpegOptions::default()
    };
    player.play(AudioResource::file(&tone, gain).unwrap());
    assert!(!frames_from(&c, &vc, me_bot, Duration::from_millis(400)).is_empty());
    assert_eq!(ffmpeg_children(), 1);
    assert!(player.pause());
    std::thread::sleep(Duration::from_millis(250)); // the few silence frames
    let _ = frames_from(&c, &vc, me_bot, Duration::from_millis(100));
    let paused = frames_from(&c, &vc, me_bot, Duration::from_millis(500));
    assert!(paused.is_empty(), "{} frames while paused", paused.len());
    assert!(player.unpause());
    assert!(!frames_from(&c, &vc, me_bot, Duration::from_millis(400)).is_empty());
    player.stop();
    let mut idle = false;
    while let Some(e) = player.next_event(Duration::from_millis(500)) {
        idle |= matches!(
            e,
            AudioPlayerEvent::StateChange {
                to: AudioPlayerStatus::Idle,
                ..
            }
        );
    }
    assert!(idle);
    assert_eq!(ffmpeg_children(), 0, "ffmpeg still running after stop");
    println!("player: ffmpeg path paused, resumed and stopped; no ffmpeg left");

    drop(player);
    vc.leave().unwrap();
    vbot.leave().unwrap();
    bot.close();
    c.close();
    host.stop();
}

/// The user agreed to join voice on these test hosts, whatever their `ice_policy`.
fn agreed() -> VoiceOptions {
    VoiceOptions {
        consent: Some(IcePolicy::Direct),
        ..Default::default()
    }
}
