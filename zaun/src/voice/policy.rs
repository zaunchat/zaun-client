//! Which network paths a stay may use (specification §8.12, `ice_policy`).
//!
//! Peer-to-peer media shows every participant's IP address to the others. A host that lists a
//! TURN relay says `relay` (only relayed candidates) or `all`; a host with none says `direct`.
//! This client takes a direct path only when the application opted in
//! ([`VoiceOptions::allow_direct`](super::VoiceOptions::allow_direct)).

use str0m::{Candidate, CandidateKind};
use zaun_community_protocol::command::object::IcePolicy;

/// The paths a stay uses, decided from the host's policy and the application's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paths {
    /// Only relayed (TURN) candidates, local and remote.
    #[allow(
        dead_code,
        reason = "chosen once a TURN client gathers relayed candidates; the filter is ready"
    )]
    RelayOnly,
    /// Host candidates too: peers learn this device's address.
    Direct,
}

/// Why a stay cannot start under the host's policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PolicyRefusal {
    /// The host has no relay and the application did not allow direct connections.
    DirectNotAllowed,
    /// The host wants relayed media, and this client has no TURN client yet.
    RelayUnsupported,
}

impl PolicyRefusal {
    /// A message naming no address or secret.
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::DirectNotAllowed => {
                "the host has no media relay: a direct connection would show this device's IP \
                 address to the other participants (set VoiceOptions::allow_direct to accept)"
            }
            Self::RelayUnsupported => {
                "the host asks for relayed media, and this client cannot use TURN relays yet"
            }
        }
    }
}

/// The paths to use, or why none may be used.
pub(crate) fn decide(policy: IcePolicy, allow_direct: bool) -> Result<Paths, PolicyRefusal> {
    match (policy, allow_direct) {
        (IcePolicy::Direct | IcePolicy::All, true) => Ok(Paths::Direct),
        (IcePolicy::Direct, false) => Err(PolicyRefusal::DirectNotAllowed),
        // `all` prefers a relay; without a TURN client only relaying keeps the address private.
        (IcePolicy::Relay | IcePolicy::All, false) | (IcePolicy::Relay, true) => {
            Err(PolicyRefusal::RelayUnsupported)
        }
    }
}

/// Whether a candidate (local or remote) may be used under `paths`.
pub(crate) fn admits(paths: Paths, c: &Candidate) -> bool {
    match paths {
        Paths::Direct => true,
        Paths::RelayOnly => c.kind() == CandidateKind::Relayed,
    }
}

/// The SDP with every candidate line `paths` does not admit removed.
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

    #[test]
    fn direct_is_refused_without_the_applications_consent() {
        assert_eq!(
            decide(IcePolicy::Direct, false),
            Err(PolicyRefusal::DirectNotAllowed)
        );
        assert_eq!(decide(IcePolicy::Direct, true), Ok(Paths::Direct));
        assert_eq!(decide(IcePolicy::All, true), Ok(Paths::Direct));
        assert_eq!(
            decide(IcePolicy::Relay, true),
            Err(PolicyRefusal::RelayUnsupported)
        );
        assert_eq!(
            decide(IcePolicy::All, false),
            Err(PolicyRefusal::RelayUnsupported)
        );
        assert!(!PolicyRefusal::DirectNotAllowed.text().contains("127.0.0.1"));
    }

    #[test]
    fn relay_only_admits_relayed_candidates_and_drops_the_rest_from_an_sdp() {
        assert!(!admits(Paths::RelayOnly, &host()));
        assert!(admits(Paths::RelayOnly, &relay()));
        assert!(admits(Paths::Direct, &host()));
        let sdp = format!(
            "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na={}\r\na={}\r\na=mid:0\r\n",
            host().to_sdp_string(),
            relay().to_sdp_string()
        );
        let only = filter_sdp(Paths::RelayOnly, &sdp);
        assert!(!only.contains("typ host"), "{only}");
        assert!(only.contains("typ relay"), "{only}");
        assert!(only.contains("a=mid:0"));
        assert_eq!(filter_sdp(Paths::Direct, &sdp), sdp);
    }
}
