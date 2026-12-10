//! Holds: what each one keeps back, and how refusals merge and pass.

use zaun_community_protocol::envelope::{RateCategory as K, RateScope as S};

use super::{A, B, GENERAL, RANDOM, hold};
use crate::limits::holds::{Holds, Recorded, Target};
use crate::limits::kind::category;
use crate::rate::RateReason;

fn target(
    community: zaun_community_protocol::ids::CommunityId,
    channel: Option<zaun_community_protocol::ids::ChannelId>,
    kind: &str,
) -> Target<'_> {
    Target {
        community,
        channel,
        kind,
        category: category(kind),
    }
}

#[test]
fn a_member_hold_keeps_back_only_its_own_budget() {
    let mut h = Holds::default();
    h.record(hold(A, S::Member, None, Some(K::Messages), None, 5_000));
    assert!(
        h.blocking(&target(A, Some(GENERAL), "message.send"), 0)
            .is_some()
    );
    assert!(
        h.blocking(&target(A, Some(RANDOM), "message.edit"), 0)
            .is_some()
    );
    assert!(
        h.blocking(&target(A, Some(GENERAL), "reaction.add"), 0)
            .is_none()
    );
    assert!(h.blocking(&target(A, None, "member.list"), 0).is_none());
}

#[test]
fn a_commands_hold_or_one_without_a_category_keeps_back_every_command() {
    let mut h = Holds::default();
    h.record(hold(A, S::Member, None, Some(K::Commands), None, 5_000));
    assert!(h.blocking(&target(A, None, "member.list"), 0).is_some());
    let mut h = Holds::default();
    h.record(hold(A, S::Connection, None, None, None, 5_000));
    assert!(
        h.blocking(&target(A, Some(GENERAL), "reaction.add"), 0)
            .is_some()
    );
}

#[test]
fn a_channel_hold_keeps_back_only_its_channel() {
    let mut h = Holds::default();
    h.record(hold(
        A,
        S::Channel,
        Some(GENERAL),
        Some(K::Messages),
        None,
        5_000,
    ));
    assert!(
        h.blocking(&target(A, Some(GENERAL), "message.send"), 0)
            .is_some()
    );
    assert!(
        h.blocking(&target(A, Some(RANDOM), "message.send"), 0)
            .is_none()
    );
}

#[test]
fn slowmode_keeps_back_only_new_messages_in_its_channel() {
    let mut h = Holds::default();
    let r = Some(RateReason::Slowmode);
    h.record(hold(
        A,
        S::Channel,
        Some(GENERAL),
        Some(K::Messages),
        r,
        5_000,
    ));
    assert!(
        h.blocking(&target(A, Some(GENERAL), "message.send"), 0)
            .is_some()
    );
    assert!(
        h.blocking(&target(A, Some(GENERAL), "message.edit"), 0)
            .is_none()
    );
    assert!(
        h.blocking(&target(A, Some(RANDOM), "message.send"), 0)
            .is_none()
    );
}

#[test]
fn a_hold_never_keeps_back_another_community_or_after_it_passed() {
    let mut h = Holds::default();
    h.record(hold(A, S::Member, None, None, None, 5_000));
    assert!(h.blocking(&target(B, None, "message.send"), 0).is_none());
    assert!(
        h.blocking(&target(A, None, "message.send"), 5_000)
            .is_none()
    );
}

#[test]
fn refusals_of_one_key_are_one_hold_that_only_grows() {
    let mut h = Holds::default();
    let at = |until| hold(A, S::Member, None, Some(K::Messages), None, until);
    assert_eq!(h.record(at(5_000)), Recorded::New);
    assert_eq!(
        h.record(at(4_000)),
        Recorded::Same,
        "an earlier end changes nothing"
    );
    assert_eq!(h.record(at(9_000)), Recorded::Extended);
    assert_eq!(h.of(Some(A)).len(), 1);
    assert_eq!(h.of(Some(A))[0].until, 9_000);
    // Slowmode is its own key, even on the same channel and budget.
    let slow = Some(RateReason::Slowmode);
    h.record(hold(
        A,
        S::Channel,
        Some(GENERAL),
        Some(K::Messages),
        slow,
        1_000,
    ));
    h.record(hold(
        A,
        S::Channel,
        Some(GENERAL),
        Some(K::Messages),
        None,
        1_000,
    ));
    assert_eq!(h.of(None).len(), 3);
    assert!(h.of(Some(B)).is_empty());
}

#[test]
fn a_passed_hold_leaves_and_says_whether_the_application_heard_of_it() {
    let mut h = Holds::default();
    let told = hold(A, S::Member, None, Some(K::Messages), None, 1_000);
    let quiet = hold(
        A,
        S::Host,
        None,
        Some(K::History),
        Some(RateReason::Overload),
        2_000,
    );
    h.record(told.clone());
    h.record(quiet);
    h.announce(&told);
    assert_eq!(h.told(&told), Some(1_000));
    assert!(h.expire(999).is_empty());
    assert_eq!(h.expire(1_000), vec![(told, true)]);
    let gone = h.expire(5_000);
    assert_eq!(gone.len(), 1);
    assert!(!gone[0].1, "the background hold was never told");
    assert!(h.of(None).is_empty());
}
