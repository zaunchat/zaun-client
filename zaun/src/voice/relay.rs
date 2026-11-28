//! TURN (RFC 8656) for a stay: one UDP allocation on the stay's socket, shared by every media
//! connection, so peers only ever see the relay's address.
//!
//! The TURN client is sans-IO (`turn-client-proto`), driven from the media thread like str0m.
//! TURN's own authentication (long-term credentials, HMAC-SHA1 message integrity) is the
//! protocol's and protects only the allocation; the relay sees addresses and SFrame
//! ciphertext, never media.
//!
//! The TURN crates log through `tracing`: at `info` they name relayed and peer addresses,
//! and their credential types print the password in `Debug`. An application that installs a
//! `tracing` subscriber should keep the `turn_client_proto`, `stun_proto` and `stun_types`
//! targets at `warn` or quieter.
//!
//! [`Wire`] is the one place a datagram leaves the stay's socket. With no direct path it sends
//! only to the TURN server, whatever str0m or a peer's signal asked for.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use turn_client_proto::api::{
    SendError, TurnClientApi, TurnConfig, TurnEvent, TurnPollRet, TurnRecvRet,
};
use turn_client_proto::stun::Instant as TurnInstant;
use turn_client_proto::types::{TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;
use zaun_community_protocol::command::object::IceServer;
use zeroize::Zeroizing;

/// The TURN port when a URL names none (RFC 8656 §3.1).
const TURN_PORT: u16 = 3478;

/// A TURN server this client can use: `turn:` over UDP, with credentials.
pub(crate) struct TurnServer {
    pub(crate) addr: SocketAddr,
    username: Zeroizing<String>,
    credential: Zeroizing<String>,
}

impl std::fmt::Debug for TurnServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TurnServer(<redacted>)")
    }
}

/// Why no listed TURN server can be used; the text names no address or secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoServer {
    /// None listed.
    NoneListed,
    /// Only `turns:` (TLS) or `?transport=tcp` servers, which this client does not speak yet.
    Unsupported,
    /// A `turn:` server without the username and credential TURN requires.
    NoCredentials,
    /// The servers' names did not resolve.
    Unresolved,
}

impl NoServer {
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::NoneListed => "the host lists no TURN relay",
            Self::Unsupported => {
                "the host's TURN relays are all turns: (TLS) or TCP, which this client cannot use \
                 yet; it speaks turn: over UDP"
            }
            Self::NoCredentials => "the host's TURN relay came without a username and credential",
            Self::Unresolved => "the host's TURN relay could not be resolved",
        }
    }
}

/// `host[:port]` of a `turn:` URL over UDP; `None` for `turns:`, TCP, or a malformed URL.
fn parse_turn_url(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("turn:")?;
    let (hostport, query) = rest.split_once('?').unwrap_or((rest, ""));
    for param in query.split('&').filter(|p| !p.is_empty()) {
        match param.split_once('=') {
            Some(("transport", "udp")) => {}
            Some(("transport", _)) => return None,
            _ => {}
        }
    }
    if let Some(v6) = hostport.strip_prefix('[') {
        let (ip, after) = v6.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => TURN_PORT,
            None => return None,
        };
        return Some((ip.to_owned(), port));
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (hostport, TURN_PORT),
    };
    (!host.is_empty() && !host.contains(':')).then(|| (host.to_owned(), port))
}

/// The usable TURN servers, in the host's order, resolved (a blocking DNS lookup each).
pub(crate) fn servers(ice: &[IceServer]) -> Result<Vec<TurnServer>, NoServer> {
    let mut why = NoServer::NoneListed;
    let mut out = Vec::new();
    for server in ice {
        for url in &server.urls {
            if !url.starts_with("turn:") && !url.starts_with("turns:") {
                continue;
            }
            let Some((host, port)) = parse_turn_url(url) else {
                if why == NoServer::NoneListed {
                    why = NoServer::Unsupported;
                }
                continue;
            };
            let (Some(username), Some(credential)) = (&server.username, &server.credential) else {
                why = NoServer::NoCredentials;
                continue;
            };
            let Some(addr) = (host.as_str(), port)
                .to_socket_addrs()
                .ok()
                .and_then(|mut a| a.next())
            else {
                why = NoServer::Unresolved;
                continue;
            };
            out.push(TurnServer {
                addr,
                username: Zeroizing::new(username.clone()),
                credential: Zeroizing::new(credential.clone()),
            });
        }
    }
    if out.is_empty() { Err(why) } else { Ok(out) }
}

/// The local address the kernel would send to `to` from, found without sending anything.
pub(crate) fn route_ip(to: SocketAddr) -> Option<IpAddr> {
    let any: SocketAddr = if to.is_ipv4() {
        (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let probe = UdpSocket::bind(any).ok()?;
    probe.connect(to).ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

/// The only way out of the stay's socket. Without a direct path, every datagram goes to the
/// TURN server or nowhere.
pub(crate) struct Wire<'a> {
    pub(crate) socket: &'a UdpSocket,
    /// Whether datagrams may go anywhere but the TURN server.
    pub(crate) direct: bool,
    pub(crate) turn: Option<SocketAddr>,
}

impl Wire<'_> {
    /// Sends `data` to `to` if the stay's paths allow it; returns whether it was sent.
    pub(crate) fn send(&self, to: SocketAddr, data: &[u8]) -> bool {
        if !self.direct && Some(to) != self.turn {
            return false;
        }
        self.socket.send_to(data, to).is_ok()
    }
}

/// What the relay says after it was driven.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RelayNews {
    /// The allocation is up at this relayed address.
    Allocated(SocketAddr),
    /// The server refused or never answered: no allocation.
    Failed,
    /// A permission for a peer's address was refused.
    PermissionRefused,
}

/// One TURN allocation.
pub(crate) struct Relay {
    client: TurnClientUdp,
    /// str0m's clock and the TURN client's meet here.
    base: Instant,
    relayed: Option<SocketAddr>,
    closed: bool,
    wake: Option<Instant>,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relay")
            .field("allocated", &self.relayed.is_some())
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl Relay {
    /// Starts allocating on `server` from `local` (the stay's socket).
    pub(crate) fn allocate(local: SocketAddr, server: &TurnServer, base: Instant) -> Self {
        let creds = TurnCredentials::new(&server.username, &server.credential);
        let client = TurnClientUdp::allocate(local, server.addr, TurnConfig::new(creds));
        Self {
            client,
            base,
            relayed: None,
            closed: false,
            wake: None,
        }
    }

    fn at(&self, t: Instant) -> TurnInstant {
        let nanos = t.saturating_duration_since(self.base).as_nanos();
        TurnInstant::from_nanos(i64::try_from(nanos).unwrap_or(i64::MAX))
    }

    fn back(&self, t: TurnInstant) -> Instant {
        let nanos = u64::try_from(t.as_nanos()).unwrap_or(0);
        self.base + Duration::from_nanos(nanos)
    }

    /// The relayed address, once allocated.
    pub(crate) const fn relayed(&self) -> Option<SocketAddr> {
        self.relayed
    }

    /// When the relay next wants to be driven.
    pub(crate) const fn wake(&self) -> Option<Instant> {
        self.wake
    }

    /// Runs timers, sends what is due through `wire`, and reports what happened.
    pub(crate) fn drive(&mut self, wire: &Wire<'_>, t: Instant) -> Vec<RelayNews> {
        let now = self.at(t);
        let mut news = Vec::new();
        if self.closed {
            return news;
        }
        match self.client.poll(now) {
            TurnPollRet::WaitUntil(w) => self.wake = Some(self.back(w)),
            TurnPollRet::Closed => {
                self.closed = true;
                self.wake = None;
                news.push(RelayNews::Failed);
            }
            TurnPollRet::AllocateTcpSocket { .. } | TurnPollRet::TcpClose { .. } => {}
        }
        while let Some(tx) = self.client.poll_transmit(now) {
            wire.send(tx.to, tx.data.as_ref());
        }
        // Sending may have moved the next timer.
        if let TurnPollRet::WaitUntil(w) = self.client.poll(now) {
            self.wake = Some(self.back(w));
        }
        while let Some(e) = self.client.poll_event() {
            match e {
                TurnEvent::AllocationCreated(TransportType::Udp, addr)
                    if self.relayed.is_none() =>
                {
                    self.relayed = Some(addr);
                    news.push(RelayNews::Allocated(addr));
                }
                TurnEvent::AllocationCreateFailed(_) if self.relayed.is_none() => {
                    news.push(RelayNews::Failed);
                }
                TurnEvent::PermissionCreateFailed(..) => news.push(RelayNews::PermissionRefused),
                _ => {}
            }
        }
        news
    }

    /// Asks the server to let `ip` reach the allocation (idempotent).
    pub(crate) fn permit(&mut self, ip: IpAddr, t: Instant) {
        if self.relayed.is_none() || self.client.have_permission(TransportType::Udp, ip) {
            return;
        }
        let now = self.at(t);
        let _ = self.client.create_permission(TransportType::Udp, ip, now);
    }

    /// Sends `data` to a peer through the relay. A datagram for a peer without a permission
    /// yet is dropped and the permission requested; ICE retries.
    pub(crate) fn send(&mut self, wire: &Wire<'_>, to: SocketAddr, data: &[u8], t: Instant) {
        let now = self.at(t);
        match self.client.send_to(TransportType::Udp, to, data, now) {
            Ok(Some(tx)) => {
                let tx = tx.build();
                wire.send(tx.to, &tx.data);
            }
            Ok(None) => {}
            Err(SendError::NoPermission) => self.permit(to.ip(), t),
            Err(_) => {}
        }
    }

    /// A datagram from the TURN server: the peers' datagrams it carried, as (peer, bytes).
    pub(crate) fn recv(
        &mut self,
        from: SocketAddr,
        local: SocketAddr,
        data: &[u8],
        t: Instant,
    ) -> Vec<(SocketAddr, Vec<u8>)> {
        let now = self.at(t);
        let mut out = Vec::new();
        let tx = turn_client_proto::api::Transmit::new(data, TransportType::Udp, from, local);
        if let TurnRecvRet::PeerData(d) = self.client.recv(tx, now) {
            out.push((d.peer, d.data().to_vec()));
        }
        while let Some(d) = self.client.poll_recv(now) {
            out.push((d.peer, d.data().to_vec()));
        }
        out
    }

    /// Releases the allocation (a refresh with lifetime 0), best effort.
    pub(crate) fn release(&mut self, wire: &Wire<'_>, t: Instant) {
        if self.closed {
            return;
        }
        let now = self.at(t);
        if self.client.delete(now).is_ok() {
            while let Some(tx) = self.client.poll_transmit(now) {
                wire.send(tx.to, tx.data.as_ref());
            }
        }
        self.closed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ice(urls: &[&str], creds: bool) -> IceServer {
        IceServer {
            urls: urls.iter().map(|u| (*u).to_owned()).collect(),
            username: creds.then(|| "user".to_owned()),
            credential: creds.then(|| "pass".to_owned()),
        }
    }

    #[test]
    fn turn_urls_over_udp_are_parsed_and_tls_or_tcp_ones_are_not() {
        assert_eq!(
            parse_turn_url("turn:127.0.0.1"),
            Some(("127.0.0.1".into(), 3478))
        );
        assert_eq!(
            parse_turn_url("turn:turn.example.net:3479?transport=udp"),
            Some(("turn.example.net".into(), 3479))
        );
        assert_eq!(
            parse_turn_url("turn:[::1]:5000"),
            Some(("::1".into(), 5000))
        );
        assert_eq!(parse_turn_url("turn:[::1]"), Some(("::1".into(), 3478)));
        assert_eq!(parse_turn_url("turn:turn.example.net?transport=tcp"), None);
        assert_eq!(parse_turn_url("turns:turn.example.net:5349"), None);
        assert_eq!(parse_turn_url("turn:"), None);
        assert_eq!(parse_turn_url("turn:host:notaport"), None);
        assert_eq!(parse_turn_url("turn:[::1]x"), None);
    }

    #[test]
    fn servers_need_udp_and_credentials_and_say_why_not_without_naming_them() {
        let one = servers(&[ice(&["stun:127.0.0.1:3478", "turn:127.0.0.1:3478"], true)]).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].addr, "127.0.0.1:3478".parse().unwrap());
        assert!(!format!("{:?}", one[0]).contains("pass"));
        assert_eq!(servers(&[]).unwrap_err(), NoServer::NoneListed);
        assert_eq!(
            servers(&[ice(&["stun:127.0.0.1"], true)]).unwrap_err(),
            NoServer::NoneListed
        );
        assert_eq!(
            servers(&[ice(
                &["turns:127.0.0.1:5349", "turn:127.0.0.1?transport=tcp"],
                true
            )])
            .unwrap_err(),
            NoServer::Unsupported
        );
        assert_eq!(
            servers(&[ice(&["turn:127.0.0.1"], false)]).unwrap_err(),
            NoServer::NoCredentials
        );
        for why in [
            NoServer::NoneListed,
            NoServer::Unsupported,
            NoServer::NoCredentials,
            NoServer::Unresolved,
        ] {
            assert!(!why.text().contains("127.0.0.1") && !why.text().contains("pass"));
        }
    }

    #[test]
    fn without_a_direct_path_the_wire_only_reaches_the_turn_server() {
        let lo = |s: &UdpSocket| s.local_addr().unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let turn = UdpSocket::bind("127.0.0.1:0").unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        for s in [&turn, &peer] {
            s.set_read_timeout(Some(Duration::from_millis(200)))
                .unwrap();
        }
        let wire = Wire {
            socket: &socket,
            direct: false,
            turn: Some(lo(&turn)),
        };
        assert!(!wire.send(lo(&peer), b"to a peer"));
        assert!(wire.send(lo(&turn), b"to the relay"));
        let mut buf = [0u8; 64];
        assert_eq!(turn.recv(&mut buf).unwrap(), 12);
        assert!(peer.recv(&mut buf).is_err(), "nothing reached the peer");
        let none = Wire {
            socket: &socket,
            direct: false,
            turn: None,
        };
        assert!(!none.send(lo(&turn), b"no relay yet"));
        let direct = Wire {
            socket: &socket,
            direct: true,
            turn: Some(lo(&turn)),
        };
        assert!(direct.send(lo(&peer), b"accepted"));
        assert_eq!(peer.recv(&mut buf).unwrap(), 8);
    }
}
