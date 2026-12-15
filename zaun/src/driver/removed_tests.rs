//! Leaving forgets a community here, so a restart does not bring it back and a later join of
//! it from the same store writes its keys afresh.

use std::path::Path;

use crossbeam_channel::{Receiver, bounded, unbounded};
use serde_json::value::RawValue;
use zaun_community_protocol::client::{ClientEvent, ExpectedHost, Response};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::event::RemovalReason;
use zaun_community_protocol::ids::{ChannelId, CommunityId, HostId, MemberId, RequestId};

use super::connect::session;
use super::run::{Driver, Shares};
use super::state::{Link, Waiter};
use crate::cache::CommunityData;
use crate::event::Event;
use crate::store::{Saved, Store};

pub(super) const COMMUNITY: CommunityId = CommunityId::from_bytes([5; 32]);
pub(super) const HOST: HostId = HostId::from_bytes([7; 32]);
const ME: MemberId = MemberId::from_bytes([9; 16]);
pub(super) const STALE: i64 = 3;
/// The host address the member's connection was dialled at.
pub(super) const ADDRESS: &str = "simplex:/contact#/?v=2-7&smp=host";

/// A client on a relay that is never reached, for its SimpleX handle.
pub(super) fn offline_client(dir: &Path) -> crate::Client {
    crate::Client::builder(dir)
        .name("removed")
        .key("zaun-client-removed-test-only")
        .relay("smp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1")
        .log(std::io::sink())
        .start()
        .unwrap()
}

pub(super) fn driver(client: &crate::Client, store: &Path) -> (Driver, Receiver<Event>) {
    let shares = Shares {
        cache: std::sync::Arc::default(),
        pins: crate::pins::Book::default(),
        voice: crate::voice::Routes::default(),
        stats: std::sync::Arc::default(),
        outbox: std::sync::Arc::default(),
        rate: std::sync::Arc::default(),
        e2ee: crate::e2ee::Shared::default(),
    };
    let (out, events) = unbounded();
    let d = Driver::new(
        client.simplex().clone(),
        Store::new(store),
        shares,
        out,
        60_000,
    );
    (d, events)
}

/// What a member of `COMMUNITY` has here: its key, its state, and its connection `friend`.
pub(super) fn member_here(d: &mut Driver, store: &Path, friend: i64) {
    let saved = Saved {
        community_id: COMMUNITY,
        host_id: HOST,
        address: Some(ADDRESS.into()),
        friend,
        member_id: ME,
        member_seq: 41,
        channel_seqs: vec![(ChannelId::from_bytes([1; 16]), 12)],
        incarnation: None,
        accepted: None,
        moving: None,
        pins: crate::pins::PinMap::new(),
    };
    let s = Store::new(store);
    s.create_key(&COMMUNITY, "member.key", &SecretKey::generate().unwrap())
        .unwrap();
    s.save(&saved).unwrap();
    let mut link = Link::new(friend, session(ExpectedHost::Id(HOST), |_| {}), None);
    link.community = Some(COMMUNITY);
    d.links.insert(friend, link);
    let data = CommunityData::new(COMMUNITY, ME, false);
    d.cache.lock().unwrap().insert(COMMUNITY, data);
}

/// The host's answer to a `community.leave` this member sent as request `id`.
fn leave_answered(d: &mut Driver, friend: i64, id: RequestId, ok: bool) -> Response {
    let (tx, rx) = bounded(1);
    let link = d.links.get_mut(&friend).unwrap();
    link.waiters.insert(id, Waiter::User(tx));
    let result = if ok {
        Ok(RawValue::from_string("{}".into()).unwrap())
    } else {
        Err(serde_json::from_str(r#"{"code":"CONFLICT","message":"owner_cannot_leave"}"#).unwrap())
    };
    let r = Response {
        request_id: id,
        kind: "community.leave",
        result,
    };
    d.on_session(friend, ClientEvent::Response(r));
    rx.try_recv().unwrap().unwrap()
}

#[test]
fn a_leave_the_host_accepted_forgets_the_community_and_a_restart_does_not_restore_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);

    // A refused leave (the owner's, say) changes nothing.
    let refused = leave_answered(&mut d, STALE, RequestId::from_bytes([1; 16]), false);
    assert!(refused.result.is_err());
    assert!(d.cache.lock().unwrap().contains_key(&COMMUNITY));
    assert!(events.try_recv().is_err());

    let left = leave_answered(&mut d, STALE, RequestId::from_bytes([2; 16]), true);
    assert!(left.result.is_ok());
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Removed {
            community: COMMUNITY,
            reason: RemovalReason::Left
        })
    ));
    assert!(d.links.is_empty() && d.cache.lock().unwrap().is_empty());
    let saved = Store::new(&store);
    assert!(saved.load_all().is_empty());
    assert!(saved.load_key(&COMMUNITY, "member.key").is_err());

    // A restart over the same store finds nothing to resume and says nothing about it.
    drop(d);
    let (mut again, events) = driver(&client, &store);
    again.restore();
    assert!(again.cache.lock().unwrap().is_empty() && again.links.is_empty());
    assert!(events.try_recv().is_err());
    client.close();
}

#[test]
fn a_join_after_an_earlier_membership_replaces_its_key_and_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    // Left before leaving forgot anything, or removed while away: the old key, state and a
    // connection that never comes back are still here.
    member_here(&mut d, &store, STALE);
    assert_eq!(
        d.join_refused(COMMUNITY),
        None,
        "never welcomed in this run"
    );

    let joining = STALE + 1;
    d.links.insert(
        joining,
        Link::new(joining, session(ExpectedHost::Id(HOST), |_| {}), None),
    );
    let key = SecretKey::generate().unwrap();
    let me = MemberId::from_bytes([10; 16]);
    let joined = d.bound(joining, COMMUNITY, me, false, &[("member.key", &key)]);
    assert_eq!(joined.unwrap(), COMMUNITY);

    let saved = Store::new(&store);
    let loaded = saved.load_key(&COMMUNITY, "member.key").unwrap();
    assert_eq!(loaded.public_key(), key.public_key());
    assert!(saved.load_all().is_empty(), "the old state.json is gone");
    assert_eq!(d.links.keys().copied().collect::<Vec<_>>(), [joining]);
    assert_eq!(d.cache.lock().unwrap()[&COMMUNITY].me, me);
    client.close();
}

#[test]
fn an_owners_device_never_joins_its_community_nor_loses_the_root_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let root = SecretKey::generate().unwrap();
    Store::new(&store)
        .create_key(&COMMUNITY, "root.key", &root)
        .unwrap();
    assert!(
        d.join_refused(COMMUNITY)
            .is_some_and(|why| why.contains("root key"))
    );

    // Even a binding that got this far keeps the root key.
    d.supersede(COMMUNITY, STALE + 1);
    let kept = Store::new(&store).load_key(&COMMUNITY, "root.key").unwrap();
    assert_eq!(kept.public_key(), root.public_key());
    client.close();
}

#[test]
fn a_saved_communitys_rejected_welcome_keeps_it_saved() {
    use zaun_community_protocol::client::WelcomeError;

    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    d.links.get_mut(&STALE).unwrap().purpose = Some(super::state::Purpose::Resume);

    // An expired delegation: the host no longer offers the community, so the proof names none.
    d.on_session(
        STALE,
        ClientEvent::WelcomeRejected(WelcomeError::MissingCommunity),
    );
    assert!(!d.links.contains_key(&STALE), "its session stops");
    let disconnected = events
        .try_iter()
        .any(|e| matches!(e, Event::Disconnected(c) if c == COMMUNITY));
    assert!(disconnected);
    let saved = Store::new(&store).load_all();
    assert_eq!(saved.len(), 1, "a restart tries again");
    assert!(d.cache.lock().unwrap().contains_key(&COMMUNITY));
    client.close();
}
