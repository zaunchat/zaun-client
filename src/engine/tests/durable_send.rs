//! A turn's commands wait until a sync of the store's log covers its commit (`durable.rs`): the engine goes on meanwhile, they go in order once it does, and a failed sync sends nothing and stops the engine.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::Dir;
use super::relay_rig::{Side, friends, settled_sends, text, wait_for};
use crate::agent::testing::FakeSmp;
use crate::engine::durable::Durable;

/// A sync that passes at once until `hold` is on; then each waits for a `true` (done) or a
/// `false` (failed) on the returned sender.
fn gate(hold: &Arc<AtomicBool>) -> (Durable, Sender<bool>) {
    let (tell, verdicts): (Sender<bool>, Receiver<bool>) = unbounded();
    let hold = Arc::clone(hold);
    let durable = Durable::with(move || {
        if !hold.load(Ordering::SeqCst) {
            return Ok(());
        }
        match verdicts.recv() {
            Ok(true) => Ok(()),
            Ok(false) | Err(_) => Err(io::Error::other("the disk went away")),
        }
    })
    .unwrap();
    (durable, tell)
}

/// Waits until `side` tells the app something naming `text`.
fn told(side: &Side, text: &str) {
    wait_for(side, |e| format!("{e:?}").contains(text).then_some(()));
}

#[test]
fn a_turns_send_waits_for_the_log_sync_while_the_engine_goes_on_then_goes_in_order() {
    let (dir, smp, hold) = (Dir::new(), FakeSmp::new(), Arc::new(AtomicBool::new(false)));
    let (durable, verdicts) = gate(&hold);
    let fail = Arc::new(AtomicBool::new(false));
    let (alice, bob, to_bob, _) = friends(&dir, &smp, fail, Some(durable));
    let sends = settled_sends(&smp);

    hold.store(true, Ordering::SeqCst);
    alice.requests.send(text(to_bob, "first, held")).unwrap();
    told(&alice, "first, held");
    // The engine takes another request while the sync waits.
    alice.requests.send(text(to_bob, "second, held")).unwrap();
    told(&alice, "second, held");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        smp.count("SEND"),
        sends,
        "a SEND left before its commit was synced"
    );

    hold.store(false, Ordering::SeqCst);
    for _ in 0..4 {
        let _ = verdicts.send(true);
    }
    told(&bob, "first, held");
    told(&bob, "second, held");
    assert!(smp.count("SEND") >= sends + 2);
}

#[test]
fn a_failed_log_sync_sends_nothing_and_stops_the_engine() {
    let (dir, smp, hold) = (Dir::new(), FakeSmp::new(), Arc::new(AtomicBool::new(false)));
    let (durable, verdicts) = gate(&hold);
    let fail = Arc::new(AtomicBool::new(false));
    let (alice, bob, to_bob, _) = friends(&dir, &smp, fail, Some(durable));
    // Bob goes away, so every SEND from here on would be Alice's.
    drop(bob.requests);
    bob.thread.join().unwrap();
    let sends = settled_sends(&smp);

    hold.store(true, Ordering::SeqCst);
    alice.requests.send(text(to_bob, "never sent")).unwrap();
    told(&alice, "never sent");
    verdicts.send(false).unwrap();
    for _ in 0..1_000 {
        if alice.thread.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        alice.thread.is_finished(),
        "the engine went on after a failed sync"
    );
    assert_eq!(
        smp.count("SEND"),
        sends,
        "a SEND left after the sync failed"
    );
}
