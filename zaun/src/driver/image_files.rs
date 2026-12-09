//! Big custom emoji and sticker images (specification §8.16): an `expression.fetch` answers an
//! image over `INLINE_MAX` in its `files` list, and the host sends it as a SimpleX file
//! captioned `zaun-expression:<sha3>`. Only an image this client asked for, with its size, is
//! accepted; its bytes reach the caller only once they hash to the name.

use std::path::Path;

use crossbeam_channel::Sender;
use simplex_client::{ChatRef, Request as SxRequest};
use zaun_community_protocol::avatar::ANIMATED_BYTES_MAX;
use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::expression::{STICKER_BYTES_MAX, parse_image_caption};
use zaun_community_protocol::ids::CommunityId;

use super::run::Driver;
use crate::error::{Error, Result};

/// The largest image `expression.fetch` serves: a sticker or an animated avatar. The bound
/// on a file offered for an image whose size the cache did not know.
const IMAGE_BYTES_MAX: u64 = if STICKER_BYTES_MAX > ANIMATED_BYTES_MAX {
    STICKER_BYTES_MAX
} else {
    ANIMATED_BYTES_MAX
};

/// A big image asked for, waiting for the host's file.
pub(crate) struct ImageWait {
    friend: i64,
    /// `None`: the cache did not know it; any size up to [`IMAGE_BYTES_MAX`].
    size: Option<u64>,
    /// The chat item, once the offer arrived and was accepted.
    item: Option<i64>,
    reply: Sender<Result<Vec<u8>>>,
}

impl Driver {
    pub(crate) fn expect_image(
        &mut self,
        community: CommunityId,
        sha3: [u8; 32],
        size: Option<u64>,
        reply: Sender<Result<Vec<u8>>>,
    ) {
        let friend = self
            .links
            .values()
            .find(|l| l.community == Some(community))
            .map(|l| l.friend);
        let Some(friend) = friend else {
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        };
        let wait = ImageWait {
            friend,
            size,
            item: None,
            reply,
        };
        self.images.insert(sha3, wait);
    }

    /// Accepts the host's offer of an image asked for; `true` when the caption named one.
    pub(super) fn image_offered(&mut self, friend: i64, item: i64, text: &str, size: u64) -> bool {
        let Some(sha3) = parse_image_caption(text) else {
            return false;
        };
        let Some(w) = self.images.get_mut(&sha3) else {
            return true;
        };
        let fits = w.size.map_or(size <= IMAGE_BYTES_MAX, |s| s == size);
        if w.friend != friend || w.item.is_some() || !fits {
            return true;
        }
        let chat = ChatRef::Direct(friend);
        match self.sx.request(SxRequest::ReceiveFile { chat, item }) {
            Ok(()) => w.item = Some(item),
            Err(e) => {
                if let Some(w) = self.images.remove(&sha3) {
                    let _ = w.reply.send(Err(Error::Simplex(e)));
                }
            }
        }
        true
    }

    fn image_of(&self, friend: i64, item: i64) -> Option<[u8; 32]> {
        self.images
            .iter()
            .find(|(_, w)| w.friend == friend && w.item == Some(item))
            .map(|(h, _)| *h)
    }

    /// An image's file arrived: its bytes, checked; `true` when it was an image's.
    pub(super) fn image_arrived(&mut self, friend: i64, item: i64, path: &Path) -> bool {
        let Some((sha3, w)) = self
            .image_of(friend, item)
            .and_then(|h| self.images.remove(&h).map(|w| (h, w)))
        else {
            return false;
        };
        let bytes = self.take_received(path);
        let checked = bytes
            .filter(|b| content_hash(b) == sha3 && w.size.is_none_or(|s| b.len() as u64 == s))
            .ok_or(Error::Transfer("the image does not match its hash"));
        let _ = w.reply.send(checked);
        true
    }

    /// An image's file failed; `true` when it was an image's.
    pub(super) fn image_failed(&mut self, friend: i64, item: i64) -> bool {
        let Some(w) = self
            .image_of(friend, item)
            .and_then(|h| self.images.remove(&h))
        else {
            return false;
        };
        let _ = w.reply.send(Err(Error::Transfer("the download failed")));
        true
    }

    /// A received file's bytes, the file itself removed.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::unused_self, reason = "the WebAssembly build needs the client")]
    fn take_received(&self, path: &Path) -> Option<Vec<u8>> {
        let bytes = std::fs::read(path).ok();
        let _ = std::fs::remove_file(path);
        bytes
    }

    #[cfg(target_arch = "wasm32")]
    fn take_received(&self, path: &Path) -> Option<Vec<u8>> {
        self.sx.0.files_take(path).map(|(_, bytes)| bytes)
    }
}
