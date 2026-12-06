//! A ratchet message in two halves: its header and chain step when it is queued, its body when it goes (Agent.hs `enqueueMessageB` and `runSmpQueueMsgDelivery`: `rcEncryptHeader`, then `rcEncryptMsg` and `agentCbEncrypt`).
use zeroize::Zeroizing;

use crate::encoding::{Decode, Encode, Version};
use crate::ratchet::{MsgEncryptKey, PqEncryption, Ratchet, e2e_enc_agent_msg_length};

use super::seal::seal;
use crate::agent::envelope::AgentMsgEnvelope;
use crate::agent::error::{AgentError, Result};
use crate::agent::message::{AMessage, APrivHeader, AgentMessage};
use crate::agent::msg_hash;
use crate::agent::records::{ConnRecord, Deferred, SendBody, SndQueue};

/// The next agent message of our chain, its body not yet encrypted; moves the chain and the
/// ratchet on. `pq`: `Some` for chat's messages, `None` (keep the KEM as it is) for the agent's own.
pub(crate) fn deferred_envelope(
    rec: &mut ConnRecord,
    ratchet: &mut Ratchet,
    msg: AMessage,
    agent_version: Version,
    pq: Option<PqEncryption>,
) -> Result<Deferred> {
    let snd_msg_id = rec.chain.snd_id + 1;
    let header = APrivHeader {
        snd_msg_id,
        prev_msg_hash: rec.chain.snd_hash.clone(),
    };
    let plain = AgentMessage::Message {
        header,
        message: msg,
    }
    .to_bytes()?;
    // The body is padded for the support the header is about to have (`rcEncryptHeader`).
    let enable = pq.unwrap_or(ratchet.pq_enabled());
    let len = e2e_enc_agent_msg_length(ratchet.pq_support().enable_with(enable));
    let key = ratchet.encrypt_later(plain.len(), len, pq)?;
    rec.chain.snd_id = snd_msg_id;
    rec.chain.snd_hash = msg_hash(&plain).to_vec();
    Ok(Deferred {
        agent_version,
        key: Zeroizing::new(key.to_bytes()?),
        padded_len: u32::try_from(len).map_err(|_| AgentError::Prohibited("padded length"))?,
        plain: Zeroizing::new(plain),
    })
}

/// The agent envelope of `d`, its body encrypted with the stored message key.
pub(crate) fn finish(d: &Deferred) -> Result<Vec<u8>> {
    let key = MsgEncryptKey::from_bytes(&d.key)?;
    let env = AgentMsgEnvelope::Message {
        agent_version: d.agent_version,
        enc_agent_message: key.encrypt_msg(d.padded_len as usize, &d.plain)?,
    };
    Ok(env.to_bytes()?)
}

/// The bytes to SEND to `sq` for `body`.
pub(crate) fn send_body(body: SendBody, sq: &SndQueue) -> Result<Vec<u8>> {
    match body {
        SendBody::Sealed(b) => Ok(b),
        SendBody::Deferred(d) => seal(sq, &finish(&d)?, false),
    }
}
