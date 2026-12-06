//! What can go wrong. Messages never carry invitation secrets, keys or message content.

use zaun_community_protocol::envelope::ErrorBody;

/// A `zaun-client` failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The SimpleX client failed or refused.
    #[error("simplex: {0}")]
    #[cfg(not(target_arch = "wasm32"))]
    Simplex(#[from] simplex_client::Error),
    /// The SimpleX client failed or refused.
    #[error("simplex: {0}")]
    #[cfg(target_arch = "wasm32")]
    Simplex(#[from] crate::sx::SimplexClosed),
    /// The host refused the command with this protocol error.
    #[error("the host refused {kind}: {code}")]
    Refused {
        /// The command.
        kind: &'static str,
        /// The protocol error code.
        code: String,
        /// The whole error body.
        body: Box<ErrorBody>,
    },
    /// The text is not a Zaun invitation link.
    #[error("not a valid Zaun invitation link")]
    BadLink,
    /// The community is not one this client belongs to.
    #[error("unknown community")]
    UnknownCommunity,
    /// The host connection is not post-quantum; the client closed it.
    #[error("the host connection is not post-quantum; refused")]
    NotPostQuantum,
    /// The host's welcome failed verification.
    #[error("the host failed verification: {0}")]
    HostRejected(String),
    /// A command could not be built or sent.
    #[error("{0}")]
    Protocol(String),
    /// No answer in time.
    #[error("timed out waiting for {0}")]
    Timeout(&'static str),
    /// The community's host does not support this (its welcome did not list the capability),
    /// so nothing was sent: a host without `embeds` would drop them silently.
    #[error("the host does not support {0}")]
    Unsupported(&'static str),
    /// A file transfer failed (an attachment upload or download).
    #[error("attachment: {0}")]
    Transfer(&'static str),
    /// A voice session could not start or was refused locally (already in voice, a host
    /// media policy this client does not accept).
    #[error("voice: {0}")]
    Voice(String),
    /// Audio could not be played: a resource that cannot be opened, ffmpeg missing or
    /// refused, an option out of range. Names no path or URL.
    #[error("audio: {0}")]
    Audio(String),
    /// The local store could not be read or written.
    #[error("store: {0}")]
    Store(String),
    /// The client has stopped.
    #[error("the client has stopped")]
    Closed,
}

/// `Result` with [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Turns a refused or undecodable response into an [`Error`].
pub(crate) fn refused(kind: &'static str, e: Option<ErrorBody>) -> Error {
    match e {
        Some(body) => Error::Refused {
            kind,
            code: serde_json::to_value(body.code)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            body: Box::new(body),
        },
        None => Error::Protocol(format!("{kind}: the host's answer did not decode")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use zaun_community_protocol::envelope::{ErrorBody, RateCategory};

    use super::{Error, refused};

    #[test]
    fn every_rate_limit_category_the_host_names_decodes() {
        for (name, want) in [
            ("hello", RateCategory::Hello),
            ("profile", RateCategory::Profile),
            ("interactions", RateCategory::Interactions),
        ] {
            let body: ErrorBody = serde_json::from_value(serde_json::json!({
                "code": "RATE_LIMITED",
                "message": "slow down",
                "scope": "member",
                "category": name,
                "retry_after_ms": 1000,
            }))
            .unwrap();
            let Error::Refused { code, body, .. } = refused("session.hello", Some(body)) else {
                panic!("not refused");
            };
            assert_eq!(code, "RATE_LIMITED");
            assert_eq!(body.extras.category, Some(want));
        }
    }
}
