//! An owner's keys (specification §4.6, §4.10): the recovery key made with the community,
//! exported as text for offline storage and then forgotten here, and the root key's approval
//! of an export bundle. The rotation itself (`recover_root`) runs in the driver, on the
//! community's connection.

use serde::Serialize;
use zaun_community_protocol::b64;
use zaun_community_protocol::client::owner;
use zaun_community_protocol::crypto::{self, SECRET_KEY_LEN, SecretKey};
use zaun_community_protocol::ids::CommunityId;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::store::Store;

/// The root key: the community's identity.
pub(crate) const ROOT: &str = "root.key";
/// The recovery (next root) key the descriptor's `next_root_hash` commits to.
pub(crate) const RECOVERY: &str = "recovery.key";
/// When the recovery key was last exported (ms, decimal).
pub(crate) const EXPORTED: &str = "recovery.exported";
/// A recovery staged before its publication: the new root (the old recovery key) and the
/// fresh recovery key. Written before `community.descriptor.publish` goes out, so a crash
/// after the host took it loses neither; committed once the host answers.
pub(crate) const STAGED_ROOT: &str = "root.staged.key";
pub(crate) const STAGED_RECOVERY: &str = "recovery.staged.key";

/// The text form's first part, naming the format.
const PREFIX: &str = "zaun-recovery-v1";

/// Where a community's recovery key stands on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RecoveryStatus {
    /// This device holds the recovery key (it was made here and not forgotten).
    pub held: bool,
    /// When it was last exported ([`Community::export_recovery_key`](crate::Community::export_recovery_key)),
    /// ms since the epoch; `None` while it was never exported, so the user should be asked to.
    pub exported_at: Option<u64>,
}

/// The recovery key as text: `zaun-recovery-v1.<community>.<next_root_hash>.<secret>`, each
/// part base64url. The community id and the commitment travel with the secret, so a mistyped
/// or another community's key is refused before anything is signed.
pub(crate) fn recovery_text(community: &CommunityId, key: &SecretKey) -> Zeroizing<String> {
    let hash = crypto::next_root_hash(&key.public_key());
    Zeroizing::new(format!(
        "{PREFIX}.{}.{}.{}",
        community.to_b64(),
        b64::encode(&hash),
        *Zeroizing::new(b64::encode(key.expose_secret())),
    ))
}

/// Reads [`recovery_text`] for `community`.
pub(crate) fn parse_recovery(text: &str, community: &CommunityId) -> Result<SecretKey> {
    let bad = || Error::Protocol("not a Zaun recovery key".into());
    let mut parts = text.trim().split('.');
    let (Some(PREFIX), Some(c), Some(h), Some(s), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(bad());
    };
    if c != community.to_b64() {
        return Err(Error::Protocol(
            "the recovery key is another community's".into(),
        ));
    }
    let hash: [u8; 32] = b64::decode_array(h).map_err(|_| bad())?;
    let secret = Zeroizing::new(b64::decode_array::<SECRET_KEY_LEN>(s).map_err(|_| bad())?);
    let key = SecretKey::from_bytes(&secret);
    if crypto::next_root_hash(&key.public_key()) != hash {
        return Err(bad());
    }
    Ok(key)
}

/// Where `community`'s recovery key stands here.
pub(crate) fn status(store: &Store, community: &CommunityId) -> RecoveryStatus {
    RecoveryStatus {
        held: store.has_key(community, RECOVERY),
        exported_at: store
            .get_private(community, EXPORTED)
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| t.parse().ok()),
    }
}

/// The recovery key as text, for offline storage; records that it was exported at `now`.
pub(crate) fn export(
    store: &Store,
    community: &CommunityId,
    now: u64,
) -> Result<Zeroizing<String>> {
    let key = store
        .load_key(community, RECOVERY)
        .map_err(|_| Error::Protocol("this client does not hold the recovery key".into()))?;
    let text = recovery_text(community, &key);
    store.put_private(community, EXPORTED, now.to_string().as_bytes())?;
    Ok(text)
}

/// Deletes the recovery key here (it is overwritten first). Refused while it was never
/// exported, unless `force`: rotating and recovering then need the exported text.
pub(crate) fn forget(store: &Store, community: &CommunityId, force: bool) -> Result<()> {
    if !force && status(store, community).exported_at.is_none() {
        return Err(Error::Protocol(
            "the recovery key was never exported; export it first (or force)".into(),
        ));
    }
    store.delete_private(community, RECOVERY)
}

/// The recovery key to rotate with: `text` when given, else the one held here.
pub(crate) fn recovery_for(
    store: &Store,
    community: &CommunityId,
    text: Option<&str>,
) -> Result<SecretKey> {
    match text {
        Some(t) => parse_recovery(t, community),
        None => store.load_key(community, RECOVERY).map_err(|_| {
            Error::Protocol(
                "this client does not hold the recovery key; give its exported text".into(),
            )
        }),
    }
}

/// The root key's approval of the export bundle whose manifest hashes to `manifest_hash`
/// (base64url, as `zaun-host export` prints it): the JSON `{"bytes": …, "sig": …}` for
/// `zaun-host import --approval`.
pub(crate) fn approve_export(
    store: &Store,
    community: &CommunityId,
    manifest_hash: &str,
    now: u64,
) -> Result<String> {
    let hash: [u8; 32] = b64::decode_array(manifest_hash.trim())
        .map_err(|_| Error::Protocol("not a manifest hash (43 base64url characters)".into()))?;
    let root = store
        .load_key(community, ROOT)
        .map_err(|_| Error::Protocol("this client does not hold the root key".into()))?;
    let approval = owner::approve_export(&root, *community, hash, now)
        .map_err(|e| Error::Protocol(e.to_string()))?;
    serde_json::to_string(&approval.to_json()).map_err(|e| Error::Protocol(e.to_string()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use zaun_community_protocol::signed::ExportApproval;

    use super::*;

    const COMMUNITY: CommunityId = CommunityId::from_bytes([5; 32]);

    #[test]
    fn the_recovery_text_reads_back_only_for_its_community_and_unaltered() {
        let key = SecretKey::generate().unwrap();
        let text = recovery_text(&COMMUNITY, &key);
        let back = parse_recovery(&text, &COMMUNITY).unwrap();
        assert_eq!(back.public_key(), key.public_key());
        let other = CommunityId::from_bytes([6; 32]);
        assert!(
            parse_recovery(&text, &other).is_err(),
            "another community's"
        );
        // One character of the secret changed: the commitment no longer matches.
        let mut typo = text.to_string();
        let last = typo.pop().unwrap();
        typo.push(if last == 'A' { 'B' } else { 'A' });
        assert!(parse_recovery(&typo, &COMMUNITY).is_err());
        assert!(parse_recovery("zaun-recovery-v1.x", &COMMUNITY).is_err());
    }

    #[test]
    fn a_recovery_key_is_forgotten_only_once_exported_unless_forced() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let key = SecretKey::generate().unwrap();
        store.create_key(&COMMUNITY, RECOVERY, &key).unwrap();
        assert_eq!(
            status(&store, &COMMUNITY),
            RecoveryStatus {
                held: true,
                exported_at: None
            }
        );
        assert!(forget(&store, &COMMUNITY, false).is_err(), "never exported");
        let text = export(&store, &COMMUNITY, 1_234).unwrap();
        assert_eq!(status(&store, &COMMUNITY).exported_at, Some(1_234));
        forget(&store, &COMMUNITY, false).unwrap();
        assert!(!status(&store, &COMMUNITY).held);
        assert!(recovery_for(&store, &COMMUNITY, None).is_err());
        let back = recovery_for(&store, &COMMUNITY, Some(&text)).unwrap();
        assert_eq!(back.public_key(), key.public_key());

        let other = SecretKey::generate().unwrap();
        store.create_key(&COMMUNITY, RECOVERY, &other).unwrap();
        store.delete_private(&COMMUNITY, EXPORTED).unwrap();
        forget(&store, &COMMUNITY, true).unwrap();
        assert!(!status(&store, &COMMUNITY).held, "forced");
    }

    #[test]
    fn an_export_approval_is_signed_by_the_root_key_over_the_manifest_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let root = SecretKey::generate().unwrap();
        store.create_key(&COMMUNITY, ROOT, &root).unwrap();
        let hash = [9u8; 32];
        let json = approve_export(&store, &COMMUNITY, &b64::encode(&hash), 7).unwrap();
        let signed: zaun_community_protocol::json::SignedJson =
            serde_json::from_str(&json).unwrap();
        let approval =
            ExportApproval::verify_for_import(&signed, &root.public_key(), &COMMUNITY, &hash, 1)
                .unwrap();
        assert_eq!(approval.object().issued_at, 7);
        assert!(approve_export(&store, &COMMUNITY, "short", 7).is_err());
    }
}
