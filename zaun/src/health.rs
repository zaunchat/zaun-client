//! How each community's connection is doing, for the application's "connection details" and
//! for the repairs the driver starts itself (`driver/repair.rs`).

use serde::Serialize;

/// How long a saved community waits for its host's welcome, with relays reachable, before the
/// connection is reported and repaired. The hello is resent meanwhile (after 5 s, 10 s, 20 s…),
/// so a host that is merely slow has answered by then.
pub const WELCOME_WAIT_MS: u64 = 60_000;

/// What is wrong with a community's connection ([`Event::ConnectionProblem`](crate::Event)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectionProblem {
    /// The host's welcome has not come for `waited_ms` while relays were reachable: what this
    /// client sends does not reach the host's session (most often a ratchet that is out of
    /// step, after this browser restored an older copy of its store).
    NoWelcome {
        /// How long it waited.
        waited_ms: u64,
    },
    /// The host's messages fail to decrypt: SimpleX says the connection is out of step.
    Undecryptable,
    /// Post-quantum did not come back on the connection after a re-sync within the wait, so
    /// nothing goes on it.
    NoPostQuantum,
    /// SimpleX refused to send on the connection.
    Refused {
        /// SimpleX's words.
        detail: String,
    },
}

/// One community's connection, as `Client::connection_details` reports it. Times are ms
/// since the epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionDetails {
    /// `"connecting"` (no welcome yet), `"ready"`, `"failed"` (the welcome did not verify) or
    /// `"idle"` (no hello sent: the SimpleX connection is not ready).
    pub state: &'static str,
    /// Since when it waits for the welcome; `None` once it came.
    pub waiting_since: Option<u64>,
    /// The last time the host's frames arrived on this connection.
    pub last_heard: Option<u64>,
    /// The SimpleX connection has post-quantum both ways (nothing goes without it).
    pub post_quantum: bool,
    /// Since when post-quantum is off, if it is.
    pub post_quantum_off_since: Option<u64>,
    /// No SimpleX relay is reachable.
    pub offline: bool,
    /// The last ratchet re-sync state SimpleX reported for it (`"ok"`, `"allowed"`,
    /// `"required"`, `"started"`, `"agreed"`), if any since the start.
    pub ratchet: Option<simplex_client::types::model::SyncStatus>,
    /// Messages from the host that failed to decrypt since the start.
    pub undecryptable: u32,
    /// Repairs since the connection last worked.
    pub repairs: u32,
    /// When the next repair goes by itself, if one is planned.
    pub next_repair: Option<u64>,
    /// The problem reported, until the connection works again.
    pub problem: Option<ConnectionProblem>,
    /// SimpleX's last refusal to send on it, in its words.
    pub last_refusal: Option<String>,
}
