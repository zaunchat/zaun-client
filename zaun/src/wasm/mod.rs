//! zaun-client in a browser tab, Node.js or Bun: [`ZaunClient`] (`Client` in JS), over the
//! SimpleX runtime built into the same module and driven by its timers. Voice needs a
//! browser's WebRTC (`voice.rs`).

mod client;
mod convert;
mod presence;
mod reader;
mod reader_open;
mod shared;
mod timer;
mod typing;
mod voice;

pub use client::ZaunClient;
pub use reader::RawAttachmentReader;
