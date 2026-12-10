//! Pacing under the welcome's budgets: 90 % of the scaled burst, refilled evenly, with a
//! reserve of the commands budget for user actions.

use zaun_community_protocol::envelope::RateCategory as K;

use super::welcome;
use crate::limits::kind::Lane;
use crate::limits::pacer::{Cost, Pacer};

const fn cost(category: Option<K>, lane: Lane) -> Cost {
    Cost {
        category,
        mentions: 0,
        lane,
    }
}

/// How many of `c` go at `now` before the pacer says wait.
fn burst(p: &mut Pacer, c: Cost, now: u64) -> u32 {
    let mut n = 0;
    while p.ready_at(c, now) <= now && n < 10_000 {
        p.take(c, now);
        n += 1;
    }
    n
}

#[test]
fn an_older_host_without_budgets_is_never_paced() {
    let mut p = Pacer::default();
    p.configure(&serde_json::Map::new());
    assert_eq!(
        burst(&mut p, cost(Some(K::Messages), Lane::User), 0),
        10_000
    );
}

#[test]
fn the_pacer_allows_ninety_percent_of_the_burst_then_one_per_interval() {
    let mut p = Pacer::default();
    p.configure(&welcome(100));
    let c = cost(Some(K::Reactions), Lane::User);
    assert_eq!(burst(&mut p, c, 1_000), 54, "90 % of 60");
    let next = p.ready_at(c, 1_000);
    assert!(
        next > 1_000 && next <= 1_000 + 60_000 / 54,
        "then one per window / cap"
    );
    assert_eq!(burst(&mut p, c, next), 1);
}

#[test]
fn standing_scales_content_budgets_and_not_commands_history_or_sync() {
    let mut new = Pacer::default();
    new.configure(&welcome(50));
    assert_eq!(burst(&mut new, cost(Some(K::Reactions), Lane::User), 0), 27);
    let mut owner = Pacer::default();
    owner.configure(&welcome(400));
    assert_eq!(
        burst(&mut owner, cost(Some(K::Profile), Lane::User), 0),
        18,
        "90 % of 20"
    );
    let mut new = Pacer::default();
    new.configure(&welcome(50));
    assert_eq!(
        burst(&mut new, cost(Some(K::History), Lane::Background), 0),
        27
    );
}

#[test]
fn background_reading_leaves_a_quarter_of_the_commands_budget_to_user_actions() {
    let mut p = Pacer::default();
    p.configure(&welcome(100));
    // commands: 120 per 6 s, paced at 108; background stops with about 27 left.
    let bg = burst(&mut p, cost(None, Lane::Background), 0);
    assert!((80..=82).contains(&bg), "{bg}");
    let user = burst(&mut p, cost(None, Lane::User), 0);
    assert!(user >= 26 && bg + user <= 109, "{user}");
}

#[test]
fn mentions_are_charged_besides_the_message() {
    let mut p = Pacer::default();
    p.configure(&welcome(100));
    let heavy = Cost {
        category: Some(K::Messages),
        mentions: 20,
        lane: Lane::User,
    };
    // mentions: 180 paced; nine @everyone posts empty it.
    assert_eq!(burst(&mut p, heavy, 0), 9);
    let m = zaun_community_protocol::command::object::Mentions {
        everyone: true,
        members: vec![zaun_community_protocol::ids::MemberId::from_bytes([1; 16])],
        roles: vec![zaun_community_protocol::ids::RoleId::from_bytes([2; 16])],
    };
    assert_eq!(crate::limits::kind::mention_cost(&m), 26);
}

#[test]
fn an_unchanged_welcome_keeps_what_was_counted_and_a_changed_one_starts_afresh() {
    let mut p = Pacer::default();
    p.configure(&welcome(100));
    let c = cost(Some(K::Profile), Lane::User);
    assert_eq!(burst(&mut p, c, 0), 4);
    p.configure(&welcome(100));
    assert_eq!(burst(&mut p, c, 0), 0, "a reconnect does not refill");
    p.configure(&welcome(200));
    assert_eq!(burst(&mut p, c, 0), 9, "new standing, new budget");
}
