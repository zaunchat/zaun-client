//! A side restored from an older copy of its store: its peer fails every message from it with
//! an earlier-message error (`Allowed`) while it decrypts the peer's and notices nothing; a
//! re-sync it forces itself mends the connection with a peer that never starts one.
use std::time::Duration;

use super::resync::{settle, state, talk};
use super::support::{Rig, WAIT, connect, pq_of, rig};
use crate::agent::client::{AgentEvent, ConnId};
use crate::agent::resync::SyncState;
use crate::agent::testing::{Node, pump};

fn copy_store(r: &Rig, from: &str, to: &str) {
    for ext in ["db", "db-wal", "db-shm"] {
        let (src, dest) = (
            r.dir.0.join(format!("{from}.{ext}")),
            r.dir.0.join(format!("{to}.{ext}")),
        );
        let _ = std::fs::remove_file(&dest);
        if src.exists() {
            std::fs::copy(&src, &dest).unwrap();
        }
    }
}

fn restart(r: &Rig, mut n: Node, name: &str) -> Node {
    n.agent.close();
    drop(n);
    r.node(name)
}

/// `n` messages each way, acked as they come.
fn exchange(a: &mut Node, b: &mut Node, ca: ConnId, cb: ConnId, n: usize) {
    for _ in 0..n {
        a.agent
            .send(&mut a.store, ca, pq_of(&a.agent, ca), b"a".to_vec())
            .unwrap();
        b.agent
            .send(&mut b.store, cb, pq_of(&b.agent, cb), b"b".to_vec())
            .unwrap();
    }
    let mut got = 0;
    pump(&mut [&mut *a, &mut *b], WAIT, |nodes| {
        for (i, c) in [(0, ca), (1, cb)] {
            while let Some(id) = nodes[i].take(|e| match e {
                AgentEvent::Msg { msg_id, .. } => Some(*msg_id),
                _ => None,
            }) {
                nodes[i]
                    .agent
                    .ack(&mut nodes[i].store, c, id, None)
                    .unwrap();
                got += 1;
            }
        }
        (got == 2 * n).then_some(())
    });
}

/// Each sends once and runs a while; the messages each side decrypted.
fn round(a: &mut Node, b: &mut Node, ca: ConnId, cb: ConnId) -> [usize; 2] {
    let _ = a
        .agent
        .send(&mut a.store, ca, pq_of(&a.agent, ca), b"hello".to_vec());
    let _ = b
        .agent
        .send(&mut b.store, cb, pq_of(&b.agent, cb), b"welcome".to_vec());
    let mut got = [0; 2];
    for _ in 0..100 {
        a.step(Duration::from_millis(2));
        b.step(Duration::from_millis(2));
        for (i, (n, c)) in [(&mut *a, ca), (&mut *b, cb)].into_iter().enumerate() {
            while let Some(id) = n.take(|e| match e {
                AgentEvent::Msg { msg_id, .. } => Some(*msg_id),
                _ => None,
            }) {
                n.agent.ack(&mut n.store, c, id, None).unwrap();
                got[i] += 1;
            }
        }
    }
    got
}

#[test]
fn a_peer_restored_from_an_older_store_is_never_heard_until_it_forces_a_resync() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, true, false);
    exchange(&mut a, &mut b, ca, cb, 2);
    a = restart(&r, a, "a");
    copy_store(&r, "a", "a-old");
    exchange(&mut a, &mut b, ca, cb, 3);
    a.agent.close();
    drop(a);
    copy_store(&r, "a-old", "a");
    let mut a = r.node("a");
    for _ in 0..5 {
        let [to_a, to_b] = round(&mut a, &mut b, ca, cb);
        assert_eq!(to_b, 0, "nothing from the restored side decrypts");
        assert!(to_a > 0, "while it decrypts its peer's");
    }
    assert_eq!(
        state(&a, ca),
        SyncState::Ok,
        "the restored side sees nothing wrong"
    );
    assert_eq!(
        state(&b, cb),
        SyncState::Allowed,
        "its peer waits for a user"
    );
    a.agent.synchronize_ratchet(&mut a.store, ca, true).unwrap();
    settle(&mut a, &mut b, ca, cb);
    pq_back(&mut a, &mut b, ca, cb);
    talk(&mut a, &mut b, ca, cb);
}

/// Both ratchets have the KEM on both ways again, with no message of the application's.
fn pq_back(a: &mut Node, b: &mut Node, ca: ConnId, cb: ConnId) {
    pump(&mut [a, b], WAIT, |n| {
        (n[0].agent.pq_on(ca) && n[1].agent.pq_on(cb)).then_some(())
    });
}

/// `a` restored from an older store, as in the test above; `b` cannot decrypt it.
fn rolled_back(r: &Rig) -> (Node, Node, ConnId, ConnId) {
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, true, false);
    exchange(&mut a, &mut b, ca, cb, 2);
    a = restart(r, a, "a");
    copy_store(r, "a", "a-old");
    exchange(&mut a, &mut b, ca, cb, 3);
    a.agent.close();
    drop(a);
    copy_store(r, "a-old", "a");
    let mut a = r.node("a");
    round(&mut a, &mut b, ca, cb);
    round(&mut a, &mut b, ca, cb);
    assert_eq!(state(&b, cb), SyncState::Allowed);
    (a, b, ca, cb)
}

/// A peer without the nudges that answered a re-sync gets post-quantum back with no message of
/// the application's; the starter has it once that peer sends what it held meanwhile.
#[test]
fn an_old_peer_that_answers_a_resync_gets_post_quantum_back_from_the_starters_messages() {
    let r = rig();
    let (mut a, mut b, ca, cb) = rolled_back(&r);
    a.agent.no_pq_nudges = true;
    b.agent
        .synchronize_ratchet(&mut b.store, cb, false)
        .unwrap();
    settle(&mut a, &mut b, ca, cb);
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        n[0].agent.pq_on(ca).then_some(())
    });
    a.agent
        .send(
            &mut a.store,
            ca,
            pq_of(&a.agent, ca),
            b"held hello".to_vec(),
        )
        .unwrap();
    pq_back(&mut a, &mut b, ca, cb);
}

/// An old peer sends nothing of its own after a re-sync it answered, so the starter's receiving
/// side stays without the KEM (its sending side has it) until the peer's next message.
#[test]
fn a_starter_whose_old_peer_answered_gets_post_quantum_back_with_the_peers_next_message() {
    let r = rig();
    let (mut a, mut b, ca, cb) = rolled_back(&r);
    b.agent.no_pq_nudges = true;
    a.agent.synchronize_ratchet(&mut a.store, ca, true).unwrap();
    settle(&mut a, &mut b, ca, cb);
    for _ in 0..200 {
        a.step(Duration::from_millis(2));
        b.step(Duration::from_millis(2));
    }
    let r = a.agent.conn(ca).unwrap().ratchet.as_ref().unwrap();
    assert!(r.pq_sending().0, "what it sends has the KEM");
    b.agent
        .send(&mut b.store, cb, pq_of(&b.agent, cb), b"welcome".to_vec())
        .unwrap();
    pq_back(&mut a, &mut b, ca, cb);
}
