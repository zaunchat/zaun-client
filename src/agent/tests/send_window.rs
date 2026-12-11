//! Several SENDs of one connection in flight (`delivery/worker.rs`): they go before the first is answered, arrive in order, and a failure sends them again in order, once each.
use super::proxy_rig::send;
use super::support::{WAIT, connect, next_msg, rig, wait_for};
use crate::agent::client::AgentEvent;
use crate::agent::delivery::SEND_WINDOW;
use crate::agent::testing::{Node, pump};

/// Takes `n` messages on `cb` in order, acking each, and returns their bodies.
fn take(nodes: &mut [&mut Node], cb: crate::agent::client::ConnId, n: usize) -> Vec<Vec<u8>> {
    (0..n)
        .map(|_| {
            let (id, body) = next_msg(nodes, 1, cb);
            nodes[1]
                .agent
                .ack(&mut nodes[1].store, cb, id, None)
                .unwrap();
            body
        })
        .collect()
}

fn bodies(n: u8) -> Vec<Vec<u8>> {
    (0..n).map(|i| vec![b'm', i]).collect()
}

#[test]
fn messages_behind_another_go_before_its_answer_and_arrive_in_order() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    r.smp.hold_sends();
    for body in bodies(5) {
        send(&mut a, ca, &body);
    }
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.held_sends() == 5).then_some(())
    });
    r.smp.release_sends(|_| None);
    assert_eq!(take(&mut [&mut a, &mut b], cb, 5), bodies(5));
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        let sent = n[0]
            .events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Sent { .. }));
        (sent.count() == 5).then_some(())
    });
}

#[test]
fn no_more_than_the_window_waits_for_answers() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    r.smp.hold_sends();
    for body in bodies(12) {
        send(&mut a, ca, &body);
    }
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.held_sends() == SEND_WINDOW).then_some(())
    });
    for _ in 0..20 {
        a.step(std::time::Duration::from_millis(2));
    }
    assert_eq!(r.smp.held_sends(), SEND_WINDOW);
    r.smp.release_sends(|_| None);
    assert_eq!(take(&mut [&mut a, &mut b], cb, 12), bodies(12));
}

/// The relay took the SENDs, but the connection dropped before their answers: they go again,
/// in order, and the recipient gets each once (the copies are dropped as received before).
#[test]
fn sends_cut_off_before_their_answers_go_again_in_order_and_arrive_once() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    r.smp.hold_sends();
    for body in bodies(4) {
        send(&mut a, ca, &body);
    }
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.held_sends() == 4).then_some(())
    });
    r.smp.drop_links();
    r.smp.release_sends(|_| None);
    assert_eq!(take(&mut [&mut a, &mut b], cb, 4), bodies(4));
    // Every copy is answered; none reaches the recipient again.
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        let sent = n[0]
            .events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Sent { .. }));
        (sent.count() == 4).then_some(())
    });
    for _ in 0..50 {
        a.step(std::time::Duration::from_millis(2));
        b.step(std::time::Duration::from_millis(2));
    }
    assert!(
        !b.events.iter().any(|e| matches!(e, AgentEvent::Msg { .. })),
        "{:?}",
        b.events
    );
}

/// A full queue refuses the SEND that does not fit and every one behind it; they wait for
/// `A_QCONT` and then go in order, after one slow retry, not one per refusal.
#[test]
fn sends_refused_by_a_full_queue_wait_for_qcont_and_keep_their_order() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    r.smp.lock().queues.quota = 1;
    for body in bodies(3) {
        send(&mut a, ca, &body);
    }
    let (id, first) = next_msg(&mut [&mut a, &mut b], 1, cb);
    assert_eq!(first, bodies(1)[0]);
    pump(&mut [&mut a, &mut b], WAIT, |n| {
        let warned = n[0]
            .events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Mwarn { .. }));
        (warned.count() == 2).then_some(())
    });
    b.agent.ack(&mut b.store, cb, id, None).unwrap();
    wait_for(&mut [&mut a, &mut b], 0, |e| {
        (*e == AgentEvent::Qcont { conn: ca }).then_some(())
    });
    r.smp.lock().queues.quota = 128;
    assert_eq!(take(&mut [&mut a, &mut b], cb, 2), bodies(3)[1..]);
}
