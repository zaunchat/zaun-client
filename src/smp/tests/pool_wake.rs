//! The network changed: every tunnelled relay is dialled again now, its back-off forgotten.
use super::pool_rig::{Rig, T0};
use super::session_rig::answer_with;
use super::tls_server::{address, serve};
use crate::smp::{PipeInput, Response, SmpEventKind};

#[test]
fn a_network_change_drops_a_live_link_and_dials_again_at_once() {
    let mut served = serve(0, answer_with(Response::Ok));
    let mut rig = Rig::new();
    rig.pool.ensure(&served.server, T0);
    let id = rig.open_tunnel(T0);
    rig.until(&mut served, id, T0, &mut Vec::new(), |e| {
        matches!(e, SmpEventKind::Up(_))
    });
    rig.pool.reconnect_now(T0 + 10);
    assert_eq!(rig.wire.borrow().closed, [id], "the old pipe goes");
    assert_eq!(
        rig.wire.borrow().dialled.len(),
        2,
        "a new one is dialled now"
    );
    assert!(
        rig.events()
            .iter()
            .any(|e| matches!(e, SmpEventKind::Down(_))),
        "the owner hears Down, so it subscribes again on the next Up"
    );
}

#[test]
fn a_network_change_ends_a_back_off_wait() {
    let mut rig = Rig::new();
    rig.pool.ensure(&address(&[1; 32]), T0);
    let mut now = T0;
    // Three failed dials: the back-off has grown.
    for _ in 0..3 {
        let id = rig.last_pipe();
        rig.pool.on_input(
            id,
            PipeInput::Closed {
                code: 1006,
                reason: String::new(),
            },
            now + 1,
        );
        now = rig.pool.next_deadline().unwrap();
        rig.pool.tick(now);
    }
    let id = rig.last_pipe();
    rig.pool.on_input(
        id,
        PipeInput::Closed {
            code: 1006,
            reason: String::new(),
        },
        now + 1,
    );
    assert!(rig.pool.next_deadline().unwrap() > now + 4_000);
    let dialled = rig.wire.borrow().dialled.len();
    rig.pool.reconnect_now(now + 2);
    assert_eq!(
        rig.wire.borrow().dialled.len(),
        dialled + 1,
        "dialled at once"
    );
    // The next failure waits the shortest back-off again.
    let id = rig.last_pipe();
    rig.pool.on_input(
        id,
        PipeInput::Closed {
            code: 1006,
            reason: String::new(),
        },
        now + 3,
    );
    assert_eq!(rig.pool.next_deadline(), Some(now + 3 + 2_000));
}
