//! zaun-client in a browser tab, Node.js or Bun: [`ZaunClient`] (`Client` in JS), over the
//! SimpleX runtime built into the same module and driven by its timers. Voice needs a
//! browser's WebRTC (`voice.rs`).

mod avatar;
mod client;
mod consent;
mod convert;
mod expressions;
mod expressions_fetch;
mod expressions_file;
mod expressions_text;
mod expressions_upload;
mod history;
mod keep;
mod members_lazy;
mod outbox;
mod owner;
mod presence;
mod profile;
mod rate;
mod reader;
mod reader_open;
mod registry;
mod repair;
mod search;
mod shared;
mod timer;
mod typing;
mod upload;
mod upload_options;
mod upload_progress;
mod voice;

pub use client::ZaunClient;
pub use consent::voice_consent_text;
pub use reader::RawAttachmentReader;
pub use registry::{
    registry_inspect_package, registry_key_id, registry_verify_catalog, registry_verify_history,
};
pub use search::parse_search;
