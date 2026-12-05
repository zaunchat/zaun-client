//! A queue left unsubscribed while its session stays up is subscribed again: after an `END` on
//! the current session (a relay that ran this client's late SUB from a connection given up on
//! during an outage), and after a SUB whose answer never came.
use std::sync::Arc;
use std::time::Duration;

use super::support::{WAIT, connect, next_msg, pq_of, rig, server};
use crate::agent::client::{AgentConfig, AgentEvent, ConnId, END_LIMIT};
use crate::agent::testing::{FakeConnector, Node, pump};
use crate::smp::ConnConfig;

fn rcv_id(n: &Node, conn: ConnId) -> Vec<u8> {
    let c = n.agent.conn(conn).unwrap();
    c.rec.rcv.as_ref().unwrap().rcv_id.clone()
}

fn send(n: &mut Node, conn: ConnId, body: &[u8]) {
    let pq = pq_of(&n.agent, conn);
    n.agent.send(&mut n.store, conn, pq, body.to_vec()).unwrap();
}

#[test]
fn an_end_after_an_outage_is_answered_with_a_new_sub_and_messages_flow_again() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    // The relay goes away and comes back; b subscribes on its new session.
    r.smp.refuse(true);
    r.smp.drop_links();
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        n[1].take(|e| matches!(e, AgentEvent::Down { .. }).then_some(()))
    });
    let subs = r.smp.count("SUB");
    r.smp.refuse(false);
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        let _ = n;
        (r.smp.count("SUB") > subs).then_some(())
    });
    send(&mut a, ca, b"before");
    let (id, body) = next_msg(&mut [&mut a, &mut b], 1, cb);
    assert_eq!(body, b"before");
    b.agent.ack(&mut b.store, cb, id, None).unwrap();
    // The relay now runs b's SUB from the connection b gave up on: b hears END on the session
    // it reads, and the queue is held by a connection nobody reads.
    r.smp.take_over(&rcv_id(&b, cb));
    let again = pump(&mut [&mut a, &mut b], WAIT, |n| {
        n[1].take(|e| match e {
            AgentEvent::End {
                conn,
                resubscribing,
            } if *conn == cb => Some(*resubscribing),
            _ => None,
        })
    });
    assert!(again);
    send(&mut a, ca, b"after");
    assert_eq!(next_msg(&mut [&mut a, &mut b], 1, cb).1, b"after");
}

#[test]
fn a_queue_ended_again_and_again_is_left_to_the_other_client_for_a_while() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (_, cb) = connect(&mut a, &mut b, false, false);
    let id = rcv_id(&b, cb);
    let mut answers = Vec::new();
    for _ in 0..=END_LIMIT {
        let subs = r.smp.count("SUB");
        r.smp.take_over(&id);
        let again = pump(&mut [&mut a, &mut b], WAIT, |n| {
            n[1].take(|e| match e {
                AgentEvent::End {
                    conn,
                    resubscribing,
                } if *conn == cb => Some(*resubscribing),
                _ => None,
            })
        });
        if again {
            // Subscribed again, its OK read (the relay writes END only after a later SUB).
            pump(&mut [&mut a, &mut b], WAIT, |n| {
                let sub = &n[1].agent.conn(cb).unwrap().sub;
                (r.smp.count("SUB") > subs && sub.subscribed).then_some(())
            });
        }
        answers.push(again);
    }
    let mut want = vec![true; END_LIMIT];
    want.push(false);
    assert_eq!(answers, want);
    // Left to the other client for the window, then tried again once.
    let subs = r.smp.count("SUB");
    for _ in 0..9 {
        r.clock.advance(60_000);
        b.step(Duration::from_millis(5));
    }
    assert_eq!(r.smp.count("SUB"), subs);
    r.clock.advance(60_000);
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.count("SUB") == subs + 1).then_some(())
    });
}

#[test]
fn a_sub_whose_answer_never_came_is_sent_again_while_the_session_stays_up() {
    let r = rig();
    let (mut a, b) = (r.node("a"), r.node("b"));
    let (ca, cb) = {
        let mut b = b;
        let ids = connect(&mut a, &mut b, false, false);
        drop(b);
        ids
    };
    // b starts again, and its SUB on the new session is lost: the relay is too slow to answer
    // within the command timeout, while the connection itself stays up.
    r.smp.lock().lose_subs = 1;
    let mut cfg = AgentConfig::new(vec![server()]);
    cfg.smp = ConnConfig {
        ping_interval: Duration::ZERO,
        command_timeout: Duration::from_millis(300),
        reconnect_min: Duration::from_millis(20),
        reconnect_max: Duration::from_millis(50),
        ..ConnConfig::default()
    };
    let connector = Arc::new(FakeConnector(Arc::clone(&r.smp)));
    let mut b = Node::open(&r.dir, "b", cfg, connector, Arc::clone(&r.clock) as _);
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.lock().lose_subs == 0).then_some(())
    });
    send(&mut a, ca, b"hello");
    let got = pump(&mut [&mut a, &mut b], WAIT, |n| {
        r.clock.advance(1_000);
        n[1].take(|e| match e {
            AgentEvent::Msg { conn, body, .. } if *conn == cb => Some(body.clone()),
            _ => None,
        })
    });
    assert_eq!(got, b"hello");
    assert!(
        !b.events
            .iter()
            .any(|e| matches!(e, AgentEvent::Down { .. })),
        "the session stayed up"
    );
}
