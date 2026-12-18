//! Profiles between the user's record, `x.info` and the page (Types.hs `Profile`, `userProfileDirect`).

use crate::types::model::Picture;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::prefs::merge::{full, sent_to};
use super::records::{FriendRecord, UserRecord};
use crate::chat::compress::compress_to_limit;
use crate::chat::image::ImageData;
use crate::chat::limits::MAX_CONN_INFO_LENGTH_PQ;
use crate::chat::profile::Profile;
use crate::chat::{ChatEvent, ChatMessage, Result, parse_chat_messages};

/// The user's profile as sent: their preferences in full, the line about them, the picture.
#[must_use]
pub fn sent_profile(user: &UserRecord) -> Profile {
    let mut p = Profile::new(&user.name, "");
    p.preferences = Some(full(user.prefs.as_ref()));
    p.contact_link.clone_from(&user.contact_link);
    p.short_descr = Some(user.about.clone()).filter(|a| !a.is_empty());
    p.image = user.picture.as_ref().map(data_uri);
    p
}

/// Who the user is to whoever a new connection reaches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum As {
    /// The user's own profile.
    #[default]
    Own,
    /// A random name (incognito).
    Random,
    /// A name and picture the caller chose for this connection only.
    Persona(crate::types::model::Persona),
}

/// Who the user goes by on one connection, when not as themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worn {
    pub name: String,
    pub picture: Option<Picture>,
    pub label: Option<String>,
}

impl Worn {
    /// The user as whoever answers knows them.
    #[must_use]
    pub fn user(&self) -> UserRecord {
        incognito_user(&self.name, self.picture.as_ref())
    }
}

/// The incognito name, picture and label of `worn`, split for the records.
#[must_use]
pub fn split(worn: Option<Worn>) -> (Option<String>, Option<Picture>, Option<String>) {
    worn.map_or((None, None, None), |w| (Some(w.name), w.picture, w.label))
}

impl As {
    /// The incognito name and picture to record, or `None` for the user's own profile.
    ///
    /// # Errors
    /// No random name could be made (never expected), or a persona without a name.
    pub fn resolve(self) -> crate::engine::error::Result<Option<Worn>> {
        use crate::engine::error::{Code, fail};
        match self {
            Self::Own => Ok(None),
            Self::Random => crate::chat::random_profile::random_name()
                .map(|n| {
                    Some(Worn {
                        name: n,
                        picture: None,
                        label: None,
                    })
                })
                .ok_or_else(|| fail(Code::RequestFailed, "no random name")),
            Self::Persona(p) => {
                let name = p.name.trim();
                if name.is_empty() || name.chars().count() > 100 {
                    return Err(fail(
                        Code::RequestFailed,
                        "a persona needs a name of 1-100 characters",
                    ));
                }
                if let Some(pic) = &p.picture {
                    checked_picture(pic).map_err(|e| fail(Code::RequestFailed, e))?;
                }
                Ok(Some(Worn {
                    name: name.to_owned(),
                    picture: p.picture,
                    label: p.label,
                }))
            }
        }
    }
}

/// Who the user is to a friend met incognito: the random name (or a persona's name and
/// picture), the default preferences and no line about them (`generateRandomProfile`).
#[must_use]
pub fn incognito_user(name: &str, picture: Option<&Picture>) -> UserRecord {
    let mut u = UserRecord::named(name);
    u.picture = picture.cloned();
    u
}

/// The user as a friend knows them: themselves, or their incognito profile.
#[must_use]
pub fn user_for(user: &UserRecord, f: &FriendRecord) -> UserRecord {
    f.incognito.as_deref().map_or_else(
        || user.clone(),
        |n| incognito_user(n, f.incognito_picture.as_ref()),
    )
}

/// The profile as one friend is sent it: the user's timer for them in its preferences
/// (Types.hs `userProfileDirect` with `mergePreferences`, no fallback to a user-wide timer).
/// Incognito, the user's own preferences stay out too.
#[must_use]
pub fn sent_profile_to(user: &UserRecord, f: &FriendRecord) -> Profile {
    let user = &user_for(user, f);
    let mut p = sent_profile(user);
    p.preferences = Some(sent_to(user.prefs.as_ref(), f.my_prefs.as_ref()));
    p
}

/// The conn-info of a handshake: `x.info` without a message id, compressed to the PQ limit
/// (`compressConnInfo`), since every connection this engine makes is PQ.
pub fn conn_info(user: &UserRecord) -> Result<Vec<u8>> {
    let msg = ChatMessage::without_id(ChatEvent::Info {
        profile: sent_profile(user),
        member_key: None,
    });
    compress_to_limit(&msg.to_json()?, MAX_CONN_INFO_LENGTH_PQ)
}

/// The profile in a peer's conn-info (`x.info`, or `x.contact` through an address).
#[must_use]
pub fn received_profile(conn_info: &[u8]) -> Option<Profile> {
    parse_chat_messages(conn_info)
        .ok()?
        .into_iter()
        .find_map(|m| {
            if let ChatEvent::Info { profile, .. } | ChatEvent::Contact { profile, .. } = m.event {
                Some(profile)
            } else {
                None
            }
        })
}

fn data_uri(p: &Picture) -> ImageData {
    let kind = if p.mime == "image/png" { "png" } else { "jpg" };
    ImageData(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(&p.bytes)
    ))
}

pub use crate::limits::MAX_PICTURE_URI;
/// The longest URI read from a friend's profile; a real one travels in one message, so far shorter.
const MAX_PICTURE_URI_IN: usize = 32 * 1024;

/// Whether the user's picture is one a profile can carry; its length is checked with the profile.
pub fn checked_picture(p: &Picture) -> std::result::Result<(), &'static str> {
    let magic = |m: &[u8]| p.bytes.starts_with(m);
    if !(magic(b"\xff\xd8\xff") || magic(b"\x89PNG\r\n\x1a\n")) {
        return Err("not a JPEG or PNG");
    }
    Ok(())
}

/// A received `data:` URI as a picture; anything but a JPEG or PNG is dropped.
#[must_use]
pub fn picture_of(uri: &str) -> Option<Picture> {
    if uri.len() > MAX_PICTURE_URI_IN {
        return None;
    }
    let image = ImageData(uri.to_owned());
    let safe = image.safe();
    let (head, b64) = safe.split_once(";base64,")?;
    let mime = if head.ends_with("png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    Some(Picture {
        bytes: STANDARD.decode(b64.trim()).ok()?,
        mime: mime.to_owned(),
    })
}
