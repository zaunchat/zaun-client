//! Message embeds on this side: the hello's `embeds` capability, and the checks a message's
//! embeds pass before anything is uploaded or sent (specification §8.5).

use zaun_community_protocol::command::object::{Embed, check_embeds};
use zaun_community_protocol::ids::AttachmentId;

use crate::cache::CommunityData;
use crate::error::{Error, Result};

/// The capability a host lists in its welcome when it keeps embeds.
pub(crate) const EMBEDS: &str = "embeds";

/// What this client offers in `session.hello` besides the protocol's own (`frag`).
pub(crate) const CAPABILITIES: &[&str] = &[EMBEDS];

/// The protocol's state-free rules for `embeds`; with `attachments`, every picture must be
/// one of them.
///
/// # Errors
/// [`Error::Protocol`] naming the field and the rule.
pub(crate) fn check(embeds: &[Embed], attachments: Option<&[AttachmentId]>) -> Result<()> {
    check_embeds(embeds, attachments).map_err(|e| Error::Protocol(format!("embeds: {e}")))
}

/// Embeds go only to a host that said it keeps them: one without `embeds` would drop them and
/// post the rest of the message as if nothing were missing.
///
/// # Errors
/// [`Error::UnknownCommunity`] when `community` is not in the cache, [`Error::Unsupported`]
/// when its host's welcome did not list `embeds`.
pub(crate) fn allowed(community: Option<&CommunityData>, embeds: &[Embed]) -> Result<()> {
    if embeds.is_empty() {
        return Ok(());
    }
    match community {
        None => Err(Error::UnknownCommunity),
        Some(c) if c.supports(EMBEDS) => Ok(()),
        Some(_) => Err(Error::Unsupported("embeds")),
    }
}

/// Whether a file of media type `mime` can be an embed's picture: the host shows only images
/// that load nothing else, so `image/*` but not SVG.
#[must_use]
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_picture(mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    mime.starts_with("image/") && !mime.starts_with("image/svg")
}

#[cfg(test)]
mod tests {
    use zaun_community_protocol::command::object::{EmbedAuthor, EmbedField};
    use zaun_community_protocol::ids::{CommunityId, MemberId};

    use super::*;

    fn community(capabilities: &[&str]) -> CommunityData {
        let mut c = CommunityData::new(
            CommunityId::from_bytes([1; 32]),
            MemberId::from_bytes([2; 16]),
            false,
        );
        c.capabilities = capabilities.iter().map(|c| (*c).to_owned()).collect();
        c
    }

    fn titled(title: &str) -> Embed {
        Embed {
            title: Some(title.to_owned()),
            ..Embed::default()
        }
    }

    #[test]
    fn embeds_go_only_to_a_host_whose_welcome_listed_them() {
        let one = [titled("hi")];
        assert!(allowed(Some(&community(&["frag", "embeds"])), &one).is_ok());
        assert!(matches!(
            allowed(Some(&community(&["frag"])), &one),
            Err(Error::Unsupported("embeds"))
        ));
        assert!(matches!(
            allowed(Some(&community(&[])), &one),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(allowed(None, &one), Err(Error::UnknownCommunity)));
        // A message without embeds goes anywhere.
        assert!(allowed(Some(&community(&["frag"])), &[]).is_ok());
    }

    #[test]
    fn embeds_are_checked_by_the_protocols_rules() {
        assert!(check(&[titled("ok")], None).is_ok());
        assert!(matches!(
            check(&[Embed::default()], None),
            Err(Error::Protocol(_))
        ));
        assert!(check(&[titled(&"x".repeat(257))], None).is_err());
        let eleven: Vec<Embed> = (0..11).map(|i| titled(&i.to_string())).collect();
        assert!(check(&eleven, None).is_err());
        let link = Embed {
            url: Some("http://example.com".into()),
            ..titled("t")
        };
        assert!(check(&[link], None).is_err(), "https links only");
        let fields = Embed {
            fields: (0..26)
                .map(|i| EmbedField {
                    name: i.to_string(),
                    value: "v".into(),
                    inline: false,
                })
                .collect(),
            ..Embed::default()
        };
        assert!(check(&[fields], None).is_err());
        // A picture must be one of the message's attachments.
        let pictured = Embed {
            image: Some(AttachmentId::from_bytes([5; 16])),
            author: Some(EmbedAuthor {
                name: "a".into(),
                url: None,
                icon: None,
            }),
            ..Embed::default()
        };
        assert!(check(std::slice::from_ref(&pictured), None).is_ok());
        assert!(check(std::slice::from_ref(&pictured), Some(&[])).is_err());
        assert!(check(&[pictured], Some(&[AttachmentId::from_bytes([5; 16])])).is_ok());
    }

    #[test]
    fn only_images_that_load_nothing_else_are_pictures() {
        assert!(is_picture("image/png") && is_picture("IMAGE/JPEG") && is_picture("image/webp"));
        assert!(!is_picture("image/svg+xml"));
        assert!(!is_picture("application/octet-stream") && !is_picture("video/mp4"));
    }
}
