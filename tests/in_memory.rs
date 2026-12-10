//! Two clients on the in-memory SMP server (feature `testing`): they connect, talk, send application data and hear roster deltas, with no network.
#![cfg(feature = "testing")]
#![allow(clippy::unwrap_used, reason = "tests")]

#[path = "in_memory/rollback.rs"]
mod rollback;

use std::path::PathBuf;
use std::time::Duration;

use simplex_client::agent::testing::{Dir, FakeSmp};
use simplex_client::{Client, ClientBuilder, Event};

fn client(dir: &Dir, name: &str, server: &std::sync::Arc<FakeSmp>) -> Client {
    client_with(dir, name, server, false)
}

fn client_with(dir: &Dir, name: &str, server: &std::sync::Arc<FakeSmp>, deltas: bool) -> Client {
    let folder: PathBuf = dir.0.join(name);
    Client::builder(folder)
        .name(name)
        .roster_deltas(deltas)
        .key("test key")
        .data_tag("app.ping")
        .log(std::io::sink())
        .timeout(Duration::from_secs(10))
        .start_in_memory(server)
        .unwrap()
}

fn wait(c: &Client, what: &str, pick: impl Fn(&Event) -> bool) -> Event {
    loop {
        match c.next_event(Duration::from_secs(10)) {
            Ok(e) if pick(&e) => return e,
            Ok(_) => {}
            Err(e) => panic!("no {what}: {e}"),
        }
    }
}

#[test]
fn two_clients_on_the_in_memory_server_connect_and_talk() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let (alice, bob) = (client(&dir, "alice", &server), client(&dir, "bob", &server));
    let link = alice.create_invite().unwrap();
    bob.connect(&link).unwrap();
    let Event::FriendAdd(bob_at_alice) =
        wait(&alice, "friend", |e| matches!(e, Event::FriendAdd(_)))
    else {
        unreachable!()
    };
    wait(&bob, "friend", |e| matches!(e, Event::FriendAdd(_)));

    bob_at_alice.send("hello bob").unwrap();
    let Event::Message(m) = wait(
        &bob,
        "message",
        |e| matches!(e, Event::Message(m) if !m.mine()),
    ) else {
        unreachable!()
    };
    assert_eq!(m.text(), "hello bob");

    let mut ping = serde_json::Map::new();
    ping.insert("n".into(), 1.into());
    alice
        .send_data(bob_at_alice.chat(), "app.ping", ping.clone(), "ping")
        .unwrap();
    let Event::Data { tag, json, .. } = wait(&bob, "data", |e| matches!(e, Event::Data { .. }))
    else {
        unreachable!()
    };
    assert_eq!((tag.as_str(), json), ("app.ping", ping));
    alice.close();
    bob.close();
}

#[test]
fn a_message_sent_just_before_removing_a_friend_arrives_and_so_does_the_removal() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let (alice, bob) = (client(&dir, "alice", &server), client(&dir, "bob", &server));
    bob.connect(&alice.create_invite().unwrap()).unwrap();
    let Event::FriendAdd(bob_at_alice) =
        wait(&alice, "friend", |e| matches!(e, Event::FriendAdd(_)))
    else {
        unreachable!()
    };
    wait(&bob, "friend", |e| matches!(e, Event::FriendAdd(_)));
    bob_at_alice.send("goodbye").unwrap();
    bob_at_alice.remove().unwrap();
    let Event::Message(m) = wait(
        &bob,
        "message",
        |e| matches!(e, Event::Message(m) if !m.mine()),
    ) else {
        unreachable!()
    };
    assert_eq!(m.text(), "goodbye");
    wait(&bob, "removal", |e| matches!(e, Event::FriendRemove(_)));
    alice.close();
    bob.close();
}

#[test]
fn a_client_hearing_deltas_gets_a_friends_change_and_a_whole_list_only_when_it_asks() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let alice = client_with(&dir, "alice", &server, true);
    let bob = client(&dir, "bob", &server);
    bob.connect(&alice.create_invite().unwrap()).unwrap();
    let Event::FriendAdd(bob_at_alice) =
        wait(&alice, "friend", |e| matches!(e, Event::FriendAdd(_)))
    else {
        unreachable!()
    };
    bob_at_alice.set_alias("B").unwrap();
    let Event::FriendUpdate(f) = wait(&alice, "update", |e| {
        assert!(!matches!(e, Event::Raw(_)), "no whole list: {e:?}");
        matches!(e, Event::FriendUpdate(_))
    }) else {
        unreachable!()
    };
    assert_eq!(f.info().alias, "B");
    assert_eq!(alice.friend(f.id()).unwrap().info().alias, "B");
    alice.refresh().unwrap();
    wait(&alice, "whole list", |e| {
        matches!(e, Event::Raw(simplex_client::types::Event::Chats { .. }))
    });
    alice.close();
    bob.close();
}

/// The in-memory server hosts no chat relay (the relay role is not this crate's), so this
/// covers what needs none; the relay paths are the engine's fake-agent tests and `channel_live`.
#[test]
fn a_channel_is_made_only_on_the_callers_relays_and_a_relays_own_address_is_not_joined() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let alice = client(&dir, "alice", &server);
    let err = alice.create_channel("news").unwrap_err();
    assert!(err.to_string().contains("no chat relays"), "{err}");
    let bad = simplex_client::ChatRelay {
        address: "not a link".into(),
        name: "x".into(),
    };
    let failed = |c: &Client| {
        wait(c, "a refusal", |e| {
            matches!(e, Event::Raw(simplex_client::types::Event::Failed { .. }))
        })
    };
    alice.set_chat_relays(vec![bad]).unwrap();
    failed(&alice);
    let relay_address = "https://fake.test/r#AQIDBAUGBwgBAgMEBQYHCAECAwQFBgcIAQIDBAUGBwg";
    alice.connect(relay_address).unwrap();
    let Event::Raw(simplex_client::types::Event::Failed { code, .. }) = failed(&alice) else {
        unreachable!()
    };
    assert_eq!(code, simplex_client::ErrorCode::BadLink);
    alice.close();
}

fn host(
    dir: &Dir,
    server: &std::sync::Arc<FakeSmp>,
    set: fn(ClientBuilder) -> ClientBuilder,
) -> Client {
    let b = Client::builder(dir.0.join("host"))
        .name("host")
        .key("test key")
        .log(std::io::sink())
        .timeout(Duration::from_secs(10));
    set(b).start_in_memory(server).unwrap()
}

/// What the friend wrote that the host's store still has.
fn kept_texts(host: &Client) -> Vec<String> {
    let friend = host.friends().pop().unwrap();
    let page = friend.history(100).unwrap();
    page.iter()
        .filter(|m| !m.mine() && !m.text().is_empty())
        .map(|m| m.text().to_owned())
        .collect()
}

/// `alice` connects to the host and sends `texts`; the host hears each.
fn alice_writes(alice: &Client, host: &Client, texts: &[&str]) {
    host.connect(&alice.create_invite().unwrap()).unwrap();
    let Event::FriendAdd(at_alice) = wait(alice, "friend", |e| matches!(e, Event::FriendAdd(_)))
    else {
        unreachable!()
    };
    wait(host, "friend", |e| matches!(e, Event::FriendAdd(_)));
    for text in texts {
        at_alice.send(text).unwrap();
        wait(
            host,
            "message",
            |e| matches!(e, Event::Message(m) if m.text() == *text),
        );
    }
}

#[test]
fn a_client_that_keeps_no_received_texts_hears_them_and_never_stores_them() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let alice = client(&dir, "alice", &server);
    let off = |b: ClientBuilder| b.keep_received_texts(false);
    let h = host(&dir, &server, off);
    alice_writes(&alice, &h, &["hello host", "anyone there?"]);
    assert_eq!(kept_texts(&h), Vec::<String>::new());
    h.close();
    let h = host(&dir, &server, off);
    assert_eq!(kept_texts(&h), Vec::<String>::new(), "nor after a restart");
    h.close();
    alice.close();
}

#[test]
fn a_client_keeps_only_the_newest_received_texts_up_to_its_cap() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let alice = client(&dir, "alice", &server);
    let h = host(&dir, &server, |b| b.received_texts_per_contact(2));
    alice_writes(&alice, &h, &["one", "two", "three"]);
    assert_eq!(kept_texts(&h), ["two", "three"]);
    h.close();
    let h = host(&dir, &server, |b| b.received_texts_per_contact(1));
    assert_eq!(kept_texts(&h), ["three"], "a lower cap trims at the start");
    h.close();
    alice.close();
}
