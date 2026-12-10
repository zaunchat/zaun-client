//! The client's side of the host's rate limits: holds from refusals, pacing under advertised
//! budgets, and the queue that sends what waited, user actions first.

pub(crate) mod budget;
pub(crate) mod holds;
pub(crate) mod kind;
pub(crate) mod pacer;
pub(crate) mod queue;
pub(crate) mod spread;
#[cfg(test)]
mod tests;
