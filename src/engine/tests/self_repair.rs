//! Re-syncs the engine starts and asks again by itself: `Allowed` on the second failure in a
//! row, a re-sync that does not complete after a wait that doubles each time.

use std::time::Duration;

use super::{Call, T};
use crate::agent::resync::SyncState;
use crate::engine::agent_port::{AgentEvent, ConnId};
use crate::engine::inbound::self_repair::{RESYNC_WAIT_CAP_MS, RESYNC_WAIT_MS};
use crate::types::model::DecryptError;

fn resyncs(t: &T) -> Vec<(ConnId, bool)> {
    let c = t.e.agent.calls.iter();
    c.filter_map(|c| match c {
        Call::SynchronizeRatchet { conn, force } => Some((*conn, *force)),
        _ => None,
    })
    .collect()
}

fn sync(t: &mut T, conn: ConnId, state: SyncState) {
    t.e.agent.sync.insert(conn, state);
    t.agent(AgentEvent::RatchetSync { conn, state });
}

fn failed(t: &mut T, conn: ConnId) {
    t.agent(AgentEvent::DecryptError {
        conn,
        error: DecryptError::Earlier,
        count: 1,
    });
}

fn after(t: &mut T, ms: i64) {
    t.clock
        .advance(Duration::from_millis(u64::try_from(ms).unwrap()));
    t.e.tick();
}

#[test]
fn messages_that_keep_failing_to_decrypt_start_a_resync_on_the_second_failure() {
    let mut t = T::started();
    let (_, conn) = t.friend("host");
    sync(&mut t, conn, SyncState::Allowed);
    failed(&mut t, conn);
    assert!(resyncs(&t).is_empty(), "one earlier message can be a stray");
    failed(&mut t, conn);
    assert_eq!(resyncs(&t), [(conn, false)]);
}

#[test]
fn a_message_that_decrypts_between_two_failures_starts_nothing() {
    let mut t = T::started();
    let (_, conn) = t.friend("host");
    sync(&mut t, conn, SyncState::Allowed);
    failed(&mut t, conn);
    sync(&mut t, conn, SyncState::Ok);
    failed(&mut t, conn);
    sync(&mut t, conn, SyncState::Allowed);
    failed(&mut t, conn);
    assert!(resyncs(&t).is_empty());
}

#[test]
fn a_resync_that_does_not_complete_is_asked_again_with_new_keys_waiting_longer_each_time() {
    let mut t = T::started();
    let (_, conn) = t.friend("host");
    sync(&mut t, conn, SyncState::Required);
    t.e.agent.sync.insert(conn, SyncState::Started);
    after(&mut t, RESYNC_WAIT_MS - 1);
    assert_eq!(resyncs(&t), [(conn, false)], "not before its wait");
    after(&mut t, 1);
    assert_eq!(resyncs(&t), [(conn, false), (conn, true)]);
    after(&mut t, 2 * RESYNC_WAIT_MS - 1);
    assert_eq!(resyncs(&t).len(), 2, "the second wait is twice as long");
    after(&mut t, 1);
    assert_eq!(resyncs(&t).len(), 3);
    for _ in 0..12 {
        after(&mut t, RESYNC_WAIT_CAP_MS);
    }
    assert_eq!(resyncs(&t).len(), 15, "never longer than the cap");
}

#[test]
fn a_resync_stuck_in_agreed_is_asked_again_and_one_that_completed_is_left_alone() {
    let mut t = T::started();
    let (_, stuck) = t.friend("host");
    let (_, done) = t.friend("other host");
    sync(&mut t, stuck, SyncState::Agreed);
    sync(&mut t, done, SyncState::Agreed);
    sync(&mut t, done, SyncState::Ok);
    after(&mut t, RESYNC_WAIT_MS);
    assert_eq!(resyncs(&t), [(stuck, true)]);
}

#[test]
fn after_a_restart_a_connection_left_mid_resync_is_watched_again() {
    let mut t = T::started();
    let (_, conn) = t.friend("host");
    t.e.agent.sync.insert(conn, SyncState::Started);
    t.e.watch_stored_syncs();
    after(&mut t, RESYNC_WAIT_MS);
    assert_eq!(resyncs(&t), [(conn, true)]);
}
