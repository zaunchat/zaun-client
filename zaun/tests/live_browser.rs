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
use zaun_client::{VoiceEvent, VoiceOptions, VoiceSession};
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

/// Starts one step of `tests/browser/page.mjs`; `config` goes in on stdin, never in a log,
/// and later lines through the returned stdin pace the step.
fn browser(step: &str, config: &serde_json::Value) -> (Child, ChildStdin) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        manifest.join("pkg/web/zaun_client.js").exists(),
        "run scripts/build-zaun-js.sh first"
    );
    let mut child = Command::new("node")
        .arg("tests/browser/drive.mjs")
        .arg(step)
        .current_dir(manifest)
        .env("CHROMIUM", std::env::var("CHROMIUM").expect("set CHROMIUM"))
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
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Browser", "Owner")
        .unwrap();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c == id).then_some(())
    });
    (host, owner, id)
}

#[test]
#[ignore = "needs a local smp-server (ZAUN_LIVE_SMP), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_member_talks_with_a_native_owner_through_a_tunnel() {
    let smp = local_smp();
    let dir = tempfile::tempdir().unwrap();
    let (host, owner, id) = owner_and_host(dir.path(), &smp, None);
    let general = owner.community(&id).unwrap().ordered_channels()[0].channel_id;
    let me = owner.community(&id).unwrap().me;
    let link = owner.create_invite(id, 0, None).unwrap();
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
        Event::Message(m) if m.id.to_b64() == sent => Some(m),
        _ => None,
    });
    assert_eq!(m.content, "hello from the browser");
    owner.reply(id, general, m.id, "welcome browser").unwrap();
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
        .start()
        .unwrap();
    let link = owner.create_invite(id, 0, None).unwrap();
    assert_eq!(c.join(&link, name).unwrap(), id);
    wait(&c, 60, "Ready", |e| {
        matches!(e, Event::Ready(x) if x == id).then_some(())
    });
    c
}

type Heard = std::collections::BTreeMap<MemberId, u32>;

/// Sends a frame from each of `speakers` every 20 ms for up to `ms`, and counts the frames
/// each of `listeners` opened, by sender, until `done` says enough.
fn pump(
    speakers: &[&VoiceSession],
    listeners: &[&VoiceSession],
    ms: u64,
    done: impl Fn(&[Heard]) -> bool,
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
                if let VoiceEvent::Audio { member, .. } = e {
                    *heard[i].entry(member).or_insert(0) += 1;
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

fn wait_voice(v: &VoiceSession, secs: u64, mut pick: impl FnMut(VoiceEvent) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        if v.next_event(Duration::from_millis(100))
            .is_some_and(&mut pick)
        {
            return;
        }
    }
    panic!("no such voice event within {secs} s");
}

#[test]
#[ignore = "needs a local smp-server and coturn (ZAUN_LIVE_SMP, ZAUN_LIVE_TURN), Node.js, Bun, Chromium and the built JS package"]
fn a_browser_talks_with_native_members_through_the_turn_relay_only() {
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
        .create_channel(id, "lounge", ChannelKind::Voice, None)
        .unwrap()
        .channel_id;
    let second = member(dir.path(), "second", &smp, &owner, id);
    let link = owner.create_invite(id, 0, None).unwrap();
    let config = serde_json::json!({ "smp": smp, "link": link, "lounge": lounge.to_b64() });

    // The owner is in the channel first: the browser offers.
    let owner_voice = owner
        .join_voice(id, lounge, VoiceOptions::default())
        .unwrap();
    let (mut page, mut pace) = browser("voice", &config);
    let mut said = BufReader::new(page.stdout.take().unwrap()).lines();
    let mut next = || {
        let line = said.next().expect("the browser ended early").unwrap();
        println!("browser: {line}");
        line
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
    assert_eq!(next(), "flowing 1");

    // A second member joins after the browser: it offers, the browser answers.
    let second_voice = second
        .join_voice(id, lounge, VoiceOptions::default())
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
    assert_eq!(next(), "flowing 2");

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

    writeln!(pace, "leave").unwrap();
    assert!(next().starts_with("left refused "));
    wait_voice(
        &owner_voice,
        15,
        |e| matches!(e, VoiceEvent::Left { member, .. } if member.to_b64() == browser_member),
    );
    assert_eq!(next(), "done");
    assert!(page.wait().unwrap().success());
    drop((owner_voice, second_voice));
    owner.close();
    second.close();
    host.stop();
}
