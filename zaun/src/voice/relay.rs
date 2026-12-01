//! TURN (RFC 8656) for a stay: one UDP allocation, shared by every media connection, so peers
//! only ever see the relay's address. The stay talks to the server over its UDP socket
//! (`turn:`), or over a TCP connection of its own (`turn:…?transport=tcp`, and `turns:` with
//! TLS, RFC 6062 framing).
//!
//! The TURN client is sans-IO (`turn-client-proto`), driven from the media thread like str0m.
//! TLS is rustls over that TCP connection: TLS 1.3 with the hybrid X25519MLKEM768 key
//! exchange only (a relay without it is refused), and the server's certificate checked
//! against the Mozilla roots and any the application added.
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

use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use turn_client_proto::api::{
    SendError, TurnClientApi, TurnConfig, TurnEvent, TurnPollRet, TurnRecvRet,
};
use turn_client_proto::stun::Instant as TurnInstant;
use turn_client_proto::tcp::TurnClientTcp;
use turn_client_proto::types::{TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;
use zaun_community_protocol::command::object::IceServer;
use zeroize::Zeroizing;

/// The TURN port when a URL names none (RFC 8656 §3.1).
const TURN_PORT: u16 = 3478;
/// The `turns:` port when a URL names none.
const TURNS_PORT: u16 = 5349;
/// How long connecting to a TURN server over TCP may take.
const CONNECT_WITHIN: Duration = Duration::from_secs(3);
/// How long a write to the TURN server's TCP connection may block; past it the relay is lost.
const WRITE_WITHIN: Duration = Duration::from_secs(2);
/// The ALPN of TURN over TLS (RFC 7443).
const ALPN: &[u8] = b"stun.turn";

/// How the stay reaches a TURN server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Leg {
    /// `turn:` over the stay's UDP socket.
    Udp,
    /// `turn:…?transport=tcp`: its own TCP connection.
    Tcp,
    /// `turns:`: TLS over its own TCP connection, to this name.
    Tls(ServerName<'static>),
}

/// A TURN server this client can use, with credentials.
pub(crate) struct TurnServer {
    pub(crate) addr: SocketAddr,
    pub(crate) leg: Leg,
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
    /// Only servers over DTLS (`turns:…?transport=udp`), which this client does not speak.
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
                "the host's TURN relays all use DTLS, which this client does not speak (it speaks \
                 turn: over UDP or TCP, and turns: over TLS)"
            }
            Self::NoCredentials => "the host's TURN relay came without a username and credential",
            Self::Unresolved => "the host's TURN relay could not be resolved",
        }
    }
}

/// What a TURN URL asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Udp,
    Tcp,
    Tls,
}

/// `host`, port and transport of a `turn:` or `turns:` URL; `None` for DTLS or a malformed
/// URL.
fn parse_turn_url(url: &str) -> Option<(String, u16, Kind)> {
    let (rest, tls) = match url.strip_prefix("turns:") {
        Some(rest) => (rest, true),
        None => (url.strip_prefix("turn:")?, false),
    };
    let (hostport, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut kind = if tls { Kind::Tls } else { Kind::Udp };
    for param in query.split('&').filter(|p| !p.is_empty()) {
        match (param.split_once('='), tls) {
            (Some(("transport", "udp")), false) => kind = Kind::Udp,
            (Some(("transport", "tcp")), false) => kind = Kind::Tcp,
            (Some(("transport", "tcp")), true) => {}
            (Some(("transport", _)), _) => return None,
            _ => {}
        }
    }
    let default = if tls { TURNS_PORT } else { TURN_PORT };
    let (host, port) = split_host_port(hostport, default)?;
    Some((host, port, kind))
}

/// `host[:port]`, an IPv6 address in brackets.
fn split_host_port(hostport: &str, default: u16) -> Option<(String, u16)> {
    if let Some(v6) = hostport.strip_prefix('[') {
        let (ip, after) = v6.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => default,
            None => return None,
        };
        return Some((ip.to_owned(), port));
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (hostport, default),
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
            let Some((host, port, kind)) = parse_turn_url(url) else {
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
            let leg = match kind {
                Kind::Udp => Leg::Udp,
                Kind::Tcp => Leg::Tcp,
                Kind::Tls => match ServerName::try_from(host.clone()) {
                    Ok(name) => Leg::Tls(name),
                    Err(_) => {
                        why = NoServer::Unresolved;
                        continue;
                    }
                },
            };
            out.push(TurnServer {
                addr,
                leg,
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

/// The TLS configuration for `turns:` relays: TLS 1.3, X25519MLKEM768 only, the Mozilla
/// roots and `extra` (DER certificates the application trusts).
///
/// # Errors
/// An `extra` certificate that does not parse, as text naming nothing in it.
pub(crate) fn tls_config(extra: &[Vec<u8>]) -> Result<Arc<ClientConfig>, String> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    for der in extra {
        roots
            .add(CertificateDer::from(der.clone()))
            .map_err(|_| "a TURN certificate authority the application gave did not parse")?;
    }
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("TLS: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok(Arc::new(config))
}

/// Why a TCP or TLS connection to a TURN server failed; names no address or secret.
fn tls_failure(e: &rustls::Error) -> &'static str {
    match e {
        rustls::Error::InvalidCertificate(_) => {
            "the host's TURN relay over TLS gave a certificate that did not verify"
        }
        rustls::Error::AlertReceived(_) | rustls::Error::PeerIncompatible(_) => {
            "the host's TURN relay over TLS refused the handshake (it needs TLS 1.3 with the \
             post-quantum X25519MLKEM768 key exchange)"
        }
        _ => "the TLS connection to the host's TURN relay failed",
    }
}

/// The TCP connection to a TURN server, with TLS over it for `turns:`.
struct TcpLeg {
    turn: TurnClientTcp,
    tls: Option<ClientConnection>,
    stream: TcpStream,
    local: SocketAddr,
    server: SocketAddr,
    /// Why it failed, once it did.
    failed: Option<&'static str>,
}

impl TcpLeg {
    /// Writes what the TURN client has to send.
    fn flush(&mut self, now: TurnInstant) {
        while let Some(tx) = self.turn.poll_transmit(now) {
            self.write(tx.data.as_ref());
        }
        self.pump();
    }

    /// Sends `data` on the connection, through TLS when there is TLS.
    fn write(&mut self, data: &[u8]) {
        if self.failed.is_some() {
            return;
        }
        let written = match self.tls.as_mut() {
            Some(tls) => tls.writer().write_all(data),
            None => self.stream.write_all(data),
        };
        if written.is_err() {
            self.failed = Some("the connection to the host's TURN relay broke");
        }
        self.pump();
    }

    /// Writes the TLS records due (the handshake, and data once it is done).
    fn pump(&mut self) {
        let Some(tls) = self.tls.as_mut() else {
            return;
        };
        while self.failed.is_none() && tls.wants_write() {
            if tls.write_tls(&mut self.stream).is_err() {
                self.failed = Some("the connection to the host's TURN relay broke");
            }
        }
    }

    /// The bytes that arrived on the connection, decrypted when there is TLS.
    fn read(&mut self, data: &[u8]) -> Vec<u8> {
        let Some(tls) = self.tls.as_mut() else {
            return data.to_vec();
        };
        let mut plain = Vec::new();
        let mut rest = data;
        while self.failed.is_none() && !rest.is_empty() {
            match tls.read_tls(&mut rest) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    self.failed = Some("the TLS connection to the host's TURN relay failed");
                    break;
                }
            }
            if let Err(e) = tls.process_new_packets() {
                self.failed = Some(tls_failure(&e));
                break;
            }
            let mut buf = [0u8; 4096];
            loop {
                match tls.reader().read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => plain.extend_from_slice(&buf[..n]),
                    Err(_) => break,
                }
            }
        }
        self.pump();
        plain
    }
}

impl Drop for TcpLeg {
    fn drop(&mut self) {
        // The reader thread holds a clone; this ends its read.
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

enum Client {
    Udp(Box<TurnClientUdp>),
    Tcp(Box<TcpLeg>),
}

impl Client {
    fn poll(&mut self, now: TurnInstant) -> TurnPollRet {
        match self {
            Self::Udp(c) => c.poll(now),
            Self::Tcp(l) => l.turn.poll(now),
        }
    }

    fn poll_event(&mut self) -> Option<TurnEvent> {
        match self {
            Self::Udp(c) => c.poll_event(),
            Self::Tcp(l) => l.turn.poll_event(),
        }
    }

    fn have_permission(&self, ip: IpAddr) -> bool {
        match self {
            Self::Udp(c) => c.have_permission(TransportType::Udp, ip),
            Self::Tcp(l) => l.turn.have_permission(TransportType::Udp, ip),
        }
    }

    fn create_permission(&mut self, ip: IpAddr, now: TurnInstant) {
        match self {
            Self::Udp(c) => {
                let _ = c.create_permission(TransportType::Udp, ip, now);
            }
            Self::Tcp(l) => {
                let _ = l.turn.create_permission(TransportType::Udp, ip, now);
                l.flush(now);
            }
        }
    }
}

/// One TURN allocation.
pub(crate) struct Relay {
    client: Client,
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
    /// Starts allocating on `server`: from the stay's UDP socket (`local`), or over a new TCP
    /// connection, whose clone for reading comes back too. `tls` is needed for `turns:`.
    ///
    /// # Errors
    /// The TCP connection could not be made, or `turns:` without a TLS configuration; the
    /// text names no address.
    pub(crate) fn allocate(
        local: SocketAddr,
        server: &TurnServer,
        base: Instant,
        tls: Option<&Arc<ClientConfig>>,
    ) -> Result<(Self, Option<TcpStream>), &'static str> {
        let creds = TurnCredentials::new(&server.username, &server.credential);
        let config = TurnConfig::new(creds);
        let relay = |client| Self {
            client,
            base,
            relayed: None,
            closed: false,
            wake: None,
        };
        let name = match &server.leg {
            Leg::Udp => {
                let client = TurnClientUdp::allocate(local, server.addr, config);
                return Ok((relay(Client::Udp(Box::new(client))), None));
            }
            Leg::Tcp => None,
            Leg::Tls(name) => Some(name.clone()),
        };
        let unreachable = "the host's TURN relay could not be reached over TCP";
        let stream =
            TcpStream::connect_timeout(&server.addr, CONNECT_WITHIN).map_err(|_| unreachable)?;
        let _ = stream.set_nodelay(true);
        stream
            .set_write_timeout(Some(WRITE_WITHIN))
            .map_err(|_| unreachable)?;
        let reader = stream.try_clone().map_err(|_| unreachable)?;
        let tcp_local = stream.local_addr().map_err(|_| unreachable)?;
        let tls = match name {
            None => None,
            Some(name) => {
                let config = tls.ok_or("no TLS configuration for the host's TURN relay")?;
                Some(
                    ClientConnection::new(Arc::clone(config), name)
                        .map_err(|_| "the TLS connection to the host's TURN relay failed")?,
                )
            }
        };
        let mut leg = TcpLeg {
            turn: TurnClientTcp::allocate(tcp_local, server.addr, config),
            tls,
            stream,
            local: tcp_local,
            server: server.addr,
            failed: None,
        };
        leg.pump();
        Ok((relay(Client::Tcp(Box::new(leg))), Some(reader)))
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

    /// Why its TCP or TLS connection failed, if it did.
    pub(crate) fn failure(&self) -> Option<&'static str> {
        match &self.client {
            Client::Udp(_) => None,
            Client::Tcp(l) => l.failed,
        }
    }

    /// Runs timers, sends what is due (through `wire`, or on its TCP connection), and reports
    /// what happened.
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
        match &mut self.client {
            Client::Udp(c) => {
                while let Some(tx) = c.poll_transmit(now) {
                    wire.send(tx.to, tx.data.as_ref());
                }
            }
            Client::Tcp(l) => l.flush(now),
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
        if self.failure().is_some() && !self.closed {
            self.closed = true;
            self.wake = None;
            news.push(RelayNews::Failed);
        }
        news
    }

    /// Asks the server to let `ip` reach the allocation (idempotent).
    pub(crate) fn permit(&mut self, ip: IpAddr, t: Instant) {
        if self.relayed.is_none() || self.client.have_permission(ip) {
            return;
        }
        let now = self.at(t);
        self.client.create_permission(ip, now);
    }

    /// Sends `data` to a peer through the relay. A datagram for a peer without a permission
    /// yet is dropped and the permission requested; ICE retries.
    pub(crate) fn send(&mut self, wire: &Wire<'_>, to: SocketAddr, data: &[u8], t: Instant) {
        let now = self.at(t);
        let sent = match &mut self.client {
            Client::Udp(c) => c.send_to(TransportType::Udp, to, data, now).map(|tx| {
                if let Some(tx) = tx {
                    let tx = tx.build();
                    wire.send(tx.to, &tx.data);
                }
            }),
            Client::Tcp(l) => l.turn.send_to(TransportType::Udp, to, data, now).map(|tx| {
                if let Some(tx) = tx {
                    let tx = tx.build();
                    l.write(&tx.data);
                }
            }),
        };
        if let Err(SendError::NoPermission) = sent {
            self.permit(to.ip(), t);
        }
    }

    /// A datagram from the TURN server over UDP: the peers' datagrams it carried, as
    /// (peer, bytes).
    pub(crate) fn recv(
        &mut self,
        from: SocketAddr,
        local: SocketAddr,
        data: &[u8],
        t: Instant,
    ) -> Vec<(SocketAddr, Vec<u8>)> {
        let now = self.at(t);
        let mut out = Vec::new();
        let Client::Udp(client) = &mut self.client else {
            return out;
        };
        let tx = turn_client_proto::api::Transmit::new(data, TransportType::Udp, from, local);
        if let TurnRecvRet::PeerData(d) = client.recv(tx, now) {
            out.push((d.peer, d.data().to_vec()));
        }
        while let Some(d) = client.poll_recv(now) {
            out.push((d.peer, d.data().to_vec()));
        }
        out
    }

    /// Bytes from the TURN server's TCP connection: the peers' datagrams they carried.
    pub(crate) fn recv_tcp(&mut self, data: &[u8], t: Instant) -> Vec<(SocketAddr, Vec<u8>)> {
        let now = self.at(t);
        let mut out = Vec::new();
        let Client::Tcp(leg) = &mut self.client else {
            return out;
        };
        let plain = leg.read(data);
        if !plain.is_empty() {
            let tx = turn_client_proto::api::Transmit::new(
                plain.as_slice(),
                TransportType::Tcp,
                leg.server,
                leg.local,
            );
            if let TurnRecvRet::PeerData(d) = leg.turn.recv(tx, now) {
                out.push((d.peer, d.data().to_vec()));
            }
            while let Some(d) = leg.turn.poll_recv(now) {
                out.push((d.peer, d.data().to_vec()));
            }
        }
        leg.flush(now);
        out
    }

    /// Releases the allocation (a refresh with lifetime 0), best effort.
    pub(crate) fn release(&mut self, wire: &Wire<'_>, t: Instant) {
        if self.closed {
            return;
        }
        let now = self.at(t);
        match &mut self.client {
            Client::Udp(c) => {
                if c.delete(now).is_ok() {
                    while let Some(tx) = c.poll_transmit(now) {
                        wire.send(tx.to, tx.data.as_ref());
                    }
                }
            }
            Client::Tcp(l) => {
                if l.turn.delete(now).is_ok() {
                    l.flush(now);
                }
                if let Some(tls) = l.tls.as_mut() {
                    tls.send_close_notify();
                }
                l.pump();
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
    fn turn_urls_are_parsed_with_their_transport_and_dtls_is_not() {
        let p = |u: &str| parse_turn_url(u);
        assert_eq!(
            p("turn:127.0.0.1"),
            Some(("127.0.0.1".into(), 3478, Kind::Udp))
        );
        assert_eq!(
            p("turn:turn.example.net:3479?transport=udp"),
            Some(("turn.example.net".into(), 3479, Kind::Udp))
        );
        assert_eq!(p("turn:[::1]:5000"), Some(("::1".into(), 5000, Kind::Udp)));
        assert_eq!(p("turn:[::1]"), Some(("::1".into(), 3478, Kind::Udp)));
        assert_eq!(
            p("turn:turn.example.net?transport=tcp"),
            Some(("turn.example.net".into(), 3478, Kind::Tcp))
        );
        assert_eq!(
            p("turns:turn.example.net"),
            Some(("turn.example.net".into(), 5349, Kind::Tls))
        );
        assert_eq!(
            p("turns:turn.example.net:443?transport=tcp"),
            Some(("turn.example.net".into(), 443, Kind::Tls))
        );
        assert_eq!(p("turns:turn.example.net?transport=udp"), None);
        assert_eq!(p("turn:host?transport=sctp"), None);
        assert_eq!(p("turn:"), None);
        assert_eq!(p("turns:"), None);
        assert_eq!(p("turn:host:notaport"), None);
        assert_eq!(p("turn:[::1]x"), None);
    }

    #[test]
    fn servers_need_credentials_and_say_why_not_without_naming_them() {
        let one = servers(&[ice(&["stun:127.0.0.1:3478", "turn:127.0.0.1:3478"], true)]).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].addr, "127.0.0.1:3478".parse().unwrap());
        assert_eq!(one[0].leg, Leg::Udp);
        assert!(!format!("{:?}", one[0]).contains("pass"));
        let legs: Vec<Leg> = servers(&[ice(
            &["turns:127.0.0.1:5349", "turn:127.0.0.1?transport=tcp"],
            true,
        )])
        .unwrap()
        .into_iter()
        .map(|s| s.leg)
        .collect();
        assert_eq!(
            legs,
            vec![
                Leg::Tls(ServerName::try_from("127.0.0.1").unwrap()),
                Leg::Tcp
            ]
        );
        assert_eq!(servers(&[]).unwrap_err(), NoServer::NoneListed);
        assert_eq!(
            servers(&[ice(&["stun:127.0.0.1"], true)]).unwrap_err(),
            NoServer::NoneListed
        );
        assert_eq!(
            servers(&[ice(&["turns:127.0.0.1:5349?transport=udp"], true)]).unwrap_err(),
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
    fn the_tls_configuration_offers_only_the_hybrid_key_exchange() {
        let config = tls_config(&[]).unwrap();
        let groups: Vec<_> = config
            .crypto_provider()
            .kx_groups
            .iter()
            .map(|g| g.name())
            .collect();
        assert_eq!(groups, vec![rustls::NamedGroup::X25519MLKEM768]);
        assert_eq!(config.alpn_protocols, vec![ALPN.to_vec()]);
        assert!(tls_config(&[b"not a certificate".to_vec()]).is_err());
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
