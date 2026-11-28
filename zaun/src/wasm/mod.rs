//! zaun-client in a browser tab, Node.js or Bun: [`ZaunClient`] for JS, over the SimpleX
//! runtime built into the same module and driven by its timers. Voice and attachments need
//! the native build for now.

mod client;
mod convert;
mod shared;
mod timer;

pub use client::ZaunClient;
