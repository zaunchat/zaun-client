//! The thread that owns every community session: SimpleX events in, frames out, timers, cache.

mod answers;
mod apps;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod away_tests;
mod connect;
#[cfg(test)]
mod connect_tests;
mod contacts;
mod delegated;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod delegated_tests;
mod e2ee;
mod expressions;
mod files;
mod image_files;
mod inbound;
mod moves;
mod outbox;
mod outbox_rate;
mod outbox_send;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod outbox_tests;
mod outbox_user;
mod pins;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod pq_grace_tests;
mod presence;
#[cfg(test)]
mod presence_tests;
mod progress;
mod rate;
mod rate_command;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod rate_outbox_tests;
mod rate_refused;
mod rate_slowmode;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod rate_tests;
mod rate_tick;
mod rate_wait;
mod recover;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod recover_tests;
mod relay;
mod removed;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod removed_tests;
mod repair;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod repair_tests;
mod repair_told;
mod restore;
mod resync;
#[cfg(test)]
mod resync_tests;
mod run;
mod staged;
mod state;
mod typing;
mod unread;
mod viewing;
#[cfg(test)]
mod viewing_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod waiting_tests;
mod welcome_peek;

pub(crate) use outbox::Shared as OutboxView;
pub(crate) use rate::View as RateView;
pub(crate) use relay::relay_name;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) use run::Driver;
pub(crate) use run::Shares;
#[cfg(target_arch = "wasm32")]
pub(crate) use run::TICK;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use run::spawn;
pub(crate) use state::PendingPost;
#[cfg(target_arch = "wasm32")]
pub(crate) use state::UploadProgress;
pub(crate) use state::{Request, SendFn, Shared};
