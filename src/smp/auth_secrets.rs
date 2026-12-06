//! A session's X25519 authenticator secrets, one per queue: each is a curve multiplication with the server's session key, the same for every command to that queue.
use std::collections::HashMap;

use subtle::ConstantTimeEq;

use crate::crypto::{CryptoError, DhSecret, PrivateKey, PublicKey, dh};

/// Past this many queues the cache starts again.
const CAP: usize = 4096;

/// Eviction: emptied when it reaches `CAP` queues, and gone with its session.
#[derive(Default)]
pub struct AuthSecrets(HashMap<Vec<u8>, (PrivateKey, DhSecret)>);

impl AuthSecrets {
    /// DH(`server_key`, `key`) for the queue `entity`, worked out again when the queue's key
    /// is not the one it was worked out with.
    pub fn secret(
        &mut self,
        server_key: &PublicKey,
        entity: &[u8],
        key: &PrivateKey,
    ) -> Result<DhSecret, CryptoError> {
        if let Some((k, s)) = self.0.get(entity)
            && bool::from(k.as_bytes().ct_eq(key.as_bytes()))
        {
            return Ok(s.clone());
        }
        let s = dh(server_key, key)?;
        if self.0.len() >= CAP {
            self.0.clear();
        }
        self.0.insert(entity.to_vec(), (key.clone(), s.clone()));
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::AuthSecrets;
    use crate::crypto::{Alg, KeyPair, dh};

    #[test]
    fn a_queue_with_another_key_gets_the_secret_of_that_key() {
        let server = KeyPair::generate(Alg::X25519).unwrap().public;
        let (one, two) = (
            KeyPair::generate(Alg::X25519).unwrap().private,
            KeyPair::generate(Alg::X25519).unwrap().private,
        );
        let mut s = AuthSecrets::default();
        let first = s.secret(&server, b"q", &one).unwrap();
        assert_eq!(first.as_bytes(), dh(&server, &one).unwrap().as_bytes());
        let again = s.secret(&server, b"q", &one).unwrap();
        assert_eq!(again.as_bytes(), first.as_bytes());
        let other = s.secret(&server, b"q", &two).unwrap();
        assert_eq!(other.as_bytes(), dh(&server, &two).unwrap().as_bytes());
    }
}
