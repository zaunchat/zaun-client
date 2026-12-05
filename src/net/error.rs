//! Connection failures before TLS starts.
use std::io;

use thiserror::Error;

/// The texts name no host or port: they reach logs and errors that others may read. The
/// fields keep them for the code that needs them.
#[derive(Debug, Error)]
pub enum NetError {
    #[error("the server is a .onion host; Tor is not supported yet")]
    OnionUnsupported(String),
    #[error("cannot resolve the server's host: {source}")]
    Resolve { host: String, source: io::Error },
    #[error("connecting to the server timed out")]
    TimedOut { host: String, port: u16 },
    #[error("cannot connect to the server: {source}")]
    Connect {
        host: String,
        port: u16,
        source: io::Error,
    },
}
