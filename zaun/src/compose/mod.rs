//! Posts and edits with embeds and files, in the style of discord.js's message options.

mod embed;
mod options;
mod post;

pub use embed::{EmbedBuilder, Picture};
pub use options::{EditMessage, MessageOptions};
