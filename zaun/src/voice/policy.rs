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
//! A peer's candidates are its own choice: reaching a peer's address from the relay shows the
//! peer nothing about this device. Only so many are tried per connection
//! ([`remote_sdp`]), and a stay that runs inside a server (a hosted bot's) may refuse
//! addresses it must not probe directly, such as the server's own network.

#[cfg(not(target_arch = "wasm32"))]
use std::net::IpAddr;

#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn admits(paths: Paths, c: &Candidate) -> bool {
    match c.kind() {
        CandidateKind::Relayed => paths.relay,
        _ => paths.host,
    }
}

/// This device's SDP with every candidate line `paths` does not admit removed.
#[cfg(not(target_arch = "wasm32"))]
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

/// Whether this stay tries a peer's candidate `c`: there is `room` for one more, and `reach`
/// (when given) accepts its address.
#[cfg(not(target_arch = "wasm32"))]
fn tries(c: &Candidate, reach: Option<fn(IpAddr) -> bool>, room: usize) -> bool {
    room > 0 && reach.is_none_or(|ok| ok(c.addr().ip()))
}

/// A peer's SDP with only the candidates this stay tries: at most `room`, at addresses
/// `reach` accepts (when given); lines that do not parse go too. Returns the SDP and the
/// candidates kept.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn remote_sdp(
    sdp: &str,
    reach: Option<fn(IpAddr) -> bool>,
    mut room: usize,
) -> (String, Vec<Candidate>) {
    let mut out = String::with_capacity(sdp.len());
    let mut kept = Vec::new();
    for line in sdp.split_inclusive('\n') {
        match line.trim_end().strip_prefix("a=") {
            Some(c) if c.starts_with("candidate:") => {
                if let Ok(c) = Candidate::from_sdp_string(c)
                    && tries(&c, reach, room)
                {
                    room -= 1;
                    kept.push(c);
                    out.push_str(line);
                }
            }
            _ => out.push_str(line),
        }
    }
    (out, kept)
}

/// A peer's trickled candidate (`candidate:…`), when this stay tries it (see
/// [`remote_sdp`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn remote_candidate(
    c: &str,
    reach: Option<fn(IpAddr) -> bool>,
    room: usize,
) -> Option<Candidate> {
    Candidate::from_sdp_string(c)
        .ok()
        .filter(|c| tries(c, reach, room))
}

/// The type of an SDP candidate (`candidate:… typ relay …`), read from its text.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the WebAssembly build's; tested natively")
)]
fn candidate_type(candidate: &str) -> Option<&str> {
    let mut words = candidate.split_ascii_whitespace();
    words.find(|w| *w == "typ")?;
    words.next()
}

/// A browser's SDP as this device offers it: candidates `paths` does not admit removed, and
/// on a relay candidate the related address (`raddr`, the device's own address as the relay
/// saw it) replaced with `0.0.0.0:0`, so peers learn only the relay's.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the WebAssembly build's; tested natively")
)]
pub(crate) fn filter_browser_sdp(paths: Paths, sdp: &str) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split_inclusive('\n') {
        let Some(c) = line.trim_end().strip_prefix("a=candidate:") else {
            out.push_str(line);
            continue;
        };
        let kept = match candidate_type(c) {
            Some("relay") => paths.relay,
            Some(_) => paths.host,
            None => false,
        };
        if !kept {
            continue;
        }
        if candidate_type(c) != Some("relay") {
            out.push_str(line);
            continue;
        }
        let mut words: Vec<&str> = c.split_ascii_whitespace().collect();
        for i in 0..words.len().saturating_sub(1) {
            match words[i] {
                "raddr" => words[i + 1] = "0.0.0.0",
                "rport" => words[i + 1] = "0",
                _ => {}
            }
        }
        out.push_str("a=candidate:");
        out.push_str(&words.join(" "));
        out.push_str("\r\n");
    }
    out
}

/// Whether an SDP holds a relay candidate.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the WebAssembly build's; tested natively")
)]
pub(crate) fn has_relay(sdp: &str) -> bool {
    sdp.lines()
        .filter_map(|l| l.trim_end().strip_prefix("a=candidate:"))
        .any(|c| candidate_type(c) == Some("relay"))
}

#[cfg(test)]
mod browser_tests {
    use super::*;

    const SDP: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 198.51.100.7\r\n\
        a=candidate:1 1 udp 2122260223 10.0.0.5 50000 typ host generation 0\r\n\
        a=candidate:2 1 udp 1686052607 203.0.113.9 50001 typ srflx raddr 10.0.0.5 rport 50000\r\n\
        a=candidate:3 1 udp 41885439 198.51.100.7 50002 typ relay raddr 203.0.113.9 rport 50001 generation 0\r\n\
        a=mid:0\r\n";

    #[test]
    fn a_browser_offers_the_relay_only_and_never_names_its_own_address() {
        let only = filter_browser_sdp(Paths::RELAY_ONLY, SDP);
        assert!(
            !only.contains("10.0.0.5") && !only.contains("203.0.113.9"),
            "{only}"
        );
        assert!(only.contains("198.51.100.7 50002 typ relay raddr 0.0.0.0 rport 0 generation 0"));
        assert!(only.contains("a=mid:0") && has_relay(&only));
        let direct = filter_browser_sdp(Paths::DIRECT, SDP);
        assert_eq!(direct.matches("a=candidate").count(), 2);
        assert!(!has_relay(&direct));
        assert_eq!(
            filter_browser_sdp(Paths::BOTH, SDP)
                .matches("a=candidate")
                .count(),
            3
        );
        assert!(!has_relay("v=0\r\na=candidate:x\r\n"));
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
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
        assert_eq!(remote_sdp(&sdp, None, 16).1.len(), 3);
    }

    /// Reaches neither loopback, private nor link-local addresses.
    fn outside(ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_private() && !v4.is_link_local(),
            IpAddr::V6(_) => false,
        }
    }

    #[test]
    fn a_peers_candidates_are_filtered_and_bounded() {
        let at = |addr: &str| {
            Candidate::host(addr.parse::<SocketAddr>().unwrap(), "udp")
                .unwrap()
                .to_sdp_string()
        };
        let sdp = format!(
            "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na={}\r\na={}\r\n\
             a=candidate:9 1 udp 2122260223 169.254.1.1 4002 typ host\r\na={}\r\n\
             a=candidate:1 1 udp 1 peer.local 9 typ host\r\na=mid:0\r\n",
            at("10.0.0.5:4000"),
            at("127.0.0.1:4001"),
            relay().to_sdp_string(),
        );
        // Within a server: only the public relay is kept, and the rest of the SDP stays.
        let (kept, theirs) = remote_sdp(&sdp, Some(outside), 16);
        assert_eq!(theirs.len(), 1, "{kept}");
        assert_eq!(kept.matches("a=candidate").count(), 1, "{kept}");
        assert!(
            kept.contains("typ relay") && kept.contains("a=mid:0"),
            "{kept}"
        );
        // Anywhere: every candidate that parses, up to the room left.
        let (kept, theirs) = remote_sdp(&sdp, None, 16);
        assert_eq!((theirs.len(), kept.matches("a=candidate").count()), (4, 4));
        let (kept, theirs) = remote_sdp(&sdp, None, 2);
        assert_eq!((theirs.len(), kept.matches("a=candidate").count()), (2, 2));
        // A trickled one, alike.
        let private = at("192.168.1.9:5000");
        assert!(remote_candidate(&private, Some(outside), 16).is_none());
        assert!(remote_candidate(&private, None, 16).is_some());
        assert!(remote_candidate(&private, None, 0).is_none(), "no room");
        assert!(remote_candidate(&relay().to_sdp_string(), Some(outside), 1).is_some());
    }
}
