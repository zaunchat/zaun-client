//! A saved community whose connection does not mend by waiting: reported once, repaired (a
//! forced re-sync, then a new hello) at once and again later each time, never while offline,
//! never closed for want of post-quantum, and told when it works again.

use crossbeam_channel::{Receiver, bounded};
use simplex_client::types::model::SyncStatus;

use super::connect::PQ_WAIT_MS;
use super::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
use super::repair::REPAIR_WAIT_MS;
use super::run::Driver;
use super::state::Request;
use crate::event::Event;
use crate::health::{ConnectionProblem, WELCOME_WAIT_MS};
use crate::wire::Wire;

/// A saved community whose hello went `ago` ms ago and has no welcome yet.
fn waiting(ago: u64) -> (Keep, Driver, Receiver<Event>) {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let now = d.now();
    let link = d.links.get_mut(&STALE).unwrap();
    link.session.hello(now).unwrap();
    link.health.waiting_since = Some(now.saturating_sub(ago));
    ((dir, client), d, events)
}

/// What the test keeps alive: the store's folder and the SimpleX client the driver uses.
type Keep = (tempfile::TempDir, crate::Client);

/// The connection events told since the last call.
fn told(events: &Receiver<Event>) -> Vec<String> {
    events
        .try_iter()
        .filter_map(|e| match e {
            Event::ConnectionProblem { problem, .. } => Some(format!("problem {problem:?}")),
            Event::ConnectionRepairing {
                manual, attempt, ..
            } => Some(format!("repairing manual={manual} attempt={attempt}")),
            Event::ConnectionBroken { .. } => Some("broken".into()),
            Event::ConnectionRepaired(_) => Some("repaired".into()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_saved_community_without_a_welcome_is_reported_and_repaired_then_again_later() {
    let (_dir, mut d, events) = waiting(WELCOME_WAIT_MS - 1_000);
    d.tick();
    assert!(told(&events).is_empty(), "a slow host has a minute");
    d.links.get_mut(&STALE).unwrap().health.waiting_since = Some(d.now() - WELCOME_WAIT_MS);
    d.tick();
    let first = told(&events);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first[0].starts_with("problem NoWelcome"), "{first:?}");
    assert_eq!(first[1], "repairing manual=false attempt=1");
    d.tick();
    assert!(told(&events).is_empty(), "once, and the next repair waits");
    let next = d.links[&STALE].health.next_repair.unwrap();
    assert!(
        next >= d.now() + REPAIR_WAIT_MS - 1_000,
        "two minutes later"
    );
    d.links.get_mut(&STALE).unwrap().health.next_repair = Some(d.now());
    d.tick();
    assert_eq!(
        told(&events),
        ["broken", "repairing manual=false attempt=2"]
    );
}

#[test]
fn nothing_is_judged_while_no_relay_is_reachable() {
    let (_dir, mut d, events) = waiting(10 * WELCOME_WAIT_MS);
    d.on_wire(Wire::Offline(true));
    d.tick();
    assert!(told(&events).is_empty());
    d.on_wire(Wire::Offline(false));
    d.tick();
    assert!(
        told(&events).is_empty(),
        "back online, the wait starts again"
    );
}

#[test]
fn the_welcome_after_a_problem_says_the_connection_works_again() {
    let (_dir, mut d, events) = waiting(WELCOME_WAIT_MS);
    d.tick();
    told(&events);
    d.health_welcomed(STALE);
    assert_eq!(told(&events), ["repaired"]);
    let details = d.details(COMMUNITY).unwrap();
    assert_eq!((details.problem, details.repairs), (None, 0));
    assert_eq!(details.waiting_since, None);
}

#[test]
fn the_application_repairs_at_once_and_an_unknown_community_is_refused() {
    let (_dir, mut d, events) = waiting(0);
    let (reply, answer) = bounded(1);
    d.on_request(Request::Repair {
        community: COMMUNITY,
        reply,
    });
    assert!(answer.try_recv().unwrap().is_ok());
    assert_eq!(told(&events), ["repairing manual=true attempt=1"]);
    let (reply, answer) = bounded(1);
    let other = zaun_community_protocol::ids::CommunityId::from_bytes([6; 32]);
    d.on_request(Request::Repair {
        community: other,
        reply,
    });
    assert!(matches!(
        answer.try_recv().unwrap(),
        Err(crate::Error::UnknownCommunity)
    ));
}

#[test]
fn a_ratchet_out_of_step_is_reported_and_its_end_says_hello_again() {
    let (_dir, mut d, events) = waiting(0);
    d.on_wire(Wire::Sync(STALE, SyncStatus::Allowed));
    assert_eq!(told(&events), ["problem Undecryptable"]);
    d.flush();
    let sent = d.stats.snapshot().messages_out;
    d.on_wire(Wire::Sync(STALE, SyncStatus::Ok));
    d.flush();
    assert_eq!(d.stats.snapshot().messages_out, sent + 1, "a new hello");
    let details = d.details(COMMUNITY).unwrap();
    assert_eq!(details.ratchet, Some(SyncStatus::Ok));
    assert_eq!(details.state, "connecting");
}

#[test]
fn a_saved_connection_whose_post_quantum_does_not_return_is_kept_and_repaired() {
    let (_dir, mut d, events) = waiting(0);
    d.on_wire(Wire::Changed(STALE, false));
    d.links.get_mut(&STALE).unwrap().pq_off_since = Some(d.now() - PQ_WAIT_MS);
    d.tick();
    assert!(
        d.links.contains_key(&STALE),
        "never closed: it is the member's only connection"
    );
    assert_eq!(
        told(&events),
        [
            format!("problem {:?}", ConnectionProblem::NoPostQuantum),
            "repairing manual=false attempt=1".into()
        ]
    );
}
