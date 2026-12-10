//! A client restored from an older copy of its store (a browser tab that died before its last
//! save) has a ratchet behind what it already sent; its peer then cannot decrypt anything it
//! sends, while it decrypts its peer's messages and notices nothing. The peer's engine
//! re-syncs the ratchet on its own and the two talk again.

use std::path::Path;
use std::time::{Duration, Instant};

use simplex_client::agent::testing::{Dir, FakeSmp};
use simplex_client::{Client, Event};

use super::{client, wait};

fn copy_dir(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

fn friend(c: &Client) -> simplex_client::Friend {
    c.friends().pop().unwrap()
}

/// `from` sends `text`; `to` hears it.
fn say(from: &Client, to: &Client, text: &str) {
    friend(from).send(text).unwrap();
    wait(
        to,
        text,
        |e| matches!(e, Event::Message(m) if m.text() == text),
    );
}

/// Whether `c` heard a message whose text starts with `prefix` within `wait`.
fn heard(c: &Client, prefix: &str, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if let Ok(Event::Message(m)) = c.next_event(left)
            && !m.mine()
            && m.text().starts_with(prefix)
        {
            return true;
        }
    }
    false
}

#[test]
fn a_peer_restored_from_an_older_store_and_its_friend_resync_and_talk_again() {
    let (dir, server) = (Dir::new(), FakeSmp::new());
    let (alice, bob) = (client(&dir, "alice", &server), client(&dir, "bob", &server));
    bob.connect(&alice.create_invite().unwrap()).unwrap();
    wait(&alice, "friend", |e| matches!(e, Event::FriendAdd(_)));
    wait(&bob, "friend", |e| matches!(e, Event::FriendAdd(_)));
    say(&alice, &bob, "one");
    say(&bob, &alice, "two");
    say(&alice, &bob, "three");
    alice.close();
    let (live, old) = (dir.0.join("alice"), dir.0.join("alice-old"));
    copy_dir(&live, &old);
    let alice = client(&dir, "alice", &server);
    // What the lost copy saw: three sent, three received.
    for text in ["a1", "a2", "a3"] {
        friend(&alice).send(text).unwrap();
    }
    for text in ["a1", "a2", "a3"] {
        wait(
            &bob,
            text,
            |e| matches!(e, Event::Message(m) if m.text() == text),
        );
    }
    alice.close();
    copy_dir(&old, &live);
    let alice = client(&dir, "alice", &server);
    let (mut to_bob, mut to_alice) = (false, false);
    for round in 0..40 {
        if !to_bob {
            let _ = friend(&alice).send(&format!("hello {round}"));
        }
        if !to_alice {
            let _ = friend(&bob).send(&format!("welcome {round}"));
        }
        to_bob = to_bob || heard(&bob, "hello", Duration::from_millis(250));
        to_alice = to_alice || heard(&alice, "welcome", Duration::from_millis(250));
        if to_bob && to_alice {
            break;
        }
    }
    assert!(to_bob, "bob hears alice again");
    assert!(to_alice, "alice hears bob again");
    let end = Instant::now() + Duration::from_secs(10);
    while !(friend(&alice).info().pq && friend(&bob).info().pq) {
        assert!(
            Instant::now() < end,
            "post-quantum both ways again: alice {} bob {}",
            friend(&alice).info().pq,
            friend(&bob).info().pq
        );
        let _ = alice.next_event(Duration::from_millis(50));
        let _ = bob.next_event(Duration::from_millis(50));
    }
    alice.close();
    bob.close();
}
