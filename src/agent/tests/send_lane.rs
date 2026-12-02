//! SENDs go on a connection of their own once it is up (`servers.rs`): a relay without
//! `TCP_NODELAY` then never holds a delivery or an ACK's answer behind a SEND's OK.
use super::proxy_rig::send;
use super::support::{WAIT, connect, next_msg, rig};
use crate::agent::testing::pump;

#[test]
fn sends_move_to_their_own_connection_and_keep_their_order() {
    let r = rig();
    let (mut a, mut b) = (r.node("a"), r.node("b"));
    // The handshake's SENDs (the confirmation, the HELLOs) open each side's SEND connection.
    let (ca, cb) = connect(&mut a, &mut b, false, false);
    pump(&mut [&mut a, &mut b], WAIT, |_| {
        (r.smp.lock().connects == 4).then_some(())
    });
    for i in 0..5u8 {
        send(&mut a, ca, &[b'm', i]);
    }
    for i in 0..5u8 {
        let (id, body) = next_msg(&mut [&mut a, &mut b], 1, cb);
        assert_eq!(body, [b'm', i]);
        b.agent.ack(&mut b.store, cb, id, None).unwrap();
    }
    assert_eq!(
        r.smp.lock().connects,
        4,
        "a main and a SEND connection each"
    );
}
