//! The viewed channel: said once per change, again after every reconnection (`null` when none
//! is viewed) and before the host's activity window lapses, and never for a community that is
//! gone.

use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::viewing::{REFRESH_MS, ViewingOut};

const A: CommunityId = CommunityId::from_bytes([1; 32]);
const B: CommunityId = CommunityId::from_bytes([2; 32]);
const GENERAL: ChannelId = ChannelId::from_bytes([3; 16]);
const RANDOM: ChannelId = ChannelId::from_bytes([4; 16]);

#[test]
fn each_change_is_said_once_and_the_latest_wins() {
    let mut v = ViewingOut::default();
    v.set(A, Some(GENERAL));
    v.set(A, Some(RANDOM));
    assert_eq!(v.to_send(0), vec![(A, Some(RANDOM))]);
    v.sent(A, 0);
    assert!(v.to_send(1_000).is_empty());

    v.set(A, None);
    assert_eq!(v.to_send(2_000), vec![(A, None)]);
    v.sent(A, 2_000);
    assert!(
        v.to_send(2_000 + REFRESH_MS).is_empty(),
        "a cleared view is not repeated"
    );
}

#[test]
fn views_are_per_community() {
    let mut v = ViewingOut::default();
    v.set(A, Some(GENERAL));
    v.set(B, Some(RANDOM));
    v.sent(A, 0);
    v.sent(B, 0);
    // Moving to B's channel only: A is cleared, B keeps its own.
    v.set(A, None);
    assert_eq!(v.to_send(10), vec![(A, None)]);
}

#[test]
fn every_reconnection_says_the_view_again_and_null_when_none_is_viewed() {
    // The host forgets the view at each hello and, until told, pushes every channel in full.
    let mut v = ViewingOut::default();
    v.set(A, Some(GENERAL));
    v.sent(A, 0);
    v.set(B, None);
    v.sent(B, 0);
    v.reconnected(A);
    v.reconnected(B);
    assert_eq!(v.to_send(5), vec![(A, Some(GENERAL)), (B, None)]);
    // A community never given a view says `null` too.
    let c = CommunityId::from_bytes([9; 32]);
    v.reconnected(c);
    assert!(v.to_send(5).contains(&(c, None)));
}

#[test]
fn with_all_channels_a_reconnection_without_a_view_says_nothing() {
    let mut v = ViewingOut::default();
    v.all_channels = true;
    v.reconnected(A);
    assert!(v.to_send(0).is_empty(), "the host keeps pushing everything");
    v.set(B, Some(GENERAL));
    v.sent(B, 0);
    v.reconnected(B);
    assert_eq!(
        v.to_send(5),
        vec![(B, Some(GENERAL))],
        "a view is still said"
    );
}

#[test]
fn a_held_view_is_repeated_before_the_host_stops_counting_the_member_active() {
    // The host's window is 5 minutes (§10.5).
    const { assert!(REFRESH_MS < 5 * 60_000) };
    let mut v = ViewingOut::default();
    v.set(A, Some(GENERAL));
    v.sent(A, 1_000);
    assert!(v.to_send(1_000 + REFRESH_MS - 1).is_empty());
    assert_eq!(v.to_send(1_000 + REFRESH_MS), vec![(A, Some(GENERAL))]);
}

#[test]
fn a_community_that_is_gone_is_forgotten() {
    let mut v = ViewingOut::default();
    v.set(A, Some(GENERAL));
    v.forget(A);
    assert!(v.to_send(0).is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
mod driver {
    use zaun_community_protocol::ids::ChannelId;

    use crate::driver::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};

    const GENERAL: ChannelId = ChannelId::from_bytes([3; 16]);

    #[test]
    fn a_view_set_before_the_connection_is_ready_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let client = offline_client(&dir.path().join("client"));
        let (mut d, _events) = driver(&client, &store);
        member_here(&mut d, &store, STALE);

        // The session never had its welcome: nothing can go yet, and nothing is lost.
        d.set_viewing(COMMUNITY, Some(GENERAL));
        assert_eq!(d.viewing_out.to_send(0), vec![(COMMUNITY, Some(GENERAL))]);

        // Once the community leaves, its view goes with it.
        d.cache.lock().unwrap().clear();
        d.flush_viewing(0);
        assert!(d.viewing_out.to_send(0).is_empty());
        client.close();
    }
}
