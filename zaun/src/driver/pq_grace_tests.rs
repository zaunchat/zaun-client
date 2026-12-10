//! No content without post-quantum (ADR-0017): a connection that loses it is kept but sends
//! and takes nothing until it is back, its texts held (bounded); one not yet a saved
//! community's closes if it never returns (a saved one is repaired instead: `repair_tests`).

use super::connect::{PQ_HELD_TEXTS, PQ_WAIT_MS};
use super::removed_tests::{STALE, driver, member_here, offline_client};
use crate::wire::Wire;

#[test]
fn nothing_goes_without_post_quantum_and_the_held_texts_go_once_it_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    d.on_wire(Wire::Changed(STALE, false));
    let now = d.now();
    d.links.get_mut(&STALE).unwrap().session.hello(now).unwrap();
    d.flush();
    assert_eq!(
        d.stats.snapshot().messages_out,
        0,
        "nothing sent while it is off"
    );
    d.on_wire(Wire::Changed(STALE, true));
    d.flush();
    assert_eq!(
        d.stats.snapshot().messages_out,
        1,
        "the held hello goes once it is back"
    );
}

#[test]
fn the_held_texts_stay_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    d.on_wire(Wire::Changed(STALE, false));
    let now = d.now();
    for _ in 0..PQ_HELD_TEXTS + 40 {
        d.links.get_mut(&STALE).unwrap().session.hello(now).unwrap();
    }
    d.flush();
    let held = d.links.get_mut(&STALE).unwrap().session.drain_transmit();
    assert_eq!(held.len(), PQ_HELD_TEXTS);
}

#[test]
fn a_connection_not_yet_saved_whose_post_quantum_never_returns_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    d.links.get_mut(&STALE).unwrap().community = None;
    d.on_wire(Wire::Changed(STALE, false));
    d.tick();
    assert!(d.links.contains_key(&STALE), "kept while it may come back");
    let long_ago = d.now().saturating_sub(PQ_WAIT_MS);
    d.links.get_mut(&STALE).unwrap().pq_off_since = Some(long_ago);
    d.tick();
    assert!(
        !d.links.contains_key(&STALE),
        "closed once the wait is over"
    );
}
