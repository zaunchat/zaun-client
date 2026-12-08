//! Member avatars (specification §8.3 "Avatars"): this member's own, set by uploading its
//! pieces and `member.avatar.set` together; a moderator's reset; and the bytes by hash,
//! fetched and cached as expression images are.

use zaun_community_protocol::client::Session;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::command::expression::Upload;
use zaun_community_protocol::command::member::{AvatarImage, AvatarReset, AvatarSet, AvatarUpload};
use zaun_community_protocol::command::object::{Avatar, Member as MemberData};
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;

use crate::driver::SendFn;
use crate::error::{Error, Result, refused};
use crate::expressions::prepare_avatar;
use crate::objects::{Community, Member};

impl Community {
    /// Sets this member's avatar here from an image (`bytes` of media type `mime`), or
    /// removes it (`None`). The image is stripped of metadata and checked as the host checks
    /// it before anything is sent: a still avatar is WebP, PNG or JPEG, square, 64–512 px,
    /// ≤ 256 KiB; an animated one WebP or GIF, square, ≤ 256 px, ≤ 1 MiB. Resizing is the
    /// app's. Needs `CHANGE_NICKNAME`. Returns this member as the host now has it.
    ///
    /// # Errors
    /// [`Error::Image`] for an image the host would refuse; the host's refusal.
    pub fn set_avatar(&self, image: Option<(&[u8], &str)>) -> Result<MemberData> {
        let c = self.id;
        let Some((bytes, mime)) = image else {
            let member: MemberData = self.client.command(c, None, AvatarSet { image: None })?;
            self.client.with_cache(|cache| {
                if let Some(d) = cache.get_mut(&c) {
                    d.members.insert(member.member_id, member.clone());
                }
            });
            return Ok(member);
        };
        let p = prepare_avatar(bytes, mime)?;
        let mut sends: Vec<(SendFn, &'static str)> = Vec::new();
        for (i, piece) in p.bytes.chunks(UPLOAD_CHUNK_MAX).enumerate() {
            let body = AvatarUpload(Upload {
                sha3_256: p.sha3_256.to_vec(),
                size: p.bytes.len() as u64,
                offset: (i * UPLOAD_CHUNK_MAX) as u64,
                data: piece.to_vec(),
            });
            let send: SendFn =
                Box::new(move |s: &mut Session, now| s.send(&body, Some(c), None, now));
            sends.push((send, AvatarUpload::NAME));
        }
        let set = AvatarSet {
            image: Some(AvatarImage {
                mime: p.image.mime.to_owned(),
                sha3_256: p.sha3_256.to_vec(),
                width: p.image.width,
                height: p.image.height,
                animated: p.image.animated,
            }),
        };
        let send: SendFn = Box::new(move |s: &mut Session, now| s.send(&set, Some(c), None, now));
        sends.push((send, AvatarSet::NAME));
        let mut answers = self.client.pipelined(c, sends)?;
        let member = answers.pop().ok_or(Error::Closed)?;
        for upload in answers {
            upload
                .decode::<AvatarUpload>()
                .map_err(|e| refused(AvatarUpload::NAME, e))?;
        }
        let member = member
            .decode::<AvatarSet>()
            .map_err(|e| refused(AvatarSet::NAME, e))?;
        // The cache takes it now, not only when `member.updated` comes.
        self.client.with_cache(|cache| {
            if let Some(d) = cache.get_mut(&c) {
                d.members.insert(member.member_id, member.clone());
            }
        });
        Ok(member)
    }
}

impl Member {
    /// The member's avatar here, as the cache has it (`None`: none, or not loaded).
    #[must_use]
    pub fn avatar(&self) -> Option<Avatar> {
        self.data()?.avatar
    }

    /// The avatar's image bytes: from the image cache, or fetched by hash and cached.
    /// `Ok(None)` when the member has no avatar.
    ///
    /// # Errors
    /// As [`Community::expression_bytes`].
    pub fn avatar_bytes(&self) -> Result<Option<Vec<u8>>> {
        let Some(avatar) = self.avatar() else {
            return Ok(None);
        };
        let hash: [u8; 32] = avatar
            .hash
            .as_slice()
            .try_into()
            .map_err(|_| Error::Protocol("avatar.hash: not a SHA3-256".to_owned()))?;
        self.community.expression_bytes(&hash).map(Some)
    }

    /// Removes this member's avatar (`MANAGE_NICKNAMES`, above the member); `reason` goes in
    /// the audit log.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn reset_avatar(&self, reason: Option<&str>) -> Result<MemberData> {
        let body = AvatarReset {
            member_id: self.id,
            reason: reason.map(str::to_owned),
        };
        let member: MemberData = self
            .community
            .client
            .command(self.community.id, None, body)?;
        self.community.client.with_cache(|cache| {
            if let Some(d) = cache.get_mut(&self.community.id) {
                d.members.insert(member.member_id, member.clone());
            }
        });
        Ok(member)
    }
}
