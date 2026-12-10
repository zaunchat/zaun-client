//! XFTP transfers in memory over dialled pipes, for a client without threads: the browser's tunnel, or TCP on Node.js and Bun.

mod drive;
mod io;
mod job;
mod link;
mod links;
mod pace;
mod pool;
mod work;

pub use pool::FileRunner;

#[cfg(test)]
#[cfg(feature = "native")]
mod late_tests;
#[cfg(test)]
#[cfg(feature = "native")]
mod progress_tests;
#[cfg(test)]
#[cfg(feature = "native")]
mod reuse_tests;
#[cfg(test)]
#[cfg(feature = "native")]
mod stream_tests;
#[cfg(test)]
#[cfg(feature = "native")]
mod tests;
