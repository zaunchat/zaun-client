//! What an SMP client call can fail with (Protocol.hs `ErrorType`/`BrokerErrorType`, Transport.hs `TransportError`).
use crate::crypto::CryptoError;
use crate::encoding::{DecodeError, EncodeError};
use crate::tls::TlsError;

use super::proxy::ProxyClientError;
use super::server_error::ErrorType;

/// The handshake step that failed (Transport.hs `HandshakeError`, `TransportError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HandshakeError {
    #[error("no common SMP version")]
    Version,
    #[error("session id differs from the TLS channel binding")]
    Session,
    #[error("server identity does not match the address")]
    Identity,
    #[error("server certificate or key signature is invalid")]
    BadAuth,
    #[error("malformed handshake")]
    Parse,
    #[error("bad block")]
    Block,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SmpError {
    #[error("encoding: {0}")]
    Encode(#[from] EncodeError),
    #[error("decoding: {0}")]
    Decode(#[from] DecodeError),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
    #[error("io: {0}")]
    Io(String),
    #[error("handshake: {0}")]
    Handshake(#[from] HandshakeError),
    #[error("server answered ERR {0}")]
    Server(ErrorType),
    #[error("command timed out")]
    Timeout,
    #[error("not connected")]
    NotConnected,
    #[error("server stopped answering")]
    Unresponsive,
    #[error("connection closed")]
    Closed,
    #[error("send queue is full")]
    Busy,
    #[error("too many commands waiting for an answer")]
    TooManyPending,
    #[error("unexpected {0}")]
    Unexpected(&'static str),
    #[error("transmission does not fit in a block")]
    LargeMsg,
    #[error("bad server address: {0}")]
    Address(&'static str),
    /// A forwarded command the proxy itself failed (Agent/Protocol.hs `PROXY`); the agent, which
    /// knows both servers, makes it. Its text names neither, as it reaches logs.
    #[error("through a proxy: {err}")]
    Proxy {
        proxy: String,
        relay: String,
        err: ProxyClientError,
    },
}

impl From<std::io::Error> for SmpError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// A TLS failure: the server's own when its chain is not the pinned identity, so other hosts of
/// the address are not tried; the network's otherwise.
pub(crate) fn tls_failure(e: TlsError) -> SmpError {
    match e {
        TlsError::Identity(_) => HandshakeError::Identity.into(),
        e @ (TlsError::Io(_)
        | TlsError::Alert(_)
        | TlsError::Decode(_)
        | TlsError::Protocol(_)
        | TlsError::Illegal(_)
        | TlsError::Unsupported(_)
        | TlsError::BadRecordMac
        | TlsError::RecordOverflow
        | TlsError::BadFinished
        | TlsError::BadCertificateVerify
        | TlsError::EmptyChain
        | TlsError::Alpn
        | TlsError::HelloRetryRequest
        | TlsError::Certificate(_)
        | TlsError::Internal(_)
        | TlsError::Crypto(_)) => SmpError::Io(e.to_string()),
    }
}
