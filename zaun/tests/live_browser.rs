//! The WebAssembly build in headless Chromium, against a real `zaun-host` and a native owner
//! over a local `smp-server`, reaching it through a local WebSocket tunnel
//! (`tests/browser/server.ts`, the protocol of `worker/`). Needs Node.js, Bun, Chromium
//! (`CHROMIUM`) and the built JS package (`scripts/build-zaun-js.sh`).
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! export CHROMIUM=/path/to/chromium
//! cargo test -p zaun-client --test live_browser -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(
    clippy::disallowed_methods,
    reason = "the test paces frames on the wall clock"
)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use zaun_client::protocol::command::object::{IcePolicy, IceServer};
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::ids::{CommunityId, MemberId};
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Event};
use zaun_client::{VoiceEvent, VoiceSession};
use zaun_community_engine::{CreationPolicy, VoiceConfig};
use zaun_host::{Host, HostConfig, Passphrase};

fn local_smp() -> String {
    let smp = std::env::var("ZAUN_LIVE_SMP").expect("set ZAUN_LIVE_SMP");
    let host = smp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local relay, got {host}"
    );
    smp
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

/// Starts one step of `tests/browser/page.mjs` in Chromium; `config` goes in on stdin, never
/// in a log, and later lines through the returned stdin pace the step.
fn browser(step: &str, config: &serde_json::Value) -> (Child, ChildStdin) {
    browser_in(Engine::Chromium, step, config)
}

/// Which browser a step runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    /// `CHROMIUM`, over the DevTools protocol.
    Chromium,
    /// `FIREFOX`, over WebDriver BiDi.
    Firefox,
}

fn browser_in(engine: Engine, step: &str, config: &serde_json::Value) -> (Child, ChildStdin) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        manifest.join("pkg/web/zaun_client.js").exists(),
        "run scripts/build-zaun-js.sh first"
    );
    let var = match engine {
        Engine::Chromium => "CHROMIUM",
        Engine::Firefox => "FIREFOX",
    };
    let mut child = Command::new("node")
        .arg("tests/browser/drive.mjs")
        .arg(step)
        .current_dir(manifest)
        .env_remove("CHROMIUM")
        .env_remove("FIREFOX")
        .env(
            var,
            std::env::var(var).unwrap_or_else(|_| panic!("set {var}")),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{config}").unwrap();
    (child, stdin)
}

fn owner_and_host(
    dir: &Path,
    smp: &str,
    voice: Option<VoiceConfig>,
) -> (Host, Client, CommunityId) {
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(dir.join("host"), host_key, passphrase, vec![smp.to_owned()]);
    config.creation = CreationPolicy::Open;
    config.voice = voice;
    let host = Host::start(config).unwrap();
    let owner = Client::builder(dir.join("owner"))
        .name("Owner")
        .key("zaun-client-live-test-only")
        .relay(smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Browser", "Owner")
        .unwrap()
        .id();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c.id() == id).then_some(())
    });
    (host, owner, id)
}

#[test]
#[ignore = "needs a local smp-server (ZAUN_LIVE_SMP), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_member_talks_with_a_native_owner_through_a_tunnel() {
    let smp = local_smp();
    let dir = tempfile::tempdir().unwrap();
    let (host, owner, id) = owner_and_host(dir.path(), &smp, None);
    let general = owner.community(id).channels()[0].id();
    let me = owner.community(id).me().unwrap().id();
    let link = owner.community(id).create_invite(0, None).unwrap();
    let config = serde_json::json!({
        "smp": smp, "link": link, "channel": general.to_b64(), "owner": me.to_b64(),
    });
    let (mut page, _pace) = browser("member", &config);
    let mut said = BufReader::new(page.stdout.take().unwrap()).lines();
    let mut next = || {
        let line = said.next().expect("the browser ended early").unwrap();
        println!("browser: {line}");
        line
    };
    assert_eq!(next(), format!("joined {}", id.to_b64()));
    let sent = next();
    let sent = sent.strip_prefix("sent ").unwrap().to_owned();
    let m = wait(&owner, 30, "the browser's post", |e| match e {
        Event::MessageCreate(m) if m.id().to_b64() == sent => Some(m),
        _ => None,
    });
    assert_eq!(m.content(), "hello from the browser");
    m.reply("welcome browser").unwrap();
    assert_eq!(next(), "reply welcome browser");
    assert_eq!(next(), "done");
    assert!(page.wait().unwrap().success());
    owner.close();
    host.stop();
}

fn member(dir: &Path, name: &str, smp: &str, owner: &Client, id: CommunityId) -> Client {
    let c = Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap();
    let link = owner.community(id).create_invite(0, None).unwrap();
    assert_eq!(c.join(&link, name).unwrap().id(), id);
    wait(&c, 60, "Ready", |e| {
        matches!(e, Event::Ready(x) if x.id() == id).then_some(())
    });
    c
}

type Heard = std::collections::BTreeMap<MemberId, u32>;

thread_local! {
    /// Who left, as the listeners heard while [`pump`] was counting frames.
    static LEFT: std::cell::RefCell<Vec<MemberId>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether `member` was heard leaving, by `pump` or within `secs` on `v`.
fn saw_leave(v: &VoiceSession, member: &str, secs: u64) -> bool {
    let left = |m: &MemberId| m.to_b64() == member;
    if LEFT.with(|l| l.borrow_mut().drain(..).any(|m| left(&m))) {
        return true;
    }
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        if let Some(VoiceEvent::Left { member: m, .. }) = v.next_event(Duration::from_millis(100))
            && left(&m)
        {
            return true;
        }
    }
    false
}

/// Sends a frame from each of `speakers` every 20 ms for up to `ms`, and counts the frames
/// each of `listeners` opened, by sender, until `done` says enough.
fn pump(
    speakers: &[&VoiceSession],
    listeners: &[&VoiceSession],
    ms: u64,
    mut done: impl FnMut(&[Heard]) -> bool,
) -> Vec<Heard> {
    let mut heard = vec![Heard::new(); listeners.len()];
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    let mut n = 0u32;
    while std::time::Instant::now() < end && !done(&heard) {
        n += 1;
        for s in speakers {
            // Any bytes: they are sealed and opened end to end; the browser's decoder plays
            // only what it can.
            s.send_audio(format!("native frame {n}").as_bytes());
        }
        for (i, l) in listeners.iter().enumerate() {
            while let Some(e) = l.next_event(Duration::from_millis(1)) {
                match e {
                    VoiceEvent::Audio { member, .. } => *heard[i].entry(member).or_insert(0) += 1,
                    VoiceEvent::Left { member, .. } => LEFT.with(|l| l.borrow_mut().push(member)),
                    _ => {}
                }
            }
        }
        std::thread::sleep(Duration::from_millis(18));
    }
    heard
}

fn coturn(sig: &str) {
    let pid = std::fs::read_to_string(std::env::var("ZAUN_LIVE_TURN_PIDFILE").unwrap()).unwrap();
    let ok = Command::new("kill")
        .args([sig, pid.trim()])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill {sig}");
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_talks_with_native_members_through_the_turn_relay_only() {
    // The standard RTCRtpScriptTransform, which Chromium has too.
    talks_through_the_relay(Engine::Chromium, Some("script"));
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_on_the_older_encoded_streams_talks_with_native_members() {
    talks_through_the_relay(Engine::Chromium, Some("streams"));
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js, Bun, Firefox (FIREFOX) and the built JS package"]
fn firefox_talks_with_native_members_through_the_turn_relay_only() {
    talks_through_the_relay(Engine::Firefox, None);
}

/// A browser member in a voice channel with two native members, relayed only: media both
/// ways, nothing while the relay is frozen or the browser muted, no frame that fails to open,
/// and a rejoin and a close. `transform` forces the browser's encoded-transform API.
fn talks_through_the_relay(engine: Engine, transform: Option<&str>) {
    let smp = local_smp();
    let turn = std::env::var("ZAUN_LIVE_TURN").expect("set ZAUN_LIVE_TURN");
    assert!(turn.starts_with("turn:127.0.0.1:"), "a local relay only");
    let dir = tempfile::tempdir().unwrap();
    let voice = VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![turn],
            username: Some("zaun".into()),
            credential: Some("test-only".into()),
        }],
        ice_policy: IcePolicy::All,
    };
    let (host, owner, id) = owner_and_host(dir.path(), &smp, Some(voice));
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let second = member(dir.path(), "second", &smp, &owner, id);
    let link = owner.community(id).create_invite(0, None).unwrap();
    let config = serde_json::json!({
        "smp": smp, "link": link, "lounge": lounge.to_b64(), "transform": transform,
    });

    // The owner is in the channel first: the browser offers.
    let owner_voice = owner
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();
    let (mut page, mut pace) = browser_in(engine, "voice", &config);
    // The browser's lines arrive on a thread, so native frames keep going while it counts.
    let (lines, said) = std::sync::mpsc::channel();
    let out = page.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            println!("browser: {line}");
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let next = || {
        said.recv_timeout(Duration::from_secs(90))
            .expect("the browser ended early")
    };
    // Native frames from `speakers` until the browser says its next line.
    let flowing = |speakers: &[&VoiceSession]| {
        let mut line = None;
        // The speakers listen too, so their queues keep draining (and leaves are seen).
        pump(speakers, speakers, 60_000, |_| {
            line = line.take().or_else(|| said.try_recv().ok());
            line.is_some()
        });
        line.or_else(|| said.try_recv().ok())
            .expect("the browser said nothing while frames went")
    };
    let me = next();
    let browser_member = me.strip_prefix("me ").unwrap().to_owned();
    assert_eq!(next(), "in voice");
    writeln!(pace, "owner").unwrap();
    let from_browser = |h: &Heard| {
        h.iter()
            .find(|(m, _)| m.to_b64() == browser_member)
            .map_or(0, |(_, n)| *n)
    };
    let heard = pump(&[&owner_voice], &[&owner_voice], 30_000, |h| {
        from_browser(&h[0]) > 25
    });
    assert!(
        from_browser(&heard[0]) > 25,
        "the owner opened the browser's frames"
    );
    assert_eq!(flowing(&[&owner_voice]), "flowing 1");
    assert_eq!(
        owner_voice.frames_refused(),
        0,
        "every frame from the browser opened at the owner: none went out unsealed"
    );

    // A second member joins after the browser: it offers, the browser answers.
    let second_voice = second
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();
    writeln!(pace, "second").unwrap();
    let heard = pump(
        &[&owner_voice, &second_voice],
        &[&owner_voice, &second_voice],
        30_000,
        |h| from_browser(&h[1]) > 25,
    );
    assert!(
        from_browser(&heard[1]) > 25,
        "the second member opened the browser's frames"
    );
    assert_eq!(flowing(&[&owner_voice, &second_voice]), "flowing 2");
    // A new epoch seals only once its peers have the keys, and frames go only to peers the
    // sealing epoch was made for: not one frame failed through the joins.
    let steady = (owner_voice.frames_refused(), second_voice.frames_refused());
    assert_eq!(steady, (0, 0), "no frame failed to open around the joins");

    // With the relay frozen nothing arrives: the browser has no other path.
    coturn("-STOP");
    pump(&[&owner_voice], &[&owner_voice], 1_000, |_| false);
    let frozen = pump(&[&owner_voice], &[&owner_voice], 3_000, |_| false);
    coturn("-CONT");
    assert_eq!(
        from_browser(&frozen[0]),
        0,
        "nothing from the browser without the relay"
    );

    // Muted, nothing goes out; unmuted, it does again.
    writeln!(pace, "mute").unwrap();
    assert_eq!(next(), "muted false");
    pump(&[&owner_voice], &[&owner_voice], 1_000, |_| false);
    let muted = pump(&[&owner_voice], &[&owner_voice], 3_000, |_| false);
    assert_eq!(from_browser(&muted[0]), 0, "nothing from a muted browser");
    writeln!(pace, "unmute").unwrap();
    assert_eq!(next(), "unmuted true");
    let back = pump(&[&owner_voice], &[&owner_voice], 15_000, |h| {
        from_browser(&h[0]) > 10
    });
    assert!(from_browser(&back[0]) > 10, "the browser is heard again");

    assert_eq!(
        (owner_voice.frames_refused(), second_voice.frames_refused()),
        steady,
        "no frame failed to open while the membership held still"
    );

    writeln!(pace, "leave").unwrap();
    assert_eq!(
        next(),
        "left refused 0",
        "every native frame opened in the browser"
    );
    assert!(
        saw_leave(&owner_voice, &browser_member, 15),
        "the owner heard the browser leave"
    );

    // Rejoined, then the client closed without leaving: the stay ends with it.
    writeln!(pace, "rejoin").unwrap();
    let again = pump(&[&owner_voice], &[&owner_voice], 30_000, |h| {
        from_browser(&h[0]) > 25
    });
    assert!(
        from_browser(&again[0]) > 25,
        "the browser is heard after rejoining"
    );
    assert_eq!(flowing(&[&owner_voice]), "flowing again");
    writeln!(pace, "close").unwrap();
    assert_eq!(next(), "closed");
    pump(&[&owner_voice], &[&owner_voice], 1_000, |_| false);
    let closed = pump(&[&owner_voice], &[&owner_voice], 3_000, |_| false);
    assert_eq!(from_browser(&closed[0]), 0, "nothing from a closed client");
    assert!(
        saw_leave(&owner_voice, &browser_member, 15),
        "the owner heard the browser leave"
    );
    assert_eq!(next(), "done");
    assert!(page.wait().unwrap().success());
    drop((owner_voice, second_voice));
    owner.close();
    second.close();
    host.stop();
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_join_fails_when_the_relay_refuses_and_names_nothing() {
    let smp = local_smp();
    let turn = std::env::var("ZAUN_LIVE_TURN").expect("set ZAUN_LIVE_TURN");
    assert!(turn.starts_with("turn:127.0.0.1:"), "a local relay only");
    let dir = tempfile::tempdir().unwrap();
    let voice = VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![turn],
            username: Some("zaun".into()),
            credential: Some("not-the-credential".into()),
        }],
        ice_policy: IcePolicy::Relay,
    };
    let (host, owner, id) = owner_and_host(dir.path(), &smp, Some(voice));
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let link = owner.community(id).create_invite(0, None).unwrap();
    let config = serde_json::json!({ "smp": smp, "link": link, "lounge": lounge.to_b64() });
    let (mut page, _pace) = browser("refused", &config);
    let mut said = BufReader::new(page.stdout.take().unwrap()).lines();
    let mut next = || {
        let line = said.next().expect("the browser ended early").unwrap();
        println!("browser: {line}");
        line
    };
    let me = next();
    let browser_member = me.strip_prefix("me ").unwrap().to_owned();
    let refused = next();
    assert!(refused.starts_with("refused voice "), "{refused}");
    for secret in ["127.0.0.1", "3478", "zaun:", "not-the-credential", "turn:"] {
        assert!(!refused.contains(secret), "the refusal names {secret}");
    }
    assert_eq!(next(), "done");
    assert!(page.wait().unwrap().success());
    // The Leave went out: the browser is not in the channel's roster.
    std::thread::sleep(Duration::from_secs(2));
    let roster = owner.community(id).channel(lounge).participants();
    assert!(
        roster
            .iter()
            .all(|p| p.member_id.to_b64() != browser_member),
        "the browser left the channel it could not reach"
    );
    owner.close();
    host.stop();
}

/// Each line `child` prints, as it comes, on a channel (and echoed with `who`).
fn lines_of(child: &mut Child, who: &'static str) -> std::sync::mpsc::Receiver<String> {
    let (lines, said) = std::sync::mpsc::channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            println!("{who}: {line}");
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    said
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js with werift, Bun, Chromium and the built JS package"]
fn a_browser_a_node_member_and_a_native_member_hear_each_other_through_the_relay() {
    let smp = local_smp();
    let turn = std::env::var("ZAUN_LIVE_TURN").expect("set ZAUN_LIVE_TURN");
    assert!(turn.starts_with("turn:127.0.0.1:"), "a local relay only");
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("pkg/node/zaun_client.js")
            .exists(),
        "run scripts/build-zaun-js.sh first"
    );
    let dir = tempfile::tempdir().unwrap();
    let voice = VoiceConfig {
        mesh_max: 8,
        ice_servers: vec![IceServer {
            urls: vec![turn],
            username: Some("zaun".into()),
            credential: Some("test-only".into()),
        }],
        ice_policy: IcePolicy::Relay,
    };
    let (host, owner, id) = owner_and_host(dir.path(), &smp, Some(voice));
    let native = owner.community(id).me().unwrap().id().to_b64();
    let lounge = owner
        .community(id)
        .create_channel("lounge", ChannelKind::Voice)
        .unwrap()
        .id();
    let owner_voice = owner
        .community(id)
        .channel(lounge)
        .join_with(agreed())
        .unwrap();
    let wait_line = |said: &std::sync::mpsc::Receiver<String>, who: &str| {
        said.recv_timeout(Duration::from_secs(90))
            .unwrap_or_else(|_| panic!("{who} ended early"))
    };
    // Native frames while waiting for a line from `said` (the owner always listens, and speaks
    // when `speaks`), and what the owner heard meanwhile.
    let with_owner = |said: &std::sync::mpsc::Receiver<String>, speaks: bool| {
        let mut line = None;
        let speakers: &[&VoiceSession] = if speaks { &[&owner_voice] } else { &[] };
        let heard = pump(speakers, &[&owner_voice], 60_000, |_| {
            line = line.take().or_else(|| said.try_recv().ok());
            line.is_some()
        });
        let line = line
            .or_else(|| said.try_recv().ok())
            .expect("no line while the owner pumped");
        (line, heard.into_iter().next().unwrap())
    };

    // The browser joins after the owner and offers to it.
    let link = owner.community(id).create_invite(0, None).unwrap();
    let config = serde_json::json!({ "smp": smp, "link": link, "lounge": lounge.to_b64() });
    let (mut page, mut page_pace) = browser("mixed", &config);
    let page_said = lines_of(&mut page, "browser");
    let browser_member = wait_line(&page_said, "the browser")
        .strip_prefix("me ")
        .unwrap()
        .to_owned();
    assert_eq!(wait_line(&page_said, "the browser"), "in voice");

    // Node joins last and offers to both.
    let link = owner.community(id).create_invite(0, None).unwrap();
    let mut node = Command::new("node")
        .arg("tests/js/live_mixed.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
        .env("ZAUN_LIVE_LINK", &link)
        .env("ZAUN_LIVE_LOUNGE", lounge.to_b64())
        .env("ZAUN_LIVE_NATIVE", &native)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut node_pace = node.stdin.take().unwrap();
    let node_said = lines_of(&mut node, "node");
    let node_member = wait_line(&node_said, "Node")
        .strip_prefix("me ")
        .unwrap()
        .to_owned();
    assert_eq!(wait_line(&node_said, "Node"), "in voice");
    // The two members other than `me`, sorted, as the scripts list them.
    let others = |me: &str| {
        let mut o = vec![
            browser_member.as_str(),
            native.as_str(),
            node_member.as_str(),
        ];
        o.retain(|m| *m != me);
        o.sort_unstable();
        o.join(",")
    };
    let from = |h: &Heard, member: &str| {
        h.iter()
            .find(|(m, _)| m.to_b64() == member)
            .map_or(0, |(_, n)| *n)
    };

    // The browser has a connection to each of the other two.
    writeln!(page_pace, "connected").unwrap();
    let (line, _) = with_owner(&page_said, true);
    assert_eq!(line, format!("connected {}", others(&browser_member)));

    // The native member hears the browser and Node.
    let heard = pump(&[&owner_voice], &[&owner_voice], 30_000, |h| {
        from(&h[0], &browser_member) > 25 && from(&h[0], &node_member) > 25
    });
    assert!(
        from(&heard[0], &browser_member) > 25 && from(&heard[0], &node_member) > 25,
        "the native member heard both: {heard:?}"
    );

    // Node hears the native member and the browser, and every native frame opened to what
    // was sent.
    writeln!(node_pace, "heard").unwrap();
    let (line, _) = with_owner(&node_said, true);
    assert_eq!(line, format!("heard {} wrong 0", others(&node_member)));

    // The browser hears the native member: Node is quiet, so every frame it opens now is the
    // native member's.
    writeln!(node_pace, "quiet").unwrap();
    assert_eq!(with_owner(&node_said, true).0, "quiet");
    pump(&[&owner_voice], &[&owner_voice], 500, |_| false);
    writeln!(page_pace, "count native").unwrap();
    let (line, heard) = with_owner(&page_said, true);
    assert_eq!(line, "counted native");
    assert_eq!(from(&heard, &node_member), 0, "Node was quiet meanwhile");

    // The browser hears Node: the native member is quiet, so every frame it opens now is
    // Node's.
    writeln!(node_pace, "speak").unwrap();
    assert_eq!(with_owner(&node_said, false).0, "speaking");
    writeln!(page_pace, "count node").unwrap();
    let (line, heard) = with_owner(&page_said, false);
    assert_eq!(line, "counted node");
    assert!(from(&heard, &node_member) > 0, "Node spoke meanwhile");

    // Not one frame failed to open anywhere, through the joins and since.
    assert_eq!(
        owner_voice.frames_refused(),
        0,
        "every frame opened natively"
    );
    writeln!(node_pace, "leave").unwrap();
    assert_eq!(
        with_owner(&node_said, true).0,
        "left refused 0 wrong 0",
        "every frame opened in Node"
    );
    assert_eq!(wait_line(&node_said, "Node"), "done");
    writeln!(page_pace, "leave").unwrap();
    assert_eq!(
        with_owner(&page_said, true).0,
        "left refused 0",
        "every frame opened in the browser"
    );
    assert_eq!(wait_line(&page_said, "the browser"), "done");
    assert!(page.wait().unwrap().success());
    assert!(node.wait().unwrap().success());
    assert_eq!(
        owner_voice.frames_refused(),
        0,
        "every frame opened natively"
    );
    drop(owner_voice);
    owner.close();
    host.stop();
}

/// The user agreed to join voice on these test hosts, whatever their `ice_policy`.
fn agreed() -> zaun_client::VoiceOptions {
    zaun_client::VoiceOptions {
        consent: Some(IcePolicy::Direct),
        ..Default::default()
    }
}
