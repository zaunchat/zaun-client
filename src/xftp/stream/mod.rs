//! Reading a file's content at any offset while it downloads, each chunk checked before use, the whole-file checks kept for the end (Agent.hs receive workers and Crypto.hs `decryptChunks`, taken apart).

mod cache;
mod fetch;
mod layout;
mod machine;
mod pick;
mod promise;
mod read;
mod verdict;

pub use machine::{Failure, MemStream};
pub use verdict::Checked;
