//! One file per request group; `dispatch` is the table.

mod change;
mod codes;
mod connect;
mod data;
mod delete;
mod dispatch;
mod forward;
mod history;
mod invite;
mod kind;
mod live;
mod local;
mod pack;
mod picture;
mod profile;
mod react;
mod read;
mod remove;
mod send;
mod size;
mod tagged;

pub(crate) use change::has_content;
#[cfg(feature = "native")]
pub(crate) use kind::kind_of;
pub(crate) use size::sized;
