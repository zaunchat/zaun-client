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
#[ignore = "needs a local smp-server (ZAUN_LIVE_SMP), Node.js and the built JS package"]
fn a_node_member_over_wasm_talks_with_a_native_owner_through_a_real_host() {
    let Some(smp) = local_smp() else { return };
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
    let host = Host::start(config).unwrap();

    let owner = Client::builder(dir.path().join("owner"))
        .name("Owner")
        .key("zaun-client-live-test-only")
        .relay(&smp)
        .log(std::io::sink())
        .start()
        .unwrap();
    let id = owner
        .create_community(host.address(), host_public, "Live JS", "Owner")
        .unwrap();
    wait(&owner, 60, "Ready", |e| {
        matches!(e, Event::Ready(c) if c == id).then_some(())
    });
    let general = owner.community(&id).unwrap().ordered_channels()[0].channel_id;
    let me = owner.community(&id).unwrap().me;
    let link = owner.create_invite(id, 0, None).unwrap();

    let mut node = Command::new("node")
        .arg("tests/js/live_member.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("ZAUN_LIVE_SMP", &smp)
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
        Event::Message(m) if m.id.to_b64() == sent => Some(m),
        _ => None,
    });
    assert_eq!(m.content, "hello from node");
    owner.reply(id, general, m.id, "welcome node").unwrap();
    assert_eq!(next(), "reply welcome node");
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
        Event::Message(m) if m.id.to_b64() == back => Some(m),
        _ => None,
    });
    assert_eq!(m.content, "back from node");

    host.stop();
    let mut stdin = node.stdin.take().unwrap();
    writeln!(stdin, "host stopped").unwrap();
    assert_eq!(next(), "late timeout");
    assert!(node.wait().unwrap().success());
    owner.close();
}
