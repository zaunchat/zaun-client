//! A turn's commands go out once its commit is on disk: a thread syncs the store's write-ahead log, as many turns per sync as committed meanwhile, while the engine goes on, so no SEND or ACK leaves before the ratchet and queue state it used would survive a power loss.

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::agent_port::AgentPort;
use super::machine::Engine;

/// A turn and the store revision a sync covers.
pub type Covered = (u64, u64);

/// What the sync thread says: what it covered, or why it failed.
pub type Synced = Result<Covered, String>;

/// Turns whose commands may wait for a sync; past this the loop takes no more work until one
/// ends, so what waits stays bounded.
pub const MAX_WAITING: u64 = 256;

/// How long closing waits for the last sync, so what it covers still goes out.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

pub struct Durable {
    ask: Sender<Covered>,
    done: Receiver<Synced>,
    /// The last turn numbered.
    turn: u64,
    /// The store revision the last finished sync covered.
    synced: u64,
    /// The newest turn whose commands went out.
    released: u64,
}

impl Durable {
    /// Syncs the SQLite log at `path` (`fdatasync`). SQLite keeps that file while the store is
    /// open, and a sync of it makes every commit written to it so far durable.
    pub fn for_log(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        Self::with(move || file.sync_data())
    }

    /// Syncs with `sync`; tests give one that waits or fails.
    pub fn with(mut sync: impl FnMut() -> io::Result<()> + Send + 'static) -> io::Result<Self> {
        let (ask, asked) = unbounded::<Covered>();
        let (tell, done) = unbounded();
        std::thread::Builder::new()
            .name("store-sync".into())
            .spawn(move || {
                while let Ok(mut want) = asked.recv() {
                    // One sync covers every commit made before it starts.
                    while let Ok(later) = asked.try_recv() {
                        want = later;
                    }
                    let r = sync().map(|()| want).map_err(|e| e.to_string());
                    // Never tried again: a later sync can succeed after the pages were lost.
                    let failed = r.is_err();
                    if tell.send(r).is_err() || failed {
                        return;
                    }
                }
            })?;
        Ok(Self {
            ask,
            done,
            turn: 0,
            synced: 0,
            released: 0,
        })
    }

    /// Numbers the turn just committed at store `revision`; true when it wrote nothing a sync
    /// has not covered, so its commands can go now.
    fn committed(&mut self, revision: u64) -> (u64, bool) {
        self.turn += 1;
        if revision == self.synced {
            self.released = self.turn;
            return (self.turn, true);
        }
        // A thread that is gone has said so on `done`, which stops the engine.
        let _ = self.ask.send((self.turn, revision));
        (self.turn, false)
    }
}

impl<A: AgentPort> Engine<A> {
    /// Hands the commands of the turn just committed to the agent: at once without a log to
    /// sync, else once a sync covers the commit.
    pub(super) fn after_commit(&mut self) {
        let revision = self.store.revision();
        let Some(d) = self.durable.as_mut() else {
            return self.agent.flush();
        };
        let (turn, now) = d.committed(revision);
        self.agent.seal(turn);
        if now {
            self.agent.release(turn);
        }
    }

    /// Where the sync thread answers; none without a log to sync.
    #[must_use]
    pub fn synced_events(&self) -> Option<Receiver<Synced>> {
        self.durable.as_ref().map(|d| d.done.clone())
    }

    /// Turns whose commands wait for a sync.
    #[must_use]
    pub fn waiting_for_sync(&self) -> u64 {
        self.durable.as_ref().map_or(0, |d| d.turn - d.released)
    }

    /// Sends what the sync covered. False when it failed: what waits is dropped, and the
    /// engine must stop; a restart goes on from the store, whose commands go again.
    #[must_use]
    pub fn on_synced(&mut self, synced: Synced) -> bool {
        let Some(d) = self.durable.as_mut() else {
            return true;
        };
        match synced {
            Ok((turn, revision)) => {
                // A turn released at once may be newer than what this sync was asked for.
                d.synced = d.synced.max(revision);
                d.released = d.released.max(turn);
                self.agent.release(turn);
                true
            }
            Err(e) => {
                self.log
                    .line(format_args!("store sync failed, stopping: {e}"));
                self.agent.discard();
                false
            }
        }
    }

    /// Before closing: waits for the sync in flight, so the commands it covers still go.
    pub fn settle_sync(&mut self) {
        while self.waiting_for_sync() > 0 {
            let Some(done) = self.synced_events() else {
                return;
            };
            let Ok(synced) = done.recv_timeout(CLOSE_WAIT) else {
                return;
            };
            if !self.on_synced(synced) {
                return;
            }
        }
    }
}
