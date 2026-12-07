//! A connection that loses post-quantum (a ratchet re-sync) keeps its community for a grace of
//! frames, as the host does; one that stays without it is closed.

use super::connect::PQ_GRACE_FRAMES;
use super::removed_tests::{STALE, driver, member_here, offline_client};
use crate::wire::Wire;

#[test]
fn a_re_sync_keeps_the_connection_and_a_lasting_loss_closes_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    d.on_wire(Wire::Changed(STALE, false));
    for _ in 0..PQ_GRACE_FRAMES {
        d.on_wire(Wire::Frame(STALE, "zaun:1:{}".into()));
    }
    assert!(d.links.contains_key(&STALE), "kept through the grace");
    // Post-quantum both ways again: the grace ends.
    d.on_wire(Wire::Changed(STALE, true));
    for _ in 0..=PQ_GRACE_FRAMES {
        d.on_wire(Wire::Frame(STALE, "zaun:1:{}".into()));
    }
    assert!(d.links.contains_key(&STALE));
    // Off for good: closed once the grace is used up.
    d.on_wire(Wire::Changed(STALE, false));
    for _ in 0..=PQ_GRACE_FRAMES {
        d.on_wire(Wire::Frame(STALE, "zaun:1:{}".into()));
    }
    assert!(!d.links.contains_key(&STALE), "closed after the grace");
}
