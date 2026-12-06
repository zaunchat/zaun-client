//! The WebAssembly build in Node.js as a member, against a real `zaun-host` and a native owner
//! over a local `smp-server`: join, posts both ways, the cache, a refusal, a restart from a
//! snapshot and its changes, and a timeout. Build the JS package first
//! (`scripts/build-zaun-js.sh`).
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live_js -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use zaun_client::protocol::crypto::SecretKey;
use zaun_client::{Client, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

fn local_xftp() -> Option<String> {
    let xftp = std::env::var("ZAUN_LIVE_XFTP").ok()?;
    let host = xftp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local file server, got {host}"
    );
    Some(xftp)
}

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    let host = smp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local relay, got {host}"
    );
    Some(smp)
}

fn wait<T>(c: &Client, secs: u64, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        if let Some(found) = c.next_event(Duration::from_millis(200)).and_then(&mut pick) {
            return found;
        }
    }
    panic!("no {what} within {secs} s");
}

#[test]
#[ignore = "needs a local smp-server and xftp-server (ZAUN_LIVE_SMP, ZAUN_LIVE_XFTP), Node.js and the built JS package"]
fn a_node_member_over_wasm_talks_with_a_native_owner_through_a_real_host() {
    let smp = local_smp().expect("set ZAUN_LIVE_SMP");
    let xftp = local_xftp().expect("set ZAUN_LIVE_XFTP");
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("pkg/node/zaun_client.js");
    assert!(pkg.exists(), "run scripts/build-zaun-js.sh first");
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
    config.xftp_servers = vec![xftp.clone()];
    let host = Host::start(config).unwrap();

    let owner = Client::builder(dir.path().join("owner"))
        .name("Owner")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .relay(&xftp)
        .transfer_timeout(Duration::from_secs(120))
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Live JS", "Owner")
        .unwrap()
        .id();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c.id() == id).then_some(())
    });
    let general = owner.community(id).channels()[0].id();
    let me = owner.community(id).me().unwrap().id();
    let link = owner.community(id).create_invite(0, None).unwrap();

    let mut node = Command::new("node")
        .arg("tests/js/live_member.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
        .env("ZAUN_LIVE_XFTP", &xftp)
        .env("ZAUN_LIVE_LINK", &link)
        .env("ZAUN_LIVE_CHANNEL", general.to_b64())
        .env("ZAUN_LIVE_OWNER", me.to_b64())
        .env("ZAUN_LIVE_DIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(node.stdout.take().unwrap()).lines();
    let mut next = || {
        let line = said.next().expect("node ended early").unwrap();
        println!("node: {line}");
        line
    };

    assert_eq!(next(), format!("joined {}", id.to_b64()));
    let sent = next();
    let sent = sent.strip_prefix("sent ").unwrap().to_owned();
    let m = wait(&owner, 30, "the Node member's post", |e| match e {
        Event::MessageCreate(m) if m.id().to_b64() == sent => Some(m),
        _ => None,
    });
    assert_eq!(m.content(), "hello from node");
    m.reply("welcome node").unwrap();
    assert_eq!(next(), "reply welcome node");
    assert_eq!(next(), "reacted");

    // Node's attachment reaches the owner intact; the owner's reaches Node.
    let attached = next();
    let attached = attached.strip_prefix("attached ").unwrap().to_owned();
    let m = wait(&owner, 60, "the post with Node's file", |e| match e {
        Event::MessageCreate(m) if m.id().to_b64() == attached => Some(m),
        _ => None,
    });
    let got = m.attachments()[0].download(dir.path().join("got")).unwrap();
    assert_eq!(std::fs::read(&got).unwrap(), b"a file from node");
    let mine = dir.path().join("owner.txt");
    std::fs::write(&mine, b"a file from the owner").unwrap();
    owner
        .community(id)
        .channel(general)
        .send_files("here is mine", &[&mine])
        .unwrap();
    assert_eq!(next(), "downloaded owner.txt a file from the owner");
    assert_eq!(next(), "mismatch transfer");
    assert_eq!(next(), "members 2");
    assert_eq!(next(), "refused FORBIDDEN member.kick");

    assert_eq!(
        next(),
        format!("saved {}", id.to_b64()),
        "known as soon as start resolves"
    );
    assert_eq!(next(), format!("restored {}", id.to_b64()));
    let back = next();
    let back = back.strip_prefix("sent ").unwrap().to_owned();
    let m = wait(&owner, 30, "the post after the restart", |e| match e {
        Event::MessageCreate(m) if m.id().to_b64() == back => Some(m),
        _ => None,
    });
    assert_eq!(m.content(), "back from node");

    host.stop();
    let mut stdin = node.stdin.take().unwrap();
    writeln!(stdin, "host stopped").unwrap();
    assert_eq!(next(), "late timeout");
    assert!(node.wait().unwrap().success());
    owner.close();
}

#[test]
#[ignore = "needs a local smp-server (ZAUN_LIVE_SMP), Node.js and the built JS package"]
fn a_node_owner_over_wasm_creates_a_community_and_a_native_member_joins() {
    let Some(smp) = local_smp() else { return };
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("pkg/node/zaun_client.js");
    assert!(pkg.exists(), "run scripts/build-zaun-js.sh first");
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = serde_json::to_value(host_key.public_key()).unwrap();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key,
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    let mut node = Command::new("node")
        .arg("tests/js/live_owner.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
        .env("ZAUN_LIVE_HOST_ADDRESS", host.address())
        .env("ZAUN_LIVE_HOST_KEY", host_public.as_str().unwrap())
        .env("ZAUN_LIVE_DIR", dir.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(node.stdout.take().unwrap()).lines();
    let mut next = || {
        let line = said.next().expect("node ended early").unwrap();
        if !line.starts_with("invite ") {
            println!("node: {line}");
        }
        line
    };

    let created = next();
    let id = created.strip_prefix("created ").unwrap().to_owned();
    let channel = next();
    let lounge = channel.strip_prefix("channel ").unwrap().to_owned();
    assert_eq!(next(), "role helpers");
    let invite = next();
    let link = invite.strip_prefix("invite ").unwrap();

    let member = Client::builder(dir.path().join("member"))
        .name("Member")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let community = member.join(link, "Native member").unwrap();
    assert_eq!(community.id().to_b64(), id);
    assert_eq!(community.name(), "JS owned");
    let lounge = community
        .channels()
        .into_iter()
        .find(|c| c.id().to_b64() == lounge)
        .expect("the member sees the channel Node made");
    assert_eq!(lounge.name(), "lounge");
    assert!(community.role_by_name("helpers").is_some());
    let sent = lounge.send("hi owner").unwrap();
    wait(&member, 30, "the Node owner's reply", |e| match e {
        Event::MessageCreate(m) if m.reply_to() == Some(sent.id()) => {
            (m.content() == "hi member").then_some(())
        }
        _ => None,
    });
    assert_eq!(next(), "replied");
    assert_eq!(next(), format!("saved {id}"));
    let back = next();
    let back = back.strip_prefix("sent ").unwrap().to_owned();
    let m = wait(
        &member,
        30,
        "the owner's post after its restart",
        |e| match e {
            Event::MessageCreate(m) if m.id().to_b64() == back => Some(m),
            _ => None,
        },
    );
    assert_eq!(m.content(), "owner back");
    assert!(node.wait().unwrap().success());
    member.close();
    host.stop();
}

/// Frames `listener` opened from `member` while `speaker` sends a numbered frame every 20 ms
/// for `ms`, or until `enough` of them; each must open to what was sent.
#[allow(
    clippy::disallowed_methods,
    reason = "the test paces frames on the wall clock"
)]
fn frames_from(
    speaker: &zaun_client::VoiceSession,
    listener: &zaun_client::VoiceSession,
    member: &str,
    ms: u64,
    enough: u32,
) -> u32 {
    let start = std::time::Instant::now();
    let (mut n, mut got) = (0u32, 0u32);
    while start.elapsed() < Duration::from_millis(ms) && got < enough {
        n += 1;
        let mut f = vec![0xfc];
        f.extend_from_slice(format!("native frame {n}").as_bytes());
        speaker.send_audio(&f);
        while let Some(e) = listener.next_event(Duration::from_millis(1)) {
            if let zaun_client::VoiceEvent::Audio { member: m, frame } = e
                && m.to_b64() == member
            {
                assert!(
                    frame.starts_with(b"\xfcnode frame "),
                    "a frame from Node opened to something else"
                );
                got += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(18));
    }
    got
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js with werift, and the built JS package"]
#[allow(
    clippy::disallowed_methods,
    reason = "the test paces frames on the wall clock"
)]
fn a_node_member_talks_in_voice_through_the_turn_relay_only() {
    use zaun_client::protocol::command::object::{IcePolicy, IceServer};
    use zaun_client::protocol::model::ChannelKind;
    use zaun_community_engine::VoiceConfig;

    let smp = local_smp().expect("set ZAUN_LIVE_SMP");
    let turn = std::env::var("ZAUN_LIVE_TURN").expect("set ZAUN_LIVE_TURN");
    assert!(turn.starts_with("turn:127.0.0.1:"), "a local relay only");
    let pid = std::fs::read_to_string(std::env::var("ZAUN_LIVE_TURN_PIDFILE").unwrap()).unwrap();
    let coturn = |sig: &str| {
        let ok = Command::new("kill")
            .args([sig, pid.trim()])
            .status()
            .unwrap()
            .success();
        assert!(ok, "kill {sig}");
    };
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("pkg/node/zaun_client.js");
    assert!(pkg.exists(), "run scripts/build-zaun-js.sh first");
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
            username: Some("zaun".into()),
            credential: Some("test-only".into()),
        }],
        ice_policy: IcePolicy::Relay,
    });
    let host = Host::start(config).unwrap();
    let owner = Client::builder(dir.path().join("owner"))
        .name("Owner")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Node voice", "Owner")
        .unwrap()
        .id();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c.id() == id).then_some(())
    });
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let second = Client::builder(dir.path().join("second"))
        .name("Second")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let invite = owner.community(id).create_invite(0, None).unwrap();
    second.join(&invite, "Second").unwrap();
    wait(&second, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c.id() == id).then_some(())
    });
    let link = owner.community(id).create_invite(0, None).unwrap();
    let owner_voice = owner
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();

    // `ZAUN_LIVE_JS_RUNTIME=bun` runs the member in Bun instead.
    let runtime = std::env::var("ZAUN_LIVE_JS_RUNTIME").unwrap_or_else(|_| "node".into());
    let mut node = Command::new(runtime)
        .arg("tests/js/live_voice.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
        .env("ZAUN_LIVE_LINK", &link)
        .env("ZAUN_LIVE_LOUNGE", lounge.to_b64())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pace = node.stdin.take().unwrap();
    let (lines, said) = std::sync::mpsc::channel();
    let out = node.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            println!("node: {line}");
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let next = || {
        said.recv_timeout(Duration::from_secs(90))
            .expect("node ended early")
    };
    let me = next();
    let member = me.strip_prefix("me ").unwrap().to_owned();
    assert_eq!(next(), "in voice");

    // Both ways through the relay: the owner opens Node's frames, Node opens the owner's.
    writeln!(pace, "owner").unwrap();
    let got = frames_from(&owner_voice, &owner_voice, &member, 30_000, 50);
    assert!(got >= 50, "the owner opened {got} frames from Node");
    let mut heard = None;
    let start = std::time::Instant::now();
    while heard.is_none() && start.elapsed() < Duration::from_secs(30) {
        frames_from(&owner_voice, &owner_voice, &member, 200, u32::MAX);
        heard = said.try_recv().ok();
    }
    assert_eq!(heard.as_deref(), Some("heard 1"));

    // The second member joins after Node: it offers, Node answers, and media flows both ways.
    let second_voice = second
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();
    writeln!(pace, "second").unwrap();
    let got = frames_from(&second_voice, &second_voice, &member, 30_000, 50);
    assert!(got >= 50, "the second member opened {got} frames from Node");
    let mut heard = None;
    let start = std::time::Instant::now();
    while heard.is_none() && start.elapsed() < Duration::from_secs(30) {
        frames_from(&owner_voice, &owner_voice, &member, 100, u32::MAX);
        frames_from(&second_voice, &second_voice, &member, 100, u32::MAX);
        heard = said.try_recv().ok();
    }
    assert_eq!(heard.as_deref(), Some("heard 2"));

    // With the relay frozen nothing arrives: Node has no other path.
    coturn("-STOP");
    frames_from(&owner_voice, &owner_voice, &member, 1_000, u32::MAX);
    let frozen = frames_from(&owner_voice, &owner_voice, &member, 3_000, u32::MAX);
    coturn("-CONT");
    assert_eq!(frozen, 0, "frames from Node without the relay");

    // Muted, nothing goes out; unmuted, it does again.
    writeln!(pace, "mute").unwrap();
    assert_eq!(next(), "muted false");
    frames_from(&owner_voice, &owner_voice, &member, 1_000, u32::MAX);
    let muted = frames_from(&owner_voice, &owner_voice, &member, 3_000, u32::MAX);
    assert_eq!(muted, 0, "frames from a muted Node member");
    writeln!(pace, "unmute").unwrap();
    assert_eq!(next(), "unmuted true");
    let back = frames_from(&owner_voice, &owner_voice, &member, 15_000, 10);
    assert!(back >= 10, "Node is heard again ({back})");

    writeln!(pace, "leave").unwrap();
    assert_eq!(
        next(),
        "left refused 0",
        "every native frame opened in Node"
    );
    assert_eq!(next(), "done");
    // Nothing of the stay keeps Node running once the client is closed.
    let mut exited = None;
    for _ in 0..100 {
        exited = node.try_wait().unwrap();
        if exited.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if exited.is_none() {
        let _ = node.kill();
    }
    assert!(
        exited.is_some_and(|s| s.success()),
        "Node did not exit within 10 s of closing"
    );
    assert_eq!(owner_voice.frames_refused(), 0, "every Node frame opened");
    assert_eq!(second_voice.frames_refused(), 0, "every Node frame opened");
    second_voice.leave().unwrap();
    owner_voice.leave().unwrap();
    second.close();
    owner.close();
    host.stop();
}

/// The packets of a one-stream Ogg file, headers included, read page by page (RFC 3533): the
/// test's own reading, so it does not lean on the reader `play` uses.
fn ogg_packets(bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut packets, mut partial, mut at) = (Vec::new(), Vec::new(), 0);
    while at < bytes.len() {
        assert_eq!(&bytes[at..at + 4], b"OggS", "an Ogg page at {at}");
        let segments = usize::from(bytes[at + 26]);
        let mut body = at + 27 + segments;
        for &lace in &bytes[at + 27..at + 27 + segments] {
            let lace = usize::from(lace);
            partial.extend_from_slice(&bytes[body..body + lace]);
            body += lace;
            if lace < 255 {
                packets.push(std::mem::take(&mut partial));
            }
        }
        at = body;
    }
    packets
}

/// Node's frames as `v` opens them for `ms`: markers counted, the rest kept in order.
#[allow(
    clippy::disallowed_methods,
    reason = "the test waits on the wall clock"
)]
fn listen_to(
    v: &zaun_client::VoiceSession,
    member: &str,
    ms: u64,
    markers: &mut u32,
    heard: &mut Vec<Vec<u8>>,
) {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        if let Some(zaun_client::VoiceEvent::Audio { member: m, frame }) =
            v.next_event(Duration::from_millis(20))
            && m.to_b64() == member
        {
            if frame.starts_with(b"\xfczaun marker ") {
                *markers += 1;
            } else {
                heard.push(frame);
            }
        }
    }
}

/// A three-second 440 Hz tone as Ogg Opus in 20 ms packets, made by ffmpeg, and its audio
/// packets (the two header packets dropped).
fn opus_tone(dir: &Path) -> (std::path::PathBuf, Vec<Vec<u8>>) {
    let path = dir.join("tone.opus");
    let made = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi"])
        .args([
            "-i",
            "sine=frequency=440:duration=3",
            "-ac",
            "1",
            "-c:a",
            "libopus",
        ])
        .args([
            "-b:a",
            "32k",
            "-frame_duration",
            "20",
            "-application",
            "audio",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg with libopus on PATH");
    assert!(made.success(), "ffmpeg made the file");
    let mut packets = ogg_packets(&std::fs::read(&path).unwrap());
    assert!(packets[0].starts_with(b"OpusHead") && packets[1].starts_with(b"OpusTags"));
    packets.drain(..2);
    // ffprobe counts the same audio packets (a packet with side data ends its line in a comma).
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "packet=size",
        ])
        .args(["-of", "csv=p=0"])
        .arg(&path)
        .output()
        .expect("ffprobe on PATH");
    let sizes: Vec<usize> = String::from_utf8(probe.stdout)
        .unwrap()
        .lines()
        .map(|l| l.split(',').next().unwrap().trim().parse().unwrap())
        .collect();
    assert_eq!(
        sizes,
        packets.iter().map(Vec::len).collect::<Vec<_>>(),
        "ffprobe reads the same packets"
    );
    assert!(packets.len() >= 150, "three seconds of 20 ms packets");
    (path, packets)
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), ffmpeg with libopus and ffprobe, Node.js with werift, and the built JS package"]
#[allow(
    clippy::disallowed_methods,
    reason = "the test waits on the wall clock"
)]
fn a_node_member_plays_an_ogg_opus_file_and_a_native_member_hears_every_packet() {
    use zaun_client::protocol::command::object::{IcePolicy, IceServer};
    use zaun_client::protocol::model::ChannelKind;
    use zaun_community_engine::VoiceConfig;

    let smp = local_smp().expect("set ZAUN_LIVE_SMP");
    let turn = std::env::var("ZAUN_LIVE_TURN").expect("set ZAUN_LIVE_TURN");
    assert!(turn.starts_with("turn:127.0.0.1:"), "a local relay only");
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("pkg/node/zaun_client.js");
    assert!(pkg.exists(), "run scripts/build-zaun-js.sh first");
    let dir = tempfile::tempdir().unwrap();
    let (file, packets) = opus_tone(dir.path());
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
            username: Some("zaun".into()),
            credential: Some("test-only".into()),
        }],
        ice_policy: IcePolicy::Relay,
    });
    let host = Host::start(config).unwrap();
    let owner = Client::builder(dir.path().join("owner"))
        .name("Owner")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Node player", "Owner")
        .unwrap()
        .id();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c.id() == id).then_some(())
    });
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let link = owner.community(id).create_invite(0, None).unwrap();
    let owner_voice = owner
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();

    let runtime = std::env::var("ZAUN_LIVE_JS_RUNTIME").unwrap_or_else(|_| "node".into());
    let mut node = Command::new(runtime)
        .arg("tests/js/live_play.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
        .env("ZAUN_LIVE_LINK", &link)
        .env("ZAUN_LIVE_LOUNGE", lounge.to_b64())
        .env("ZAUN_LIVE_OPUS", &file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pace = node.stdin.take().unwrap();
    let (lines, said) = std::sync::mpsc::channel();
    let out = node.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            println!("node: {line}");
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let next = || {
        said.recv_timeout(Duration::from_secs(90))
            .expect("node ended early")
    };
    let me = next();
    let member = me.strip_prefix("me ").unwrap().to_owned();
    assert_eq!(next(), "in voice");

    let mut markers = 0u32;
    let mut heard: Vec<Vec<u8>> = Vec::new();
    let listen = |ms: u64, markers: &mut u32, heard: &mut Vec<Vec<u8>>| {
        listen_to(&owner_voice, &member, ms, markers, heard);
    };
    let start = std::time::Instant::now();
    while markers < 10 && start.elapsed() < Duration::from_secs(30) {
        listen(100, &mut markers, &mut heard);
    }
    assert!(
        markers >= 10,
        "the owner opened {markers} markers from Node"
    );
    writeln!(pace, "play").unwrap();

    // The file plays in real time: about three seconds, then whatever is still in flight.
    let mut played = None;
    let start = std::time::Instant::now();
    while played.is_none() && start.elapsed() < Duration::from_secs(30) {
        listen(100, &mut markers, &mut heard);
        played = said.try_recv().ok();
    }
    assert_eq!(
        played,
        Some(format!("played {}", packets.len())),
        "play sent every packet of the file, sealed"
    );
    let start = std::time::Instant::now();
    while heard.len() < packets.len() && start.elapsed() < Duration::from_secs(3) {
        listen(100, &mut markers, &mut heard);
    }
    listen(500, &mut markers, &mut heard);
    let first_difference = heard.iter().zip(&packets).position(|(h, p)| h != p);
    assert!(
        heard.len() == packets.len() && first_difference.is_none(),
        "the owner heard {} of {} packets; first difference at {first_difference:?}",
        heard.len(),
        packets.len()
    );
    assert_eq!(owner_voice.frames_refused(), 0, "every Node frame opened");

    writeln!(pace, "leave").unwrap();
    assert_eq!(next(), "left refused 0");
    assert_eq!(next(), "done");
    let mut exited = None;
    for _ in 0..100 {
        exited = node.try_wait().unwrap();
        if exited.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if exited.is_none() {
        let _ = node.kill();
    }
    assert!(exited.is_some_and(|s| s.success()), "Node exited by itself");
    owner_voice.leave().unwrap();
    owner.close();
    host.stop();
}

/// The user agreed to join voice on these test hosts, whatever their `ice_policy`.
fn agreed() -> zaun_client::VoiceOptions {
    zaun_client::VoiceOptions {
        consent: Some(zaun_client::protocol::command::object::IcePolicy::Direct),
        ..zaun_client::VoiceOptions::default()
    }
}
