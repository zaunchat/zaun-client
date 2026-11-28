//! A Zaun community client over SimpleX: join, post, moderate and cache communities.
//!
//! [`Client`] runs one SimpleX client and keeps a post-quantum connection per community to the
//! community's host (`zaun-host`). It verifies the host, registers a member key, keeps a local
//! cache of each community (channels, roles, members) up to date from the host's events, and
//! offers typed calls for the common commands next to [`Client::command`] for every other one.
//!
//! ```no_run
//! use zaun_client::{Client, Event};
//!
//! let zaun = Client::builder("./bot").name("Ping bot").key("store passphrase").start()?;
//! let community = zaun.join("zaun://join/…", "Ping bot")?;
//! for event in zaun.events() {
//!     if let Event::Message(m) = event {
//!         if m.content == "!ping" {
//!             zaun.send_message(m.community, m.channel, "pong")?;
//!         }
//!     }
//! }
//! # let _ = community;
//! # Ok::<(), zaun_client::Error>(())
//! ```
//!
//! The host is the authority: the cache and [`Community::permissions`] are a local view that
//! lets an application hide what a member cannot do, and the host still decides.

mod api;
mod budget;
#[cfg(not(target_arch = "wasm32"))]
mod builder;
mod cache;
#[cfg(not(target_arch = "wasm32"))]
mod client;
mod driver;
mod error;
mod event;
pub mod files;
mod named;
mod perms;
mod pins;
mod store;
mod sx;
#[cfg(not(target_arch = "wasm32"))]
mod voice;
/// Voice needs the native build for now: in WebAssembly the host's voice events still update
/// the cache, and the session-only ones are kept from the application.
#[cfg(target_arch = "wasm32")]
mod voice {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use zaun_community_protocol::event::Event as Catalogue;
    use zaun_community_protocol::ids::CommunityId;

    pub(crate) type Routes = Arc<Mutex<BTreeMap<CommunityId, ()>>>;

    pub(crate) const fn route(_: &Routes, _: CommunityId, event: &Catalogue) -> bool {
        matches!(event, Catalogue::VoiceSignal(_) | Catalogue::VoiceKeys(_))
    }

    pub(crate) const fn end(_: &Routes, _: CommunityId) {}
}
#[cfg(target_arch = "wasm32")]
pub mod wasm;
mod wire;

#[cfg(test)]
mod cache_tests;

pub use api::HandOff;
pub use budget::TEXT_BUDGET;
#[cfg(not(target_arch = "wasm32"))]
pub use builder::ClientBuilder;
pub use cache::Community;
#[cfg(not(target_arch = "wasm32"))]
pub use client::Client;
pub use error::{Error, Result};
pub use event::{Event, Message};
#[cfg(target_arch = "wasm32")]
pub use sx::imp::SimplexClosed;
#[cfg(not(target_arch = "wasm32"))]
pub use voice::{
    AudioPlayer, AudioPlayerEvent, AudioPlayerStatus, AudioResource, FfmpegOptions, VoiceChannel,
    VoiceEvent, VoiceOptions, VoiceSession,
};

/// The Zaun community protocol: ids, commands, events, permission bits and the client session.
pub use zaun_community_protocol as protocol;
