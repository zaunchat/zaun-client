//! One turn of the engine loop: its store writes commit together, then the commands it made go out together.

use super::agent_port::AgentPort;
use super::machine::Engine;

impl<A: AgentPort> Engine<A> {
    /// Holds the turn's commands and opens its store group.
    pub fn begin_turn(&mut self) {
        self.turn_out = self.out_len();
        self.agent.cork();
        if let Err(e) = self.store.begin_group() {
            // Each write then commits on its own, as it would without groups.
            self.log.line(format_args!("store group not opened: {e}"));
        }
    }

    /// Commits the turn's writes, then hands its commands over, so no command leaves before the
    /// state it moved on (a ratchet step, a queued message) is stored; with a log to sync, not
    /// before that state is on disk either (`durable.rs`). False when the commit
    /// failed: what the turn changed in memory is then ahead of the store, so its commands
    /// and the events it put out are dropped, and the engine must stop; a restart goes on
    /// from the store.
    #[must_use]
    pub fn end_turn(&mut self) -> bool {
        match self.store.end_group() {
            Ok(()) => {
                #[cfg(feature = "native")]
                self.after_commit();
                #[cfg(not(feature = "native"))]
                self.agent.flush();
                true
            }
            Err(e) => {
                self.log
                    .line(format_args!("store commit failed, stopping: {e}"));
                self.agent.discard();
                self.drop_out_after(self.turn_out);
                false
            }
        }
    }
}
