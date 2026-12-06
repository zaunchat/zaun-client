//! Command authorisation: an Ed25519/Ed448 signature, or the X25519 `cbAuthenticate` form (Client.hs `authTransmission`).
use crate::crypto::{Alg, CbNonce, PrivateKey, PublicKey, cb_authenticate_with, dh};

use super::auth_secrets::AuthSecrets;
use super::error::SmpError;
use super::transmission::authorized;

/// What authorising needs of the session: the session id and the server's signed X25519 key.
pub struct Authorizer<'a> {
    pub session_id: &'a [u8],
    pub server_key: &'a PublicKey,
}

impl Authorizer<'_> {
    /// The authenticator for one command, empty when `key` is `None` (PING, LGET, an unsecured SEND).
    /// X25519 keys need a 24-byte `corr_id`, which is the box nonce.
    pub fn authenticate(
        &self,
        key: Option<&PrivateKey>,
        corr_id: &[u8],
        entity_id: &[u8],
        command: &[u8],
    ) -> Result<Vec<u8>, SmpError> {
        self.authenticate_with(None, key, corr_id, entity_id, command)
    }

    /// As `authenticate`, taking an X25519 key's secret from `secrets` when it has it.
    pub fn authenticate_with(
        &self,
        secrets: Option<&mut AuthSecrets>,
        key: Option<&PrivateKey>,
        corr_id: &[u8],
        entity_id: &[u8],
        command: &[u8],
    ) -> Result<Vec<u8>, SmpError> {
        let Some(key) = key else {
            return Ok(Vec::new());
        };
        let msg = authorized(self.session_id, corr_id, entity_id, command)?;
        match key.alg() {
            Alg::Ed25519 | Alg::Ed448 => Ok(key.sign(&msg)?.as_bytes().to_vec()),
            Alg::X25519 => {
                let nonce = CbNonce::from_slice(corr_id)?;
                let secret = match secrets {
                    Some(s) => s.secret(self.server_key, entity_id, key)?,
                    None => dh(self.server_key, key)?,
                };
                Ok(cb_authenticate_with(&secret, &nonce, &msg)?.to_vec())
            }
            Alg::X448 => Err(SmpError::Unexpected("X448 authorisation key")),
        }
    }
}
