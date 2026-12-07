//! `encrypted_rcv_message_hashes` (Agent.hs `checkRcvMsgHashExists`, `checkDuplicateHash`): the
//! hashes of the encrypted messages a connection decrypted. A copy of one that arrives again
//! after the ratchet moved on (a block a dropped session had read, a redelivery whose ack was
//! lost) no longer decrypts; it is acked as received instead of being taken for a broken
//! ratchet, which would start a ratchet re-sync and turn post-quantum off until it completes.

use crate::encoding::List;
use crate::store::Store;

use crate::agent::client::{AgentClient, ConnId};
use crate::agent::error::Result;
use crate::agent::records::{self, Batch};

/// Hashes kept per connection. A stale copy comes within a few messages of the original, so
/// the newest ones are enough. Eviction: the oldest beyond this.
pub const RCV_HASHES: usize = 128;

impl AgentClient {
    /// Whether connection `id` decrypted the encrypted message `enc` before.
    pub(crate) fn received_before(store: &mut Store, id: ConnId, enc: &[u8]) -> Result<bool> {
        let hash = crate::crypto::sha256(enc).to_vec();
        let kept = records::load::<List<Vec<u8>>>(store, &records::rcv_hashes_key(id))?;
        Ok(kept.is_some_and(|List(h)| h.contains(&hash)))
    }

    /// Records, in `b`, that connection `id` decrypted `enc`.
    pub(crate) fn note_received(
        store: &mut Store,
        b: &mut Batch,
        id: ConnId,
        enc: &[u8],
    ) -> Result<()> {
        let key = records::rcv_hashes_key(id);
        let List(mut hashes) =
            records::load::<List<Vec<u8>>>(store, &key)?.unwrap_or(List(Vec::new()));
        hashes.push(crate::crypto::sha256(enc).to_vec());
        if hashes.len() > RCV_HASHES {
            hashes.drain(..hashes.len() - RCV_HASHES);
        }
        b.rcv_hashes(id, &List(hashes))?;
        Ok(())
    }
}
