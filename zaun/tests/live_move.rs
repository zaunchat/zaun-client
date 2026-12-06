//! Moving a community between two real `zaun-host`s over a local `smp-server`: the owner hands
//! it off, the operators export and import it, members follow by themselves with the same
//! member id and history, and a banned identity stays banned at the new host.
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live_move -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use zaun_client::protocol::ids::CommunityId;
use zaun_client::{Client, Error, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::config::FileConfig;
use zaun_host::{Host, HostConfig};

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    let host = smp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local relay, got {host}"
    );
    Some(smp)
}

fn cli(args: &[&str]) -> ExitCode {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    zaun_host::cli::main_with(&owned)
}

/// `zaun-host init` for a data directory on the local relay.
fn init(dir: &Path, smp: &str) {
    let d = dir.to_str().unwrap();
    assert_eq!(
        cli(&["init", "--data-dir", d, "--smp", smp]),
        ExitCode::SUCCESS
    );
}

/// What `zaun-host run` starts, from the directory's config.
fn start(dir: &Path) -> Host {
    let file = FileConfig::load(&dir.join("zaun-host.toml")).unwrap();
    let mut config = HostConfig::from_file(&file).unwrap();
    config.creation = CreationPolicy::Open;
    Host::start(config).unwrap()
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .join_timeout(Duration::from_secs(90))
        .log(std::io::sink())
        .all_channels(true)
        .start()
        .unwrap()
}

fn wait<T>(c: &Client, secs: u64, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        let event = c.next_event(Duration::from_millis(200));
        match &event {
            Some(Event::Warning(w)) => eprintln!("warning while waiting for {what}: {w}"),
            Some(Event::Raw { event, .. }) if std::env::var("ZAUN_LIVE_TRACE").is_ok() => {
                eprintln!("while waiting for {what}: {}", event.name());
            }
            _ => {}
        }
        if let Some(found) = event.and_then(&mut pick) {
            return found;
        }
    }
    panic!("no {what} within {secs} s");
}

fn ready(c: &Client, community: CommunityId) {
    wait(c, 90, "Ready", |e| {
        matches!(e, Event::Ready(id) if id.id() == community).then_some(())
    });
}

fn passphrase_file(dir: &Path) -> PathBuf {
    let path = dir.join("bundle.pass");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    f.write_all(b"a bundle passphrase for this test only\n")
        .unwrap();
    path
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn a_community_moves_to_a_new_host_and_its_members_follow() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (a_dir, b_dir) = (dir.path().join("host-a"), dir.path().join("host-b"));
    init(&a_dir, &smp);
    init(&b_dir, &smp);
    let b_key = zaun_host::keyfile::load(&b_dir.join("host.key"))
        .unwrap()
        .public_key();
    let host_a = start(&a_dir);
    let a_key = zaun_host::keyfile::load(&a_dir.join("host.key"))
        .unwrap()
        .public_key();
    // B runs once so its SimpleX address exists, then stops for the import.
    let host_b = start(&b_dir);
    let b_address = host_b.address().to_owned();
    host_b.stop();

    // On host A: an owner, a member, and a third identity the owner bans while it is offline.
    let owner = client(dir.path(), "owner", &smp);
    let id = owner
        .create_community(host_a.address(), a_key, "Moving", "Owner")
        .unwrap()
        .id();
    ready(&owner, id);
    let general = owner.community(id).channels()[0].id();
    let link = owner.community(id).create_invite(0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    member.join(&link, "Member").unwrap();
    ready(&member, id);
    let me = member.community(id).me().unwrap().id();
    let banned = client(dir.path(), "banned", &smp);
    banned.join(&link, "Banned").unwrap();
    ready(&banned, id);
    let banned_id = banned.community(id).me().unwrap().id();
    banned.close();
    drop(banned);
    owner
        .community(id)
        .member(banned_id)
        .ban(Some("test"))
        .unwrap();
    let before = member
        .community(id)
        .channel(general)
        .send("before the move")
        .unwrap();
    wait(&owner, 30, "the member's post", |e| match e {
        Event::MessageCreate(m) if m == before => Some(()),
        _ => None,
    });

    // The owner hands the community to B; both clients start moving.
    let handoff = owner
        .community(id)
        .hand_off(&b_address, b_key.clone())
        .unwrap();
    assert_eq!(handoff.epoch, 2);
    assert!(handoff.import_json().contains("\"delegation\""));
    let b_id = zaun_client::protocol::crypto::host_id(&b_key);
    for c in [&owner, &member] {
        let host = wait(c, 30, "Moving", |e| match e {
            Event::CommunityMoving { community, host } if community.id() == id => Some(host),
            _ => None,
        });
        assert_eq!(host, b_id);
    }

    // The operators move the data: A stops and exports, B imports and serves again.
    host_a.stop();
    let pass = passphrase_file(dir.path());
    let bundle = dir.path().join("moving.zaun-export");
    let (a, b, p) = (
        a_dir.to_str().unwrap(),
        b_dir.to_str().unwrap(),
        pass.to_str().unwrap(),
    );
    let community = id.to_b64();
    let out = bundle.to_str().unwrap();
    assert_eq!(
        cli(&[
            "export",
            "--data-dir",
            a,
            "--community",
            &community,
            "--out",
            out,
            "--passphrase-file",
            p
        ]),
        ExitCode::SUCCESS
    );
    assert_eq!(
        cli(&["import", "--data-dir", b, "--passphrase-file", p, out]),
        ExitCode::SUCCESS
    );
    let started = member.now_ms();
    let host_b = start(&b_dir);
    assert_eq!(host_b.address(), b_address, "B keeps its address");

    // Both clients follow by themselves: same member id, the history, then new posts on B.
    for c in [&member, &owner] {
        let host = wait(c, 180, "Moved", |e| match e {
            Event::CommunityMoved { community, host } if community.id() == id => Some(host),
            _ => None,
        });
        assert_eq!(host, b_id);
        ready(c, id);
    }
    eprintln!(
        "members followed {} ms after B started",
        member.now_ms() - started
    );
    assert_eq!(member.community(id).me().unwrap().id(), me);
    let history = member
        .community(id)
        .channel(general)
        .messages(None, 20)
        .unwrap();
    assert!(history.iter().any(|m| m.content() == "before the move"));
    let after = owner
        .community(id)
        .channel(general)
        .send("after the move")
        .unwrap();
    wait(&member, 30, "the owner's post on B", |e| match e {
        Event::MessageCreate(m) if m == after => Some(()),
        _ => None,
    });

    // A restart goes straight to B (A is gone).
    member.close();
    drop(member);
    let member = client(dir.path(), "member", &smp);
    ready(&member, id);
    member
        .community(id)
        .channel(general)
        .send("still here")
        .unwrap();

    // The banned identity, told of B directly, is refused there: the ban moved with the data.
    let banned = client(dir.path(), "banned", &smp);
    match banned.community(id).follow(&b_address, b_key) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, "BANNED"),
        other => panic!("the banned identity was not refused: {other:?}"),
    }
    banned.close();
    owner.close();
    member.close();
    host_b.stop();
}
