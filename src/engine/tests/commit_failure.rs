//! A turn whose store commit fails (`turn.rs`): its commands stay unsent, its events never reach the app, and the engine stops; the real agent on the in-memory relay.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::Dir;
use super::relay_rig::{friends, settled_sends, text};
use crate::agent::testing::FakeSmp;
use crate::types::{Event, Request};

const LOST: &str = "a text whose turn never commits";

#[test]
fn a_turn_whose_commit_fails_sends_nothing_tells_the_app_nothing_and_stops_the_engine() {
    let dir = Dir::new();
    let smp = FakeSmp::new();
    let fail = Arc::new(AtomicBool::new(false));
    let (alice, bob, friend, _) = friends(&dir, &smp, Arc::clone(&fail), None);
    // Bob goes away, so every SEND from here on would be Alice's.
    drop(bob.requests);
    bob.thread.join().unwrap();
    let sends = settled_sends(&smp);
    while alice.events.try_recv().is_ok() {}

    fail.store(true, Ordering::SeqCst);
    alice.requests.send(text(friend, LOST)).unwrap();
    // Up to `WAIT`, in steps of 10 ms.
    for _ in 0..1_000 {
        if alice.thread.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        alice.thread.is_finished(),
        "the engine went on after a failed commit"
    );
    alice.thread.join().unwrap();

    let told: Vec<Event> = alice.events.try_iter().collect();
    assert!(
        !told.iter().any(|e| format!("{e:?}").contains(LOST)),
        "the failed turn's events reached the app: {told:?}"
    );
    assert!(
        !told.iter().any(|e| matches!(e, Event::SendStatus { .. })),
        "the failed turn's send status reached the app: {told:?}"
    );
    assert_eq!(smp.count("SEND"), sends, "the failed turn's SEND went out");
    assert!(
        alice.requests.send(Request::CreateInvite).is_err(),
        "the engine still takes requests"
    );
}
