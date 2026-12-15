//! One community's MLS state: the member's groups of encrypted channels and the private parts
//! of its key packages. Sans-IO: the driver loads and saves the bytes.

use std::fmt;

use zaun_community_protocol::command::e2ee::{Commit, GroupCreate, Roster};
use zaun_community_protocol::command::object::Opaque;
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::mls::ds::{credential_member, group_id};
use zaun_community_protocol::crypto::mls::openmls::prelude::tls_codec::{
    Deserialize as _, Serialize as _,
};
use zaun_community_protocol::crypto::mls::openmls::prelude::*;
use zaun_community_protocol::crypto::mls::openmls_memory_storage::MemoryStorage;
use zaun_community_protocol::crypto::mls::{
    CIPHERSUITE, MemberSigner, MlsProvider, SealedBody, store,
};
use zaun_community_protocol::ids::{ChannelId, MemberId};
use zaun_community_protocol::limits::E2EE_ADDS_PER_COMMIT;

/// Why an MLS step failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum E2eeError {
    /// No group for the channel here (not added yet, or the state was lost).
    #[error("not a member of the channel's group")]
    NoGroup,
    /// The message is of an epoch this member has no keys for (sent before it was added, or
    /// too old to keep).
    #[error("sealed before this member was added")]
    NotForUs,
    /// Bytes that do not decode or verify.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// An OpenMLS operation failed.
    #[error("MLS: {0}")]
    Mls(String),
}

fn mls(e: impl fmt::Debug) -> E2eeError {
    E2eeError::Mls(format!("{e:?}"))
}

fn wire(m: &MlsMessageOut) -> Result<Opaque, E2eeError> {
    m.tls_serialize_detached().map(Opaque).map_err(mls)
}

fn parse(bytes: &[u8], what: &'static str) -> Result<MlsMessageIn, E2eeError> {
    MlsMessageIn::tls_deserialize_exact(bytes).map_err(|_| E2eeError::Invalid(what))
}

/// What applying a commit did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// Members added, with the member key each joined with.
    pub added: Vec<(MemberId, Vec<u8>)>,
    /// Members removed.
    pub removed: Vec<MemberId>,
    /// This member was removed: the channel's group is gone here.
    pub left: bool,
}

/// The member's MLS state in one community.
pub struct Groups {
    provider: MlsProvider<MemoryStorage>,
    me: MemberId,
    key: SecretKey,
}

impl fmt::Debug for Groups {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Groups")
            .field("me", &self.me)
            .finish_non_exhaustive()
    }
}

fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(MIXED_PLAINTEXT_WIRE_FORMAT_POLICY)
        // Keep a few past epochs' keys for messages sealed just before a commit.
        .max_past_epochs(4)
        .build()
}

fn create_config() -> MlsGroupCreateConfig {
    MlsGroupCreateConfig::builder()
        .ciphersuite(CIPHERSUITE)
        .wire_format_policy(MIXED_PLAINTEXT_WIRE_FORMAT_POLICY)
        .use_ratchet_tree_extension(false)
        .max_past_epochs(4)
        .build()
}

impl Groups {
    /// The state saved by [`Groups::to_bytes`], or a fresh one.
    #[must_use]
    pub fn load(me: MemberId, key: SecretKey, saved: Option<&[u8]>) -> Self {
        let storage = saved.and_then(store::decode).unwrap_or_default();
        Self {
            provider: MlsProvider::new(storage),
            me,
            key,
        }
    }

    /// The bytes to save after every change.
    #[must_use]
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        store::encode(self.provider.storage_ref())
    }

    /// This member.
    #[must_use]
    pub const fn me(&self) -> MemberId {
        self.me
    }

    fn signer(&self) -> MemberSigner<'_> {
        MemberSigner::new(&self.key)
    }

    fn credential(&self) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(self.me.as_bytes().to_vec()).into(),
            signature_key: self.key.public_key().as_bytes().to_vec().into(),
        }
    }

    /// `n` one-time key packages, and a last-resort one when `last_resort`; their private
    /// parts stay in this state.
    ///
    /// # Errors
    /// [`E2eeError::Mls`].
    pub fn key_packages(
        &self,
        n: usize,
        last_resort: bool,
    ) -> Result<(Vec<Opaque>, Option<Opaque>), E2eeError> {
        let build = |lr: bool| -> Result<Opaque, E2eeError> {
            let mut b = KeyPackage::builder();
            if lr {
                b = b.mark_as_last_resort();
            }
            let bundle = b
                .build(
                    CIPHERSUITE,
                    &self.provider,
                    &self.signer(),
                    self.credential(),
                )
                .map_err(mls)?;
            bundle
                .key_package()
                .tls_serialize_detached()
                .map(Opaque)
                .map_err(mls)
        };
        let one_time = (0..n).map(|_| build(false)).collect::<Result<_, _>>()?;
        let lr = if last_resort {
            Some(build(true)?)
        } else {
            None
        };
        Ok((one_time, lr))
    }

    fn group(&self, ch: ChannelId) -> Result<MlsGroup, E2eeError> {
        MlsGroup::load(self.provider.storage_ref(), &group_id(ch))
            .map_err(mls)?
            .filter(MlsGroup::is_active)
            .ok_or(E2eeError::NoGroup)
    }

    /// Whether this member is in channel `ch`'s group.
    #[must_use]
    pub fn has(&self, ch: ChannelId) -> bool {
        self.group(ch).is_ok()
    }

    /// The epoch of channel `ch`'s group here.
    #[must_use]
    pub fn epoch(&self, ch: ChannelId) -> Option<u64> {
        self.group(ch).ok().map(|g| g.epoch().as_u64())
    }

    fn group_info(&self, g: &MlsGroup) -> Result<Opaque, E2eeError> {
        wire(
            &g.export_group_info(self.provider.crypto(), &self.signer(), false)
                .map_err(mls)?,
        )
    }

    /// The channel's first group, with this member alone in it (`e2ee.group.create`).
    ///
    /// # Errors
    /// [`E2eeError::Mls`].
    pub fn create(&self, ch: ChannelId) -> Result<GroupCreate, E2eeError> {
        let g = MlsGroup::new_with_group_id(
            &self.provider,
            &self.signer(),
            &create_config(),
            group_id(ch),
            self.credential(),
        )
        .map_err(mls)?;
        let tree = g
            .export_ratchet_tree()
            .tls_serialize_detached()
            .map_err(mls)?;
        Ok(GroupCreate {
            channel_id: Some(ch),
            group_info: self.group_info(&g)?,
            tree: Opaque(tree),
        })
    }

    /// Forgets channel `ch`'s group (a refused `e2ee.group.create`, a lost channel).
    pub fn forget(&self, ch: ChannelId) {
        if let Ok(mut g) = self.group(ch) {
            let _ = g.delete(self.provider.storage_ref());
        }
    }

    /// The commit the roster calls for, if any: removals first (with an update path), else up
    /// to three additions (without one). It stays pending until [`Groups::committed`] or
    /// [`Groups::refused`].
    ///
    /// # Errors
    /// [`E2eeError`].
    pub fn commit(&self, roster: &Roster) -> Result<Option<Commit>, E2eeError> {
        let mut g = self.group(roster.channel_id)?;
        if g.epoch().as_u64() != roster.epoch {
            // Behind or ahead of the host: catch up on `e2ee.committed` first.
            return Ok(None);
        }
        let _ = g.clear_pending_commit(self.provider.storage_ref());
        let builder = g.commit_builder().consume_proposal_store(false);
        let builder = if roster.remove.is_empty() {
            let mut kps = Vec::new();
            for due in roster.add.iter().take(E2EE_ADDS_PER_COMMIT) {
                let kp = KeyPackageIn::tls_deserialize_exact(due.key_package.0.as_slice())
                    .map_err(|_| E2eeError::Invalid("key package"))?
                    .validate(self.provider.crypto(), ProtocolVersion::Mls10)
                    .map_err(|_| E2eeError::Invalid("key package"))?;
                // The host lists who to add; the package must name that member.
                if credential_member(kp.leaf_node().credential()) != Some(due.member_id) {
                    return Err(E2eeError::Invalid("key package"));
                }
                kps.push(kp);
            }
            if kps.is_empty() {
                return Ok(None);
            }
            // Additions alone need no update path (RFC 9420 §12.4): the commit stays small.
            builder.propose_adds(kps)
        } else {
            let leaves: Vec<LeafNodeIndex> =
                g_members(&roster.remove, &self.group(roster.channel_id)?);
            if leaves.is_empty() {
                return Ok(None);
            }
            builder.propose_removals(leaves)
        };
        let bundle = builder
            .load_psks(self.provider.storage_ref())
            .map_err(mls)?
            .create_group_info(true)
            .build(
                self.provider.rand(),
                self.provider.crypto(),
                &self.signer(),
                |_| true,
            )
            .map_err(mls)?
            .stage_commit(&self.provider)
            .map_err(mls)?;
        let (commit, welcome, info) = bundle.into_messages();
        let info = info.ok_or_else(|| E2eeError::Mls("no group info".into()))?;
        let welcome = welcome.as_ref().map(wire).transpose()?;
        let info = wire(&info)?;
        Ok(Some(Commit {
            channel_id: Some(roster.channel_id),
            epoch: roster.epoch,
            commit: wire(&commit)?,
            group_info: info,
            welcome,
        }))
    }

    /// The host accepted this member's pending commit of channel `ch`: it is the new epoch.
    pub fn committed(&self, ch: ChannelId, epoch: u64) {
        if let Ok(mut g) = self.group(ch)
            && g.epoch().as_u64() < epoch
            && g.pending_commit().is_some()
        {
            let _ = g.merge_pending_commit(&self.provider);
        }
    }

    /// The host refused this member's pending commit (another won the epoch).
    pub fn refused(&self, ch: ChannelId) {
        if let Ok(mut g) = self.group(ch) {
            let _ = g.clear_pending_commit(self.provider.storage_ref());
        }
    }

    /// Applies `e2ee.committed` of epoch `epoch` from `committer`. An epoch this member already
    /// has is ignored; its own commit merges its pending one.
    ///
    /// # Errors
    /// [`E2eeError`].
    pub fn apply(
        &self,
        ch: ChannelId,
        epoch: u64,
        committer: MemberId,
        commit: &[u8],
    ) -> Result<Applied, E2eeError> {
        let mut g = self.group(ch)?;
        let have = g.epoch().as_u64();
        if epoch <= have {
            return Ok(Applied::default());
        }
        if committer == self.me && g.pending_commit().is_some() && epoch == have + 1 {
            let summary = g
                .pending_commit()
                .map(|s| summarise(s, &g))
                .unwrap_or_default();
            g.merge_pending_commit(&self.provider).map_err(mls)?;
            return Ok(summary);
        }
        let _ = g.clear_pending_commit(self.provider.storage_ref());
        let msg = parse(commit, "commit")?
            .try_into_protocol_message()
            .map_err(|_| E2eeError::Invalid("commit"))?;
        let processed = g.process_message(&self.provider, msg).map_err(mls)?;
        let ProcessedMessageContent::StagedCommitMessage(staged) = processed.into_content() else {
            return Err(E2eeError::Invalid("commit"));
        };
        let removed_me = staged.self_removed();
        let summary = summarise(&staged, &g);
        g.merge_staged_commit(&self.provider, *staged)
            .map_err(mls)?;
        if removed_me {
            let _ = g.delete(self.provider.storage_ref());
        }
        Ok(Applied {
            left: removed_me,
            ..summary
        })
    }

    /// Joins channel `ch`'s group from a welcome and the ratchet tree the host served.
    ///
    /// # Errors
    /// [`E2eeError`].
    pub fn join(&self, welcome: &[u8], tree: &[u8]) -> Result<(), E2eeError> {
        let MlsMessageBodyIn::Welcome(welcome) = parse(welcome, "welcome")?.extract() else {
            return Err(E2eeError::Invalid("welcome"));
        };
        let tree =
            RatchetTreeIn::tls_deserialize_exact(tree).map_err(|_| E2eeError::Invalid("tree"))?;
        StagedWelcome::new_from_welcome(&self.provider, &join_config(), welcome, Some(tree))
            .map_err(mls)?
            .into_group(&self.provider)
            .map_err(mls)?;
        Ok(())
    }

    /// Seals `body` for channel `ch`'s group (`message.send` / `message.edit` `sealed`).
    ///
    /// # Errors
    /// [`E2eeError::NoGroup`], [`E2eeError::Mls`].
    pub fn seal(&self, ch: ChannelId, body: &SealedBody) -> Result<Opaque, E2eeError> {
        let mut g = self.group(ch)?;
        let plain = body.encode();
        wire(
            &g.create_message(&self.provider, &self.signer(), &plain)
                .map_err(mls)?,
        )
    }

    /// Opens a sealed message of channel `ch`. MLS keys are used once: a message opens once,
    /// and the caller keeps what it read.
    ///
    /// # Errors
    /// [`E2eeError::NotForUs`] for an epoch this member has no keys for; [`E2eeError`].
    pub fn open(&self, ch: ChannelId, sealed: &[u8]) -> Result<(MemberId, SealedBody), E2eeError> {
        let mut g = self.group(ch).map_err(|_| E2eeError::NotForUs)?;
        let msg = parse(sealed, "sealed")?
            .try_into_protocol_message()
            .map_err(|_| E2eeError::Invalid("sealed"))?;
        if msg.epoch() > g.epoch() {
            return Err(E2eeError::Mls("from a later epoch".into()));
        }
        let processed = g
            .process_message(&self.provider, msg)
            .map_err(|_| E2eeError::NotForUs)?;
        let sender = processed.credential().clone();
        let ProcessedMessageContent::ApplicationMessage(app) = processed.into_content() else {
            return Err(E2eeError::Invalid("sealed"));
        };
        let author = credential_member(&sender).ok_or(E2eeError::Invalid("sealed"))?;
        let body =
            SealedBody::decode(&app.into_bytes()).map_err(|_| E2eeError::Invalid("sealed body"))?;
        Ok((author, body))
    }

    /// The group's members here, with the member key each holds (for pins).
    #[must_use]
    pub fn members(&self, ch: ChannelId) -> Vec<(MemberId, Vec<u8>)> {
        self.group(ch)
            .map(|g| {
                g.members()
                    .filter_map(|m| Some((credential_member(&m.credential)?, m.signature_key)))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn summarise(staged: &StagedCommit, g: &MlsGroup) -> Applied {
    let added = staged
        .add_proposals()
        .filter_map(|a| {
            let leaf = a.add_proposal().key_package().leaf_node();
            Some((
                credential_member(leaf.credential())?,
                leaf.signature_key().as_slice().to_vec(),
            ))
        })
        .collect();
    let removed = staged
        .remove_proposals()
        .filter_map(|r| {
            let leaf = g.member_at(r.remove_proposal().removed())?;
            credential_member(&leaf.credential)
        })
        .collect();
    Applied {
        added,
        removed,
        left: false,
    }
}

/// The leaves of `members` in `g`.
fn g_members(members: &[MemberId], g: &MlsGroup) -> Vec<LeafNodeIndex> {
    g.members()
        .filter(|m| credential_member(&m.credential).is_some_and(|id| members.contains(&id)))
        .map(|m| m.index)
        .collect()
}
