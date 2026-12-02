//! `send_tagged_batch`: one engine turn's commands share a block, except two on the same queue.
use std::time::Duration;

use super::connection::{WAIT, calm, rig};
use super::support::private;
use crate::crypto::Alg;
use crate::smp::{Command, Request};

fn sub(entity: &[u8]) -> Request {
    Request::new(Command::Sub, entity.to_vec(), Some(private(Alg::Ed25519)))
}

fn ping() -> Request {
    Request::new(Command::Ping, Vec::new(), None)
}

fn entities(block: &[crate::smp::Incoming]) -> Vec<Vec<u8>> {
    block.iter().map(|t| t.entity_id.clone()).collect()
}

#[test]
fn commands_on_different_queues_handed_over_together_share_one_block() {
    let rig = rig(calm(), 23);
    let peer = rig.up();
    rig.conn
        .send_tagged_batch(
            (sub(b"q1"), 1),
            vec![(sub(b"q2"), 2), (ping(), 3), (ping(), 4)],
        )
        .unwrap();
    let block = peer.recv(WAIT).unwrap();
    assert_eq!(
        entities(&block),
        [b"q1".to_vec(), b"q2".to_vec(), vec![], vec![]]
    );
    assert!(peer.recv(Duration::from_millis(200)).is_none());
}

#[test]
fn a_second_command_on_the_same_queue_starts_a_new_block_so_the_server_keeps_their_order() {
    let rig = rig(calm(), 23);
    let peer = rig.up();
    let more = vec![
        (sub(b"q2"), 2),
        (sub(b"q1"), 3),
        (sub(b"q2"), 4),
        (sub(b"q3"), 5),
    ];
    rig.conn.send_tagged_batch((sub(b"q1"), 1), more).unwrap();
    let blocks: Vec<Vec<Vec<u8>>> = std::iter::from_fn(|| peer.recv(Duration::from_millis(300)))
        .map(|b| entities(&b))
        .collect();
    assert_eq!(
        blocks,
        [
            vec![b"q1".to_vec(), b"q2".to_vec()],
            vec![b"q1".to_vec(), b"q2".to_vec(), b"q3".to_vec()],
        ]
    );
}
