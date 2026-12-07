//! `reconnect_now` (the network changed): a long back-off ends at once, and a live session
//! that may be bound to an interface that is gone is dropped and dialled again.
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::bounded;

use super::connection::{WAIT, calm, rig, server};
use super::fake::FakeConnector;
use crate::smp::{ConnConfig, SmpConnection, SmpEventKind, SystemClock};

#[test]
fn a_wake_ends_a_long_back_off_at_once() {
    let (connector, peers) = FakeConnector::new(23);
    connector.refuse_next(1);
    let (tx, events) = bounded(64);
    let cfg = ConnConfig {
        reconnect_min: Duration::from_secs(120),
        reconnect_max: Duration::from_secs(120),
        ..calm()
    };
    let conn = SmpConnection::open_with(
        server(),
        cfg,
        connector as _,
        Arc::new(SystemClock::new()),
        tx,
    )
    .unwrap();
    let failed = events.recv_timeout(WAIT).unwrap().kind;
    assert!(matches!(failed, SmpEventKind::ConnectFailed(_)));
    conn.reconnect_now();
    let up = events
        .recv_timeout(WAIT)
        .expect("dialled again within seconds, not minutes");
    assert!(matches!(up.kind, SmpEventKind::Up(_)));
    assert!(peers.recv_timeout(WAIT).is_ok());
}

#[test]
fn a_wake_drops_a_live_session_and_dials_again_at_once() {
    let cfg = ConnConfig {
        reconnect_min: Duration::from_secs(120),
        reconnect_max: Duration::from_secs(120),
        ..calm()
    };
    let rig = rig(cfg, 23);
    let first = rig.up();
    rig.conn.reconnect_now();
    assert!(matches!(rig.next_event(), SmpEventKind::Down(_)));
    let _second = rig.up();
    assert!(first.is_closed(), "the old link is closed");
    assert!(rig.conn.is_up());
}
