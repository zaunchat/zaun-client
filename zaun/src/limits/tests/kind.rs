//! Lanes and budgets of commands, as the host charges them.

use zaun_community_protocol::envelope::RateCategory;

use crate::limits::kind::{Lane, category, lane, slowed};

#[test]
fn reading_is_background_and_what_a_person_does_is_a_user_action() {
    for kind in [
        "message.history",
        "message.search",
        "member.list",
        "member.get",
        "presence.list",
        "sync.snapshot",
        "expression.fetch",
        "attachment.download",
        "channel.pins",
    ] {
        assert_eq!(lane(kind), Lane::Background, "{kind}");
    }
    for kind in [
        "message.send",
        "message.edit",
        "message.delete",
        "reaction.add",
        "message.pin",
        "attachment.upload",
        "member.update",
        "member.status.set",
        "interaction.create",
    ] {
        assert_eq!(lane(kind), Lane::User, "{kind}");
    }
}

#[test]
fn each_command_is_charged_to_the_budget_the_host_charges() {
    assert_eq!(category("message.edit"), Some(RateCategory::Messages));
    assert_eq!(category("message.unpin"), Some(RateCategory::Messages));
    assert_eq!(category("reaction.remove"), Some(RateCategory::Reactions));
    assert_eq!(category("channel.pins"), Some(RateCategory::History));
    assert_eq!(category("expression.fetch"), Some(RateCategory::Sync));
    assert_eq!(category("member.status.set"), Some(RateCategory::Profile));
    assert_eq!(category("member.list"), None, "commands only");
    assert!(slowed("message.send") && !slowed("message.edit"));
}
