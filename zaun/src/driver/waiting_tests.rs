//! Inputs already waiting are handled before the frames go: frames made together leave in one
//! batch, as few SimpleX messages as fit (specification §5.4), not one batch each.

use crossbeam_channel::{Receiver, bounded, unbounded};

use super::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
use super::state::Request;
use crate::error::Result;
use zaun_community_protocol::client::Response;

/// A command whose frame is a hello on the session.
fn command(replies: &mut Vec<Receiver<Result<Response>>>) -> Request {
    let (reply, rx) = bounded(1);
    replies.push(rx);
    Request::Command {
        community: COMMUNITY,
        kind: "message.history",
        channel: None,
        send: Box::new(|s, now| s.hello(now)),
        reply,
    }
}

#[test]
fn commands_that_wait_together_leave_in_one_batch() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let (_wire_tx, wire) = unbounded();
    let (tx, requests) = unbounded();
    let mut replies = Vec::new();
    for _ in 0..3 {
        tx.send(command(&mut replies)).unwrap();
    }
    assert!(d.take_waiting(&wire, &requests));
    d.flush();
    let stats = d.stats.snapshot();
    assert_eq!((stats.messages_out, stats.frames_out), (1, 3));
}

#[test]
fn a_stop_among_the_waiting_ends_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    let (_wire_tx, wire) = unbounded();
    let (tx, requests) = unbounded();
    tx.send(Request::Stop).unwrap();
    assert!(!d.take_waiting(&wire, &requests));
}
