//! The spread after a hold or a reconnect: random, bounded, user actions first.

use crate::limits::kind::Lane;
use crate::limits::spread::{
    BACKGROUND_AFTER_MS, BACKGROUND_SPREAD_MS, USER_SPREAD_MS, jittered, release_at,
};

#[test]
fn the_spread_stays_within_its_lanes_bounds() {
    for _ in 0..2_000 {
        let u = jittered(10_000, Lane::User);
        assert!((10_000..10_000 + USER_SPREAD_MS).contains(&u), "{u}");
        let b = jittered(10_000, Lane::Background);
        let start = 10_000 + BACKGROUND_AFTER_MS;
        assert!((start..start + BACKGROUND_SPREAD_MS).contains(&b), "{b}");
    }
}

#[test]
fn background_reading_never_goes_before_a_user_action_of_the_same_moment() {
    let latest_user = release_at(0, Lane::User, |max| max);
    let earliest_background = release_at(0, Lane::Background, |_| 0);
    assert!(latest_user < earliest_background);
}

#[test]
fn the_spread_is_actually_spread() {
    let draws: std::collections::BTreeSet<u64> =
        (0..200).map(|_| jittered(0, Lane::Background)).collect();
    assert!(draws.len() > 50, "not one instant for everyone");
}

#[test]
fn a_draw_out_of_range_is_clamped() {
    assert_eq!(release_at(0, Lane::User, |_| u64::MAX), USER_SPREAD_MS);
}
