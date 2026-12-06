//! One turn of the engine loop: its store writes commit together, then the commands it made go out together.

use super::agent_port::AgentPort;
use super::machine::Engine;

/// How many more requests and network events a turn takes, beyond the one it woke for, while
/// they are waiting: one commit for many messages, and a bound on how long the turn's first
/// command waits for the others.
pub const TURN_MORE: usize = 16;

impl<A: AgentPort> Engine<A> {
    /// Holds the turn's commands and opens its store group.
    pub fn begin_turn(&mut self) {
        self.agent.cork();
        if let Err(e) = self.store.begin_group() {
            // Each write then commits on its own, as it would without groups.
            self.log.line(format_args!("store group not opened: {e}"));
        }
    }

    /// Commits the turn's writes, then sends its commands, so no command leaves before the
    /// state it moved on (a ratchet step, a queued message) is stored. False when the commit
    /// failed: what the turn changed in memory is then ahead of the store, so its commands
    /// are dropped and the engine must stop; a restart goes on from the store.
    #[must_use]
    pub fn end_turn(&mut self) -> bool {
        match self.store.end_group() {
            Ok(()) => {
                self.agent.flush();
                true
            }
            Err(e) => {
                self.log
                    .line(format_args!("store commit failed, stopping: {e}"));
                self.agent.discard();
                false
            }
        }
    }
}
