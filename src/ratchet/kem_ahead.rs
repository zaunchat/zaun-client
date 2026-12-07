//! sntrup761 key pairs made ahead on threads of their own, so a ratchet step (Ratchet.hs `pqRatchetStep`'s `sntrup761Keypair`) does not wait the ~10 ms one takes; made on the spot when none is ready, and always without the `native` feature (WebAssembly has no threads).
use super::error::Result;
use super::kem::{KemKeyPair, make_keypair};

#[cfg(feature = "native")]
mod ahead {
    use std::sync::OnceLock;

    use crossbeam_channel::{Receiver, bounded};

    use super::{KemKeyPair, make_keypair};

    /// Pairs waiting, per thread. Eviction: none; a thread blocks while the queue is full, so
    /// at most this many per thread wait, each taken by the next step.
    const AHEAD: usize = 2;

    /// `None` when no thread could be started. The threads live as long as the process, idle
    /// once the queue is full.
    static READY: OnceLock<Option<Receiver<KemKeyPair>>> = OnceLock::new();

    fn start() -> Option<Receiver<KemKeyPair>> {
        let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 4));
        let (tx, rx) = bounded(threads * AHEAD);
        let mut started = false;
        for _ in 0..threads {
            let tx = tx.clone();
            let spawned = std::thread::Builder::new()
                .name("ratchet-kem".into())
                .spawn(move || {
                    // Without randomness the thread ends, and each step makes its own pair.
                    while let Ok(pair) = make_keypair() {
                        if tx.send(pair).is_err() {
                            return;
                        }
                    }
                });
            started |= spawned.is_ok();
        }
        started.then_some(rx)
    }

    pub(super) fn ready() -> Option<KemKeyPair> {
        READY.get_or_init(start).as_ref()?.try_recv().ok()
    }
}

/// `sntrup761Keypair`: one made ahead when one is ready, else one made now.
pub fn kem_keypair() -> Result<KemKeyPair> {
    #[cfg(feature = "native")]
    if let Some(pair) = ahead::ready() {
        return Ok(pair);
    }
    make_keypair()
}

#[cfg(test)]
mod tests {
    use super::kem_keypair;
    use crate::ratchet::{kem_decapsulate, kem_encapsulate};

    #[test]
    fn kem_pairs_made_ahead_are_each_new_and_open_what_was_sealed_to_them() {
        let pairs: Vec<_> = (0..6).map(|_| kem_keypair().unwrap()).collect();
        for (i, p) in pairs.iter().enumerate() {
            assert!(pairs[..i].iter().all(|q| q.public != p.public));
            let (ct, shared) = kem_encapsulate(&p.public).unwrap();
            assert_eq!(kem_decapsulate(&ct, &p.secret), shared);
        }
    }
}
