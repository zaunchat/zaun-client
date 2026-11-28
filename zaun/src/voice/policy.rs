//! Which network paths a stay may use (specification §8.12, `ice_policy`).
//!
//! Peer-to-peer media shows every participant's IP address to the others, so this client
//! relays by default: when the host lists a TURN server, media goes through it and peers only
//! ever see the relay's address. A direct path (this device's own address in the SDP) is used
//! only when the application opted in
//! ([`VoiceOptions::allow_direct`](super::VoiceOptions::allow_direct)) and the host allows it.
//!
//! | host policy | `allow_direct` | this device offers |
//! |---|---|---|
//! | `relay` | either | the relay only |
//! | `all` | `false` | the relay only |
//! | `all` | `true` | the relay and its own address |
//! | `direct` | `false` | nothing: the join is refused |
//! | `direct` | `true` | its own address |
//!
//! Only this device's own candidates are filtered. A peer's candidates are its own choice:
//! reaching a peer's address from the relay shows the peer nothing about this device.

use str0m::{Candidate, CandidateKind};
use zaun_community_protocol::command::object::IcePolicy;

/// The local candidates a stay offers, decided from the host's policy and the application's
/// choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Paths {
    /// A TURN allocation's relayed address.
    pub(crate) relay: bool,
    /// This device's own address: peers learn it.
    pub(crate) host: bool,
}

impl Paths {
    /// Relayed only: no peer learns this device's address.
    pub(crate) const RELAY_ONLY: Self = Self {
        relay: true,
        host: false,
    };
    /// This device's address only (the host has no relay).
    pub(crate) const DIRECT: Self = Self {
        relay: false,
        host: true,
    };
    /// Both: the relay, and the direct path the application accepted.
    pub(crate) const BOTH: Self = Self {
        relay: true,
        host: true,
    };
}

/// Why a stay cannot start under the host's policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PolicyRefusal {
    /// The host has no relay and the application did not allow direct connections.
    DirectNotAllowed,
}

impl PolicyRefusal {
    /// A message naming no address or secret.
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::DirectNotAllowed => {
                "the host has no media relay: a direct connection would show this device's IP \
                 address to the other participants (set VoiceOptions::allow_direct to accept)"
            }
        }
    }
}

/// The paths to use, or why none may be used.
pub(crate) const fn decide(policy: IcePolicy, allow_direct: bool) -> Result<Paths, PolicyRefusal> {
    match (policy, allow_direct) {
        (IcePolicy::Relay, _) | (IcePolicy::All, false) => Ok(Paths::RELAY_ONLY),
        (IcePolicy::All, true) => Ok(Paths::BOTH),
        (IcePolicy::Direct, true) => Ok(Paths::DIRECT),
        (IcePolicy::Direct, false) => Err(PolicyRefusal::DirectNotAllowed),
    }
}

/// Whether this device may offer `c` under `paths`. Server- and peer-reflexive candidates
/// carry this device's public address, so they count as direct.
pub(crate) fn admits(paths: Paths, c: &Candidate) -> bool {
    match c.kind() {
        CandidateKind::Relayed => paths.relay,
        _ => paths.host,
    }
}

/// This device's SDP with every candidate line `paths` does not admit removed.
pub(crate) fn filter_sdp(paths: Paths, sdp: &str) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split_inclusive('\n') {
        let keep = match line.trim_end().strip_prefix("a=") {
            Some(c) if c.starts_with("candidate:") => {
                Candidate::from_sdp_string(c).is_ok_and(|c| admits(paths, &c))
            }
            _ => true,
        };
        if keep {
            out.push_str(line);
        }
    }
    out
}

/// The candidates in a peer's SDP (the relay needs a permission for each address).
pub(crate) fn candidates(sdp: &str) -> Vec<Candidate> {
    sdp.lines()
        .filter_map(|l| l.trim_end().strip_prefix("a="))
        .filter(|c| c.starts_with("candidate:"))
        .filter_map(|c| Candidate::from_sdp_string(c).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn host() -> Candidate {
        Candidate::host("127.0.0.1:4000".parse::<SocketAddr>().unwrap(), "udp").unwrap()
    }

    fn relay() -> Candidate {
        let relayed: SocketAddr = "198.51.100.7:50000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:4001".parse().unwrap();
        Candidate::relayed(relayed, local, "udp").unwrap()
    }

    fn srflx() -> Candidate {
        let public: SocketAddr = "203.0.113.9:50001".parse().unwrap();
        let base: SocketAddr = "127.0.0.1:4002".parse().unwrap();
        Candidate::server_reflexive(public, base, "udp").unwrap()
    }

    #[test]
    fn relaying_is_the_default_and_direct_needs_the_applications_consent() {
        assert_eq!(decide(IcePolicy::Relay, false), Ok(Paths::RELAY_ONLY));
        assert_eq!(decide(IcePolicy::Relay, true), Ok(Paths::RELAY_ONLY));
        assert_eq!(decide(IcePolicy::All, false), Ok(Paths::RELAY_ONLY));
        assert_eq!(decide(IcePolicy::All, true), Ok(Paths::BOTH));
        assert_eq!(decide(IcePolicy::Direct, true), Ok(Paths::DIRECT));
        assert_eq!(
            decide(IcePolicy::Direct, false),
            Err(PolicyRefusal::DirectNotAllowed)
        );
        assert!(!PolicyRefusal::DirectNotAllowed.text().contains("127.0.0.1"));
    }

    #[test]
    fn relay_only_offers_relayed_candidates_and_drops_the_rest_from_its_sdp() {
        assert!(!admits(Paths::RELAY_ONLY, &host()));
        assert!(!admits(Paths::RELAY_ONLY, &srflx()));
        assert!(admits(Paths::RELAY_ONLY, &relay()));
        assert!(admits(Paths::DIRECT, &host()));
        assert!(!admits(Paths::DIRECT, &relay()));
        assert!(admits(Paths::BOTH, &host()) && admits(Paths::BOTH, &relay()));
        let sdp = format!(
            "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na={}\r\na={}\r\na={}\r\na=mid:0\r\n",
            host().to_sdp_string(),
            relay().to_sdp_string(),
            srflx().to_sdp_string()
        );
        let only = filter_sdp(Paths::RELAY_ONLY, &sdp);
        assert!(!only.contains("typ host"), "{only}");
        assert!(!only.contains("typ srflx"), "{only}");
        assert!(!only.contains("127.0.0.1") && !only.contains("203.0.113.9"));
        assert!(only.contains("typ relay"), "{only}");
        assert!(only.contains("a=mid:0"));
        assert_eq!(filter_sdp(Paths::BOTH, &sdp), sdp);
        assert_eq!(
            filter_sdp(Paths::DIRECT, &sdp)
                .matches("a=candidate")
                .count(),
            2
        );
        assert_eq!(candidates(&sdp).len(), 3);
    }
}
