//! A join through a short address makes its reply queue beside LGET; a bad link or a delete leaves no queue behind.
use std::time::Duration;

use super::support::{WAIT, rig, wait_for};
use crate::agent::client::{AgentConfig, AgentEvent, ConnId};
use crate::agent::links::ConnectionLink;
use crate::agent::testing::{Dir, FakeSmp, NetConnector, Node, TestClock, pump};

/// `a`'s short address link, and its connection.
fn short_address(a: &mut Node) -> (ConnId, String) {
    let conn = a
        .agent
        .create_address(&mut a.store, true, b"card".to_vec())
        .unwrap();
    let short = pump(&mut [&mut *a], WAIT, |n| {
        n[0].take(|e| match e {
            AgentEvent::Address { short, .. } => short.clone(),
            _ => None,
        })
    });
    (conn, short)
}

fn queues(r: &super::support::Rig) -> usize {
    r.smp.lock().queues.by_rcv.len()
}

#[test]
fn a_bad_address_link_deletes_the_reply_queue_made_while_it_resolved() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (conn, short) = short_address(&mut a);
    a.agent.delete(&mut a.store, conn, false).unwrap();
    pump(&mut [&mut a], WAIT, |_| (queues(&r) == 0).then_some(()));
    let link = ConnectionLink::parse(&short).unwrap();
    let cb = b
        .agent
        .join(&mut b.store, &link, b"x".to_vec(), true)
        .unwrap();
    wait_for(&mut [&mut a, &mut b], 1, |e| {
        matches!(e, AgentEvent::Err { conn, .. } if *conn == cb).then_some(())
    });
    // The queue was made beside LGET, then deleted once the link turned out gone.
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.count("DEL") == 2 && queues(&r) == 0).then_some(())
    });
    assert_eq!(r.smp.count("NEW"), 2, "a's address, then b's reply queue");
    assert!(b.agent.conn(cb).unwrap().rec.rcv.is_none());
}

#[test]
fn a_join_deleted_while_its_reply_queue_is_being_made_deletes_that_queue() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (_, short) = short_address(&mut a);
    let link = ConnectionLink::parse(&short).unwrap();
    // `b` reaches its relay first: a join made before that sends nothing, so its delete has
    // nothing out to clean up.
    pump(&mut [&mut b], WAIT, |n| {
        n[0].take(|e| matches!(e, AgentEvent::Up { .. }).then_some(()))
    });
    let cb = b
        .agent
        .join(&mut b.store, &link, b"x".to_vec(), true)
        .unwrap();
    // NEW and LGET are out; the join is dropped before either answers.
    b.agent.delete(&mut b.store, cb, false).unwrap();
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.count("NEW") == 2 && r.smp.count("DEL") == 1 && queues(&r) == 1).then_some(())
    });
    assert!(b.agent.orphans.is_empty());
}

#[test]
fn a_join_through_a_short_address_sends_new_before_the_link_is_read() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (_, short) = short_address(&mut a);
    let link = ConnectionLink::parse(&short).unwrap();
    pump(&mut [&mut b], WAIT, |n| {
        n[0].take(|e| matches!(e, AgentEvent::Up { .. }).then_some(()))
    });
    let before = r.smp.count("NEW");
    b.agent
        .join(&mut b.store, &link, b"x".to_vec(), true)
        .unwrap();
    // Nothing has been answered yet, and both commands are out.
    pump(&mut [&mut a], Duration::from_secs(2), |_| {
        (r.smp.count("LGET") == 1 && r.smp.count("NEW") == before + 1).then_some(())
    });
    wait_for(&mut [&mut a, &mut b], 0, |e| {
        matches!(e, AgentEvent::Req { .. }).then_some(())
    });
    assert_eq!(r.smp.count("NEW"), before + 1, "one reply queue, not two");
}

/// Relays new queues may go on are reached at start, before anything is made: two per operator.
/// These two have none (no preset domain), so both, and nothing is made on either yet.
#[test]
fn the_reply_relay_is_opened_at_start_and_no_other() {
    let (first, second) = (FakeSmp::at("one.test"), FakeSmp::at("two.test"));
    let cfg = AgentConfig::new(vec![first.address(), second.address()]);
    let connector = std::sync::Arc::new(NetConnector(vec![
        std::sync::Arc::clone(&first),
        std::sync::Arc::clone(&second),
    ]));
    let clock = std::sync::Arc::new(TestClock(std::sync::atomic::AtomicI64::new(1)));
    let dir = Dir::new();
    let mut n = Node::open(&dir, "n", cfg, connector, clock);
    pump(&mut [&mut n], WAIT, |_| {
        (first.lock().connects + second.lock().connects == 2).then_some(())
    });
    n.step(Duration::from_millis(50));
    let (one, two) = (first.lock().connects, second.lock().connects);
    assert_eq!((one, two), (1, 1), "{one} and {two} connects");
    assert!(first.lock().queues.by_rcv.is_empty() && second.lock().queues.by_rcv.is_empty());
}

#[test]
fn a_reply_relay_that_refuses_does_not_fail_the_start() {
    let r = rig();
    r.smp.refuse(true);
    let mut a = r.node("a");
    a.step(Duration::from_millis(50));
    assert_eq!(r.smp.lock().connects, 0);
    // Once the relay answers, the client that started without it gets there.
    r.smp.refuse(false);
    pump(&mut [&mut a], WAIT, |n| {
        n[0].take(|e| matches!(e, AgentEvent::Up { .. }).then_some(()))
    });
}

fn node_on(
    dir: &Dir,
    name: &str,
    own: &std::sync::Arc<FakeSmp>,
    all: &[&std::sync::Arc<FakeSmp>],
) -> Node {
    let mut cfg = AgentConfig::new(vec![own.address()]);
    cfg.smp = crate::smp::ConnConfig {
        ping_interval: Duration::ZERO,
        reconnect_min: Duration::from_millis(20),
        reconnect_max: Duration::from_millis(50),
        ..crate::smp::ConnConfig::default()
    };
    let connector = std::sync::Arc::new(NetConnector(
        all.iter().map(|s| std::sync::Arc::clone(s)).collect(),
    ));
    let clock = std::sync::Arc::new(TestClock(std::sync::atomic::AtomicI64::new(1)));
    Node::open(dir, name, cfg, connector, clock)
}

/// The reply queue was made, then its relay's session dropped before the link resolved: the
/// queue is subscribed again when that relay is back, or the host's answer would never arrive.
#[test]
fn a_reply_queue_made_early_is_subscribed_again_after_its_relay_reconnects() {
    let (h, m) = (FakeSmp::at("host.test"), FakeSmp::at("member.test"));
    let dir = Dir::new();
    let mut a = node_on(&dir, "a", &h, &[&h, &m]);
    let (_, short) = short_address(&mut a);
    h.refuse(true);
    h.drop_links();
    let mut b = node_on(&dir, "b", &m, &[&h, &m]);
    let cb = b
        .agent
        .join(
            &mut b.store,
            &ConnectionLink::parse(&short).unwrap(),
            b"x".to_vec(),
            true,
        )
        .unwrap();
    pump(&mut [&mut b], WAIT, |n| {
        let made = n[0]
            .agent
            .conn(cb)
            .unwrap()
            .rec
            .rcv
            .as_ref()
            .is_some_and(|q| !q.rcv_id.is_empty());
        made.then_some(())
    });
    let subs = m.count("SUB");
    m.refuse(true);
    m.drop_links();
    pump(&mut [&mut b], WAIT, |n| {
        n[0].take(|e| matches!(e, AgentEvent::Down { .. }).then_some(()))
    });
    // The link resolves and the request goes out while the reply relay is still away.
    h.refuse(false);
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (h.count("SEND") >= 1).then_some(())
    });
    m.refuse(false);
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (m.count("SUB") > subs).then_some(())
    });
}

/// `a`'s request from `b` through a short address: `a` has the `Req`, nothing answered yet.
fn requested(r: &super::support::Rig) -> (Node, Node, Vec<u8>) {
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (_, short) = short_address(&mut a);
    let link = ConnectionLink::parse(&short).unwrap();
    b.agent
        .join(&mut b.store, &link, b"x".to_vec(), true)
        .unwrap();
    let inv = wait_for(&mut [&mut a, &mut b], 0, |e| match e {
        AgentEvent::Req { inv_id, .. } => Some(inv_id.clone()),
        _ => None,
    });
    (a, b, inv)
}

/// The request's ACK waits for the answer and leaves with it, so a relay never holds the
/// answer's first reply back behind the ACK's (Agent.hs acks at once).
#[test]
fn a_request_is_acked_with_its_accept() {
    let r = rig();
    let (mut a, mut b, inv) = requested(&r);
    let acks = r.smp.count("ACK");
    a.step(Duration::from_millis(100));
    assert_eq!(r.smp.count("ACK"), acks, "held until the answer");
    a.agent
        .accept_contact(&mut a.store, &inv, b"y".to_vec(), true)
        .unwrap();
    pump(&mut [&mut a], WAIT, |_| {
        (r.smp.count("ACK") > acks).then_some(())
    });
    // The confirmation reaches the requester.
    wait_for(&mut [&mut a, &mut b], 1, |e| {
        matches!(e, AgentEvent::Conf { .. }).then_some(())
    });
}

#[test]
fn a_request_nobody_answers_is_acked_after_the_hold() {
    let r = rig();
    let (mut a, _b, inv) = requested(&r);
    let acks = r.smp.count("ACK");
    r.clock
        .advance(crate::agent::connection::REQUEST_ACK_HOLD_MS);
    pump(&mut [&mut a], WAIT, |_| {
        (r.smp.count("ACK") > acks).then_some(())
    });
    // The request is still there to answer.
    a.agent
        .accept_contact(&mut a.store, &inv, b"y".to_vec(), true)
        .unwrap();
    assert_eq!(r.smp.count("ACK"), acks + 1, "acked once");
}

/// Accepting joins the requester's invitation: the reply queue's NEW goes beside the SKEY.
#[test]
fn an_accept_makes_its_reply_queue_beside_the_skey() {
    let r = rig();
    let (mut a, mut b, inv) = requested(&r);
    let (news, skeys) = (r.smp.count("NEW"), r.smp.count("SKEY"));
    let conn = a
        .agent
        .accept_contact(&mut a.store, &inv, b"y".to_vec(), true)
        .unwrap();
    // Both are out before the SKEY is answered.
    let c = a.agent.conn(conn).unwrap();
    assert!(
        c.step.in_flight && c.step.reply_in_flight,
        "SKEY and NEW out together"
    );
    // The confirmation reaches the requester.
    wait_for(&mut [&mut a, &mut b], 1, |e| {
        matches!(e, AgentEvent::Conf { .. }).then_some(())
    });
    assert_eq!(r.smp.count("NEW"), news + 1, "one reply queue");
    assert!(r.smp.count("SKEY") > skeys);
}

/// A relay delivers a message again when its session ends before the ACK: a request whose ACK
/// is held then is told once, and acked once, with its answer.
#[test]
fn a_request_delivered_again_during_the_hold_is_told_once() {
    let (h, m) = (FakeSmp::at("host.test"), FakeSmp::at("member.test"));
    let dir = Dir::new();
    let mut a = node_on(&dir, "a", &h, &[&h, &m]);
    let (_, short) = short_address(&mut a);
    let mut b = node_on(&dir, "b", &m, &[&h, &m]);
    b.agent
        .join(
            &mut b.store,
            &ConnectionLink::parse(&short).unwrap(),
            b"x".to_vec(),
            true,
        )
        .unwrap();
    let inv = wait_for(&mut [&mut a, &mut b], 0, |e| match e {
        AgentEvent::Req { inv_id, .. } => Some(inv_id.clone()),
        _ => None,
    });
    let subs = h.count("SUB");
    h.drop_links();
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (h.count("SUB") > subs).then_some(())
    });
    for _ in 0..50 {
        a.step(Duration::from_millis(5));
    }
    let again = a.take(|e| matches!(e, AgentEvent::Req { .. }).then_some(()));
    assert!(again.is_none(), "the same request told twice");
    let acks = h.count("ACK");
    a.agent
        .accept_contact(&mut a.store, &inv, b"y".to_vec(), true)
        .unwrap();
    pump(&mut [&mut a], WAIT, |_| {
        (h.count("ACK") > acks).then_some(())
    });
    assert!(a.agent.held_requests.is_empty());
}
