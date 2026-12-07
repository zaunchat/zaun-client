//! The agent's stored records and their place in the store (Agent/Store.hs, AGPL-3.0-only).
mod conn;
mod conn_codec;
mod keys;
mod pending;
mod queues;
mod received;
mod request;
mod send_body;
mod status;

pub use conn::{Chain, ConnRecord, LinkCreds, NewLink};
mod ratchet_rows;
pub use keys::{
    Batch, NS, RECEIPT_WINDOW, conn_ids, conn_key, conn_prefixes, deleting_key, invitation_key,
    load, pending_ids, ratchet_key, rcv_hashes_key, send_key, sent_key, unacked_key,
};
pub use pending::{PendingSend, SendKind};
pub use queues::{RcvQueue, SndQueue};
pub use ratchet_rows::{load_ratchet, ratchet_kem_key};
pub use received::{SentMsg, Unacked};
pub use request::{ContactRequest, StoredInvitation};
pub use send_body::{Deferred, SendBody};
pub use status::ConnStatus;
