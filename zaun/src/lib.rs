//! A Zaun community client over SimpleX: join, post, moderate and cache communities.
//!
//! [`Client`] runs one SimpleX client and keeps a post-quantum connection per community to the
//! community's host (`zaun-host`). It verifies the host, registers a member key, and keeps a
//! local cache of each community (channels, roles, members) up to date from the host's events.
//! What it reports are objects that act for themselves:
//! [`Community`], [`Channel`], [`Message`], [`Member`], [`Role`], [`Attachment`].
//! [`Client::command`] sends any command the objects do not wrap.
//!
//! ```no_run
//! use zaun_client::{Client, Event};
//!
//! let client = Client::builder("./bot").name("Ping bot").key("store passphrase").start()?;
//! let community = client.join("zaun://join/…", "Ping bot")?;
//! let general = community.channel_by_name("general").expect("a general channel");
//! general.send("hello")?;
//! for event in client.events() {
//!     match event {
//!         Event::MessageCreate(message) if message.content() == "!ping" => {
//!             message.reply("pong")?;
//!         }
//!         Event::MemberAdd(member) => println!("welcome, {member}"),
//!         _ => {}
//!     }
//! }
//! # Ok::<(), zaun_client::Error>(())
//! ```
//!
//! Messages carry rich embeds: build one with [`EmbedBuilder`] and post it
//! with [`MessageOptions`]. Its pictures are files uploaded as the message's attachments, never
//! remote URLs, so no reader's client fetches anything from a third party.
//!
//! Voice channels join with `channel.join()?`, which gives a [`VoiceSession`], and an
//! [`AudioPlayer`] subscribed to it plays files for a music bot.
//!
//! The host is the authority: the cache and [`Member::can`] are a local view that lets an
//! application hide what a member cannot do, and the host still decides.

mod api;
mod around;
#[cfg(not(target_arch = "wasm32"))]
mod attachment;
#[cfg(not(target_arch = "wasm32"))]
mod bots;
mod budget;
#[cfg(not(target_arch = "wasm32"))]
mod builder;
mod cache;
// DM: direct messages with bots.
#[cfg(not(target_arch = "wasm32"))]
mod client;
#[cfg(not(target_arch = "wasm32"))]
mod compose;
pub mod contacts;
mod dm;
mod driver;
// Encrypted channels: the member's MLS groups.
pub mod e2ee;
mod edit;
mod embed;
mod error;
mod event;
#[cfg(not(target_arch = "wasm32"))]
mod events;
pub mod expressions;
pub mod files;
mod health;
pub mod lazy;
pub mod mention;
#[cfg(not(target_arch = "wasm32"))]
mod message_mentions;
// presence: status, activities and their cache (§10.5).
mod limits;
mod named;
#[cfg(not(target_arch = "wasm32"))]
mod objects;
mod outbox;
mod owner;
mod perms;
mod pins;
pub mod presence;
mod rate;
// Bot registries: catalog, history and package checks for apps.
pub mod registry;
pub mod search;
mod store;
mod sx;
mod sync_stats;
mod typing;
pub mod ui;
mod upload;
/// Voice: natively a str0m mesh over UDP; in WebAssembly the same rules (`voice/web.rs`)
/// over the browser's WebRTC, driven from `wasm/voice.rs`.
#[cfg_attr(target_arch = "wasm32", path = "voice/web.rs")]
mod voice;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
mod wire;

#[cfg(test)]
mod around_tests;
#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod cache_voice_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod events_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod perf_tests;
#[cfg(test)]
mod presence_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod registry_tests;
#[cfg(test)]
mod typing_tests;

pub use api::HandOff;
#[cfg(not(target_arch = "wasm32"))]
pub use api::{BANNER_FOCUS_DEFAULT, PinnedMessage, PinsPage};
pub use around::{AROUND_MAX, HistoryWindow};
#[cfg(not(target_arch = "wasm32"))]
pub use bots::{EphemeralReply, Interaction, InteractionFailure, ModalOpen, Response, Suggestions};
pub use budget::TEXT_BUDGET;
#[cfg(not(target_arch = "wasm32"))]
pub use builder::ClientBuilder;
pub use cache::CommunityData;
#[cfg(not(target_arch = "wasm32"))]
pub use client::Client;
#[cfg(not(target_arch = "wasm32"))]
pub use compose::{EditMessage, EmbedBuilder, MessageOptions, Picture};
pub use contacts::{ADDRESS_LABEL, ContactOrigin, LABEL_PREFIX, LINK_LABEL, is_contact};
pub use dm::{DmChannel, DmSettings};
pub use error::{Error, Result};
#[cfg(not(target_arch = "wasm32"))]
pub use events::{Event, Reaction, VoiceLeave, VoiceMute, VoiceState};
pub use health::{ConnectionDetails, ConnectionProblem, WELCOME_WAIT_MS};
#[cfg(not(target_arch = "wasm32"))]
pub use objects::{
    Attachment, Channel, Community, Member, Message, PartialMessage, PendingMessage, Role,
};
pub use outbox::{OutboxEntry, OutboxState};
pub use owner::RecoveryStatus;
pub use presence::Presence;
pub use rate::{RateHold, RateReason};
/// The relay connections' timings for [`ClientBuilder::relay_timings`] (a slow link).
#[cfg(not(target_arch = "wasm32"))]
pub use simplex_client::RelayTimings;
#[cfg(target_arch = "wasm32")]
pub use sx::imp::SimplexClosed;
pub use sync_stats::SyncStats;
pub use typing::{TYPING_SHOWN_MS, TypingNow, TypingSeen};
pub use upload::UploadOptions;
pub use voice::consent::{consent_text, consented};
pub use voice::video::VideoKind;
#[cfg(not(target_arch = "wasm32"))]
pub use voice::{
    AudioPlayer, AudioPlayerEvent, AudioPlayerStatus, AudioResource, FfmpegOptions, VoiceEvent,
    VoiceOptions, VoiceSession,
};

/// The Zaun community protocol: ids, commands, events, permission bits and the client session.
pub use zaun_community_protocol as protocol;
/// The SimpleX client underneath ([`Client::simplex`]), for its types: a contact's chat
/// (`ChatRef::Direct`), `Persona`, messages.
pub use simplex_client;
/// A message's rich embed as the protocol has it ([`Message::embeds`]); build one to send with
/// [`EmbedBuilder`].
pub use zaun_community_protocol::command::object::{
    Availability, Embed, EmbedAuthor, EmbedField, EmbedFooter, MediaHints,
};
