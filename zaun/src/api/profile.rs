//! Profiles (specification §8.3 "Profiles", §8.1 "Community pictures"): this member's bio and
//! banner in a community, a moderator's reset of another's, and the community's own icon and
//! banner, which members with `MANAGE_COMMUNITY` set. Banners and pictures are uploaded in
//! pieces together with the command that sets them, as avatars are, and their bytes come by
//! hash from the image cache ([`Community::expression_bytes`]). Needs a host that lists
//! `profiles.extended` (zaun-host 0.13.0).

use zaun_community_protocol::client::Session;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::command::community::{PictureSlot, PictureUpload, Update};
use zaun_community_protocol::command::expression::Upload;
use zaun_community_protocol::command::member::{
    AvatarImage, BannerUpload, ProfileReset, ProfileSet,
};
use zaun_community_protocol::command::object::{Avatar, CommunityProfile, Member as MemberData};
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;
use zaun_community_protocol::ids::CommunityId;
use zaun_community_protocol::json::Patch;

use crate::driver::SendFn;
use crate::error::{Error, Result, refused};
use crate::expressions::{PreparedAvatar, prepare_avatar, prepare_banner};
use crate::objects::{Community, Member};

/// The focus a banner has when none is set: its middle.
pub const BANNER_FOCUS_DEFAULT: u8 = zaun_community_protocol::banner::FOCUS_DEFAULT;

/// The sends of `p`'s pieces, each wrapped by `wrap`.
fn pieces<U: Body + Send + 'static>(
    c: CommunityId,
    p: &PreparedAvatar,
    wrap: impl Fn(Upload) -> U,
) -> Vec<(SendFn, &'static str)> {
    p.bytes
        .chunks(UPLOAD_CHUNK_MAX)
        .enumerate()
        .map(|(i, piece)| {
            let body = wrap(Upload {
                sha3_256: p.sha3_256.to_vec(),
                size: p.bytes.len() as u64,
                offset: (i * UPLOAD_CHUNK_MAX) as u64,
                data: piece.to_vec(),
            });
            let send: SendFn =
                Box::new(move |s: &mut Session, now| s.send(&body, Some(c), None, now));
            (send, U::NAME)
        })
        .collect()
}

/// What `p` declares, as a command names it.
fn declared(p: &PreparedAvatar) -> AvatarImage {
    AvatarImage {
        mime: p.image.mime.to_owned(),
        sha3_256: p.sha3_256.to_vec(),
        width: p.image.width,
        height: p.image.height,
        animated: p.image.animated,
    }
}

/// A focus as a patch: `None` returns it to the middle.
fn focus_patch(focus: Option<u8>) -> Patch<i64> {
    focus.map_or(Patch::Clear, |f| Patch::Set(i64::from(f)))
}

impl Community {
    /// Sends `uploads` (answered with `Uploaded`, of body type `U`) and then `last` together,
    /// and returns `last`'s answer.
    fn upload_then<U: Body, B: Body + Send + 'static>(
        &self,
        mut sends: Vec<(SendFn, &'static str)>,
        last: B,
    ) -> Result<B::Response>
    where
        B::Response: serde::de::DeserializeOwned,
        U::Response: serde::de::DeserializeOwned,
    {
        let c = self.id;
        let send: SendFn = Box::new(move |s: &mut Session, now| s.send(&last, Some(c), None, now));
        sends.push((send, B::NAME));
        let mut answers = self.client.pipelined(c, sends)?;
        let answer = answers.pop().ok_or(Error::Closed)?;
        for upload in answers {
            upload.decode::<U>().map_err(|e| refused(U::NAME, e))?;
        }
        answer.decode::<B>().map_err(|e| refused(B::NAME, e))
    }

    /// Puts `member` into the cache now, not only when `member.updated` comes.
    fn keep_member(&self, member: &MemberData) {
        let c = self.id;
        self.client.with_cache(|cache| {
            if let Some(d) = cache.get_mut(&c) {
                d.members.insert(member.member_id, member.clone());
            }
        });
    }

    /// Puts `profile` into the cache now, not only when `community.updated` comes.
    fn keep_profile(&self, profile: &CommunityProfile) {
        let c = self.id;
        self.client.with_cache(|cache| {
            if let Some(d) = cache.get_mut(&c) {
                d.profile = Some(profile.clone());
            }
        });
    }

    /// Sends `member.profile.set` (with the banner's pieces first, when `banner` is a new
    /// image) and keeps the answer.
    fn profile_set(&self, body: ProfileSet, banner: Option<&PreparedAvatar>) -> Result<MemberData> {
        let sends = banner.map_or_else(Vec::new, |p| pieces(self.id, p, BannerUpload));
        let member = self.upload_then::<BannerUpload, _>(sends, body)?;
        self.keep_member(&member);
        Ok(member)
    }

    /// Sets (`Some`) or removes this member's bio here: 1–190 characters of plain text, at most
    /// 8 line breaks, no other control characters (trimmed here first). Needs
    /// `CHANGE_NICKNAME`. Returns this member as the host now has it.
    ///
    /// # Errors
    /// [`Error::Protocol`] for a bio the host would refuse; the host's refusal.
    pub fn set_bio(&self, bio: Option<&str>) -> Result<MemberData> {
        let bio = match bio.map(str::trim) {
            None | Some("") => Patch::Clear,
            Some(text) => {
                zaun_community_protocol::limits::check_bio(text)
                    .map_err(|why| Error::Protocol(format!("bio: {why}")))?;
                Patch::Set(text.to_owned())
            }
        };
        self.profile_set(
            ProfileSet {
                bio,
                ..ProfileSet::default()
            },
            None,
        )
    }

    /// Sets this member's banner here from an image (`bytes` of media type `mime`), with its
    /// focus (`None`: the middle), or removes it (`None` image). The image is stripped of
    /// metadata and checked as the host checks it before anything is sent (see
    /// [`prepare_banner`]); cropping it to 3:1 and resizing are the app's. Needs
    /// `CHANGE_NICKNAME`. Returns this member as the host now has it.
    ///
    /// # Errors
    /// [`Error::Image`] for an image the host would refuse; the host's refusal.
    pub fn set_banner(
        &self,
        image: Option<(&[u8], &str)>,
        focus: Option<u8>,
    ) -> Result<MemberData> {
        let Some((bytes, mime)) = image else {
            let body = ProfileSet {
                banner: Patch::Clear,
                ..ProfileSet::default()
            };
            return self.profile_set(body, None);
        };
        let p = prepare_banner(bytes, mime)?;
        let body = ProfileSet {
            banner: Patch::Set(declared(&p)),
            banner_focus: focus.map_or(Patch::Keep, |f| Patch::Set(i64::from(f))),
            ..ProfileSet::default()
        };
        self.profile_set(body, Some(&p))
    }

    /// Moves this member's banner's focus (0 top – 100 bottom; `None`: the middle) without a
    /// new upload. The host refuses it (`CONFLICT`) when there is no banner.
    ///
    /// # Errors
    /// The host's refusal.
    pub fn set_banner_focus(&self, focus: Option<u8>) -> Result<MemberData> {
        let body = ProfileSet {
            banner_focus: focus_patch(focus),
            ..ProfileSet::default()
        };
        self.profile_set(body, None)
    }

    /// Sends `community.update` with `body` (the picture's pieces first, for `slot`) and keeps
    /// the profile it answers.
    fn update_pictures(
        &self,
        body: Update,
        picture: Option<(PictureSlot, &PreparedAvatar)>,
    ) -> Result<CommunityProfile> {
        let sends = picture.map_or_else(Vec::new, |(slot, p)| {
            pieces(self.id, p, move |upload| PictureUpload { slot, upload })
        });
        let answer = self.upload_then::<PictureUpload, _>(sends, body)?;
        self.keep_profile(&answer.profile);
        Ok(answer.profile)
    }

    /// Sets the community's icon (the one members see, beside the owner-signed descriptor's)
    /// from an image, or removes it (`None`): an avatar's shape and limits (square; still WebP,
    /// PNG or JPEG, 64–512 px, ≤ 256 KiB; animated WebP or GIF, ≤ 256 px, ≤ 1 MiB). Needs
    /// `MANAGE_COMMUNITY`. Returns the community profile as the host now has it.
    ///
    /// # Errors
    /// [`Error::Image`] for an image the host would refuse; the host's refusal.
    pub fn set_community_icon(&self, image: Option<(&[u8], &str)>) -> Result<CommunityProfile> {
        let Some((bytes, mime)) = image else {
            let body = Update {
                icon: Patch::Clear,
                ..Update::default()
            };
            return self.update_pictures(body, None);
        };
        let p = prepare_avatar(bytes, mime)?;
        let body = Update {
            icon: Patch::Set(declared(&p)),
            ..Update::default()
        };
        self.update_pictures(body, Some((PictureSlot::Icon, &p)))
    }

    /// Sets the community's banner from an image, with its focus (`None`: the middle), or
    /// removes it (`None` image): a member banner's shape and limits ([`prepare_banner`]).
    /// Needs `MANAGE_COMMUNITY`. Returns the community profile as the host now has it.
    ///
    /// # Errors
    /// [`Error::Image`] for an image the host would refuse; the host's refusal.
    pub fn set_community_banner(
        &self,
        image: Option<(&[u8], &str)>,
        focus: Option<u8>,
    ) -> Result<CommunityProfile> {
        let Some((bytes, mime)) = image else {
            let body = Update {
                banner: Patch::Clear,
                ..Update::default()
            };
            return self.update_pictures(body, None);
        };
        let p = prepare_banner(bytes, mime)?;
        let body = Update {
            banner: Patch::Set(declared(&p)),
            banner_focus: focus.map_or(Patch::Keep, |f| Patch::Set(i64::from(f))),
            ..Update::default()
        };
        self.update_pictures(body, Some((PictureSlot::Banner, &p)))
    }

    /// Moves the community banner's focus (`None`: the middle) without a new upload.
    ///
    /// # Errors
    /// The host's refusal (`CONFLICT` without a banner).
    pub fn set_community_banner_focus(&self, focus: Option<u8>) -> Result<CommunityProfile> {
        let body = Update {
            banner_focus: focus_patch(focus),
            ..Update::default()
        };
        self.update_pictures(body, None)
    }

    /// The community profile as the cache has it (`None` before it loaded): its `icon`,
    /// `banner` and `banner_focus` among the rest.
    #[must_use]
    pub fn profile(&self) -> Option<CommunityProfile> {
        self.read(|d| d.profile.clone()).flatten()
    }

    /// A picture's bytes (a banner's or a community picture's, as an avatar's): from the image
    /// cache, or fetched by hash, checked by size and SHA3-256, and cached.
    ///
    /// # Errors
    /// As [`Community::expression_bytes`].
    pub fn picture_bytes(&self, picture: &Avatar) -> Result<Vec<u8>> {
        let hash: [u8; 32] = picture
            .hash
            .as_slice()
            .try_into()
            .map_err(|_| Error::Protocol("picture hash: not a SHA3-256".to_owned()))?;
        self.expression_bytes(&hash)
    }
}

impl Member {
    /// The member's bio here, as the cache has it.
    #[must_use]
    pub fn bio(&self) -> Option<String> {
        self.data()?.bio
    }

    /// The member's banner here, as the cache has it.
    #[must_use]
    pub fn banner(&self) -> Option<Avatar> {
        self.data()?.banner
    }

    /// The banner's focus, 0 (top) – 100 (bottom); 50 when none is set.
    #[must_use]
    pub fn banner_focus(&self) -> u8 {
        self.data()
            .and_then(|d| d.banner_focus)
            .unwrap_or(BANNER_FOCUS_DEFAULT)
    }

    /// The banner's image bytes: from the image cache, or fetched by hash and cached.
    /// `Ok(None)` when the member has no banner.
    ///
    /// # Errors
    /// As [`Community::expression_bytes`].
    pub fn banner_bytes(&self) -> Result<Option<Vec<u8>>> {
        self.banner()
            .map(|b| self.community.picture_bytes(&b))
            .transpose()
    }

    /// Removes this member's bio, banner or both (`MANAGE_NICKNAMES`, above the member);
    /// `reason` goes in the audit log.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn reset_profile(
        &self,
        bio: bool,
        banner: bool,
        reason: Option<&str>,
    ) -> Result<MemberData> {
        let body = ProfileReset {
            member_id: self.id,
            bio,
            banner,
            reason: reason.map(str::to_owned),
        };
        let member: MemberData = self
            .community
            .client
            .command(self.community.id, None, body)?;
        self.community.keep_member(&member);
        Ok(member)
    }
}
