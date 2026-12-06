//! The dialled address (specification §4.2 field 5): a saved community's session is dialled at
//! the address saved with it, and a welcome whose delegation does not list the address
//! dialled is surfaced and never tried again.

use zaun_community_protocol::client::{ClientEvent, Dialled, WelcomeError};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::ids::{Incarnation, MemberId};

use super::moves::Move;
use super::removed_tests::{ADDRESS, COMMUNITY, HOST, STALE, driver, member_here, offline_client};
use super::restore::{resume_config, resumed_session};
use crate::event::Event;
use crate::store::Store;

#[test]
fn a_restored_session_is_dialled_at_the_saved_address_and_refuses_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let mut saved = Store::new(&store).load_all().pop().unwrap();
    let config = resume_config(&saved, None);
    assert_eq!(config.dialled, Dialled::Address(ADDRESS.into()));
    assert_eq!(config.community_id, Some(COMMUNITY));
    saved.address = None;
    assert_eq!(resume_config(&saved, None).dialled, Dialled::Unknown);
    client.close();
}

#[test]
fn a_restored_session_carries_the_saved_cursors_and_their_host_incarnation() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let mut saved = Store::new(&store).load_all().pop().unwrap();
    let incarnation = (HOST, Incarnation::from_bytes([4; 16]));
    saved.incarnation = Some(incarnation);
    let s = resumed_session(&saved, None);
    assert_eq!(s.incarnation(), Some(incarnation), "set before the hello");
    assert_eq!(s.cursors().member(), 41);
    // Saved before incarnations: the first welcome's is adopted without a resync.
    saved.incarnation = None;
    assert_eq!(resumed_session(&saved, None).incarnation(), None);
    client.close();
}

#[test]
fn a_saved_community_answered_by_an_undelegated_host_is_surfaced_and_not_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);

    let refused = WelcomeError::HostAddressNotDelegated;
    d.on_session(STALE, ClientEvent::WelcomeRejected(refused));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::HostNotDelegated(c)) if c == COMMUNITY
    ));
    assert!(matches!(events.try_recv(), Ok(Event::Disconnected(c)) if c == COMMUNITY));
    assert!(events.try_recv().is_err(), "no other warning");
    assert!(d.links.is_empty(), "its session says nothing more");
    assert_eq!(
        Store::new(&store).load_all().len(),
        1,
        "the community stays saved"
    );
    client.close();
}

#[test]
fn a_move_answered_by_an_undelegated_host_is_given_up_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    const NEW: i64 = 4;
    let (tx, rx) = crossbeam_channel::bounded(1);
    d.moves.insert(
        COMMUNITY,
        Move {
            member: MemberId::from_bytes([9; 16]),
            host_key: SecretKey::generate().unwrap().public_key(),
            addresses: vec!["simplex:/contact#/?v=2-7&smp=new".into()],
            epoch: Some(2),
            accepted: None,
            member_seq: 41,
            channel_seqs: Vec::new(),
            old_friend: Some(STALE),
            friend: Some(NEW),
            dialled: Some("simplex:/contact#/?v=2-7&smp=new".into()),
            next_try_ms: u64::MAX,
            attempts: 0,
            reply: Some(tx),
        },
    );
    let refused = WelcomeError::HostAddressNotDelegated;
    d.on_session(NEW, ClientEvent::WelcomeRejected(refused));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::HostNotDelegated(c)) if c == COMMUNITY
    ));
    assert!(d.moves.is_empty(), "no retry is scheduled");
    assert!(matches!(
        rx.try_recv(),
        Ok(Err(crate::Error::HostAddressNotDelegated))
    ));
    assert!(d.links.contains_key(&STALE), "the old host's link stays");
    client.close();
}
