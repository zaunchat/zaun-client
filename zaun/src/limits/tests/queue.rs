//! The queue: user actions first, each group in the order asked, and what waits too long or
//! whose community goes leaves.

use zaun_community_protocol::envelope::RateCategory as K;

use super::{A, B};
use crate::limits::kind::Lane;
use crate::limits::queue::{Queue, Verdict, Waiting};

fn w(
    community: zaun_community_protocol::ids::CommunityId,
    category: Option<K>,
    item: u32,
) -> Waiting<u32> {
    Waiting {
        community,
        category,
        channel: None,
        new_message: false,
        not_before: 0,
        queued: u64::from(item),
        item,
    }
}

fn items(v: Vec<Waiting<u32>>) -> Vec<u32> {
    v.into_iter().map(|w| w.item).collect()
}

#[test]
fn user_actions_go_before_background_reading() {
    let mut q = Queue::default();
    q.push(Lane::Background, w(A, Some(K::History), 1));
    q.push(Lane::User, w(A, Some(K::Messages), 2));
    q.push(Lane::Background, w(A, Some(K::Sync), 3));
    q.push(Lane::User, w(A, Some(K::Reactions), 4));
    assert_eq!(items(q.take(0, |_, _| Verdict::Go)), [2, 4, 1, 3]);
    assert!(q.is_empty());
}

#[test]
fn a_waiting_command_keeps_the_rest_of_its_group_behind_it() {
    let mut q = Queue::default();
    for i in 1..=3 {
        q.push(Lane::User, w(A, Some(K::Messages), i));
    }
    // The first must wait; the later ones would be allowed, but never overtake it.
    let went = q.take(0, |_, w| {
        if w.item == 1 {
            Verdict::Wait
        } else {
            Verdict::Go
        }
    });
    assert!(went.is_empty());
    assert!(q.waits(Lane::User, &w(A, Some(K::Messages), 0)));
    assert_eq!(items(q.take(0, |_, _| Verdict::Go)), [1, 2, 3]);
}

#[test]
fn other_groups_overtake_a_held_one() {
    let mut q = Queue::default();
    q.push(Lane::User, w(A, Some(K::Messages), 1));
    q.push(Lane::User, w(A, Some(K::Reactions), 2));
    q.push(Lane::User, w(B, Some(K::Messages), 3));
    let went = q.take(0, |_, w| {
        if w.item == 1 {
            Verdict::Wait
        } else {
            Verdict::Go
        }
    });
    assert_eq!(items(went), [2, 3]);
    assert!(!q.waits(Lane::User, &w(A, Some(K::Reactions), 0)));
}

#[test]
fn a_channel_waiting_holds_no_other_channel() {
    let mut q = Queue::default();
    let mut general = w(A, Some(K::Messages), 1);
    general.channel = Some(super::GENERAL);
    let mut random = w(A, Some(K::Messages), 2);
    random.channel = Some(super::RANDOM);
    q.push(Lane::User, general);
    q.push(Lane::User, random);
    let went = q.take(0, |_, w| {
        if w.item == 1 {
            Verdict::Wait
        } else {
            Verdict::Go
        }
    });
    assert_eq!(items(went), [2]);
}

#[test]
fn nothing_goes_before_its_spread_release_time() {
    let mut q = Queue::default();
    let mut late = w(A, None, 1);
    late.not_before = 500;
    q.push(Lane::User, late);
    assert!(q.take(499, |_, _| Verdict::Go).is_empty());
    assert_eq!(items(q.take(500, |_, _| Verdict::Go)), [1]);
}

#[test]
fn what_waited_too_long_or_whose_community_went_leaves() {
    let mut q = Queue::default();
    q.push(Lane::User, w(A, None, 10));
    q.push(Lane::Background, w(B, None, 20));
    q.push(Lane::User, w(B, None, 30));
    assert_eq!(items(q.overdue(15)), [10]);
    assert_eq!(items(q.drain_community(B)), [30, 20]);
    assert!(q.is_empty());
}

#[test]
fn a_reconnect_puts_off_only_that_communitys_commands() {
    let mut q = Queue::default();
    q.push(Lane::User, w(A, None, 1));
    q.push(Lane::Background, w(A, None, 2));
    q.push(Lane::User, w(B, None, 3));
    q.defer(A, |lane| match lane {
        Lane::User => 100,
        Lane::Background => 900,
    });
    assert_eq!(items(q.take(100, |_, _| Verdict::Go)), [1, 3]);
    assert_eq!(items(q.take(900, |_, _| Verdict::Go)), [2]);
}
