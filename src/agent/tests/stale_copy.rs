//! A copy of a message the connection decrypted before, arriving after the ratchet moved on (a
//! block a dropped session had read, a relay's redelivery), is acked as received: no error, no
//! ratchet re-sync, post-quantum stays on (Agent.hs `checkRcvMsgHashExists`).
use super::support::{connect_pq, next_msg, pq_of, rig};
use crate::agent::client::AgentEvent;
use crate::agent::resync::SyncState;
use crate::agent::testing::Node;

fn send(n: &mut Node, conn: crate::agent::client::ConnId, body: &[u8]) {
    let pq = pq_of(&n.agent, conn);
    n.agent.send(&mut n.store, conn, pq, body.to_vec()).unwrap();
}

#[test]
fn a_stale_copy_from_an_earlier_ratchet_step_is_acked_without_a_resync() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect_pq(&mut a, &mut b, [true, true], false);
    let rcv_id = b
        .agent
        .conn(cb)
        .unwrap()
        .rec
        .rcv
        .as_ref()
        .unwrap()
        .rcv_id
        .clone();
    send(&mut a, ca, b"one");
    // The copy the relay holds, as a session that dies before its ACK would read it again.
    let mut copy = None;
    for _ in 0..200 {
        a.step(std::time::Duration::from_millis(5));
        let held = r
            .smp
            .lock()
            .queues
            .by_rcv
            .get(&rcv_id)
            .and_then(|q| q.msgs.front().and_then(|m| m.1.clone()));
        if held.is_some() {
            copy = held;
            break;
        }
    }
    let copy = copy.expect("the relay holds the message");
    for (from_a, body) in [
        (true, &b"one"[..]),
        (false, b"r1"),
        (true, b"two"),
        (false, b"r2"),
        (true, b"three"),
    ] {
        if !from_a {
            send(&mut b, cb, body);
        } else if body != b"one" {
            send(&mut a, ca, body);
        }
        let who = if from_a { 1 } else { 0 };
        let conn = if from_a { cb } else { ca };
        let (id, got) = next_msg(&mut [&mut a, &mut b], who, conn);
        assert_eq!(got, body);
        let n = if from_a { &mut b } else { &mut a };
        n.agent.ack(&mut n.store, conn, id, None).unwrap();
    }
    b.events.clear();
    r.smp.inject(&rcv_id, copy);
    for _ in 0..50 {
        b.step(std::time::Duration::from_millis(5));
    }
    assert!(
        !b.events
            .iter()
            .any(|e| matches!(e, AgentEvent::RatchetSync { .. } | AgentEvent::Msg { .. })),
        "{:?}",
        b.events
    );
    assert_eq!(b.agent.conn(cb).unwrap().rec.sync_state(), SyncState::Ok);
    assert!(b.agent.pq_on(cb), "post-quantum stays on both ways");
    send(&mut a, ca, b"after");
    assert_eq!(next_msg(&mut [&mut a, &mut b], 1, cb).1, b"after");
}
