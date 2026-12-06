//! Asking before joining voice (specification §8.12, "Consent"): joining always shows the
//! user's IP address to someone. With `relay` it is the host's operator, through its TURN
//! server; with `all` the operator and possibly the other participants; with `direct` every
//! other participant. A client asks before it first joins voice on a host, naming who will
//! see the address under that host's `ice_policy`, and again when the policy becomes more
//! revealing. The application asks; this module says what and when.

use zaun_community_protocol::command::object::IcePolicy;

/// How much `policy` reveals of the user's address: `relay` < `all` < `direct`.
const fn rank(policy: IcePolicy) -> u8 {
    match policy {
        IcePolicy::Relay => 0,
        IcePolicy::All => 1,
        IcePolicy::Direct => 2,
    }
}

/// Whether the user's `consent` (the most revealing policy they accepted for this host)
/// covers the host's `policy`.
#[must_use]
pub const fn consented(policy: IcePolicy, consent: Option<IcePolicy>) -> bool {
    match consent {
        Some(c) => rank(policy) <= rank(c),
        None => false,
    }
}

/// The question to ask the user before joining voice on a host whose `ice_policy` is
/// `policy`; offer "Join" and "Cancel", and optionally "Don't ask again for this host"
/// (remembered per host and policy).
#[must_use]
pub const fn consent_text(policy: IcePolicy) -> &'static str {
    match policy {
        IcePolicy::Relay => {
            "Joining voice shows your IP address to the operator of this community's host, \
             whose relay carries the audio. Other participants do not see it. Your audio \
             stays end-to-end encrypted. Join?"
        }
        IcePolicy::All => {
            "Joining voice shows your IP address to the operator of this community's host and \
             may show it to the other people in the call, if a direct connection is made. Your \
             audio stays end-to-end encrypted. Join?"
        }
        IcePolicy::Direct => {
            "This host has no relay. Joining voice shows your IP address to everyone in the \
             call. Your audio stays end-to-end encrypted. Join?"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_covers_its_policy_and_less_revealing_ones_never_more() {
        use IcePolicy::{All, Direct, Relay};
        assert!(!consented(Relay, None), "never asked: always ask");
        assert!(consented(Relay, Some(Relay)));
        assert!(!consented(All, Some(Relay)), "more revealing: ask again");
        assert!(consented(Relay, Some(Direct)) && consented(All, Some(Direct)));
        assert!(!consented(Direct, Some(All)));
        for p in [Relay, All, Direct] {
            assert!(consent_text(p).contains("IP address"));
        }
    }
}
