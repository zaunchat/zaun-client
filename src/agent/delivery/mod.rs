//! Message delivery: the per-queue layer, queued sends with retries, receiving, acks and receipts (Agent.hs, Agent/Client.hs; simplexmq 7.1.4, AGPL-3.0-only).
mod answer;
mod body;
mod client_msg;
mod conn_version;
mod enqueue;
mod message;
mod outcome;
mod rcv_hashes;
mod receipts;
mod receive;
mod retry;
mod route;
mod seal;
mod worker;

pub use client_msg::{ClientMessage, ClientMsgEnvelope, PrivHeader};
pub(crate) use enqueue::agent_envelope;
pub(crate) use receive::Handled;
pub(crate) use retry::{Retry, RetryMode};
#[cfg(test)]
pub(crate) use seal::open;
pub(crate) use seal::{HeaderKey, Opened, seal, seal_once};
#[cfg(test)]
#[cfg(feature = "native")]
pub(crate) use worker::SEND_WINDOW;
