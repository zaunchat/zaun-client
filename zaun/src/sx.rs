//! The SimpleX client underneath, as the driver uses it: the native client with its own
//! threads, or the WebAssembly runtime's client in the same module, driven by its timer.

#[cfg(not(target_arch = "wasm32"))]
mod imp {

    use crate::wire::{DATA_TAG, FALLBACK_TEXT, data};

    pub(crate) type Sx = simplex_client::Client;
    pub(crate) type SxError = simplex_client::Error;
    pub(crate) type WallClock = simplex_client::engine::SystemClock;

    /// Whether the friend `id` is connected; `None` when the chat list has no such friend.
    pub(crate) fn friend_ready(sx: &Sx, id: i64) -> Option<bool> {
        sx.friend(id).map(|f| f.ready())
    }

    /// Whether the friend `id`'s connection has post-quantum both ways.
    pub(crate) fn friend_pq(sx: &Sx, id: i64) -> Option<bool> {
        sx.friend(id).map(|f| f.info().pq)
    }

    /// The application's label of friend `id` (`Persona::label`).
    pub(crate) fn friend_label(sx: &Sx, id: i64) -> Option<String> {
        sx.friend(id).and_then(|f| f.info().label.clone())
    }

    /// Sends frames to `friend` in order as application data, which keeps no chat item on
    /// either side, packed into as few SimpleX messages as they fit.
    pub(crate) fn send_frames(sx: &Sx, friend: i64, texts: &[String]) -> Result<(), SxError> {
        let items = texts.iter().map(|t| data(t)).collect();
        sx.send_data_batch(friend, DATA_TAG, items, FALLBACK_TEXT)
            .map(drop)
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod imp {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use simplex_client::types::Request;

    use crate::wire::{DATA_TAG, FALLBACK_TEXT, data};

    pub(crate) type WallClock = simplex_client::wasm::JsClock;

    /// The SimpleX runtime's client in this module, and the requests the driver made for it.
    /// They wait in `outbox` until the driver is no longer borrowed: handing one over can run
    /// JS handlers at once, and those may call the client back.
    pub(crate) struct Sx(
        pub(crate) simplex_client::wasm::Client,
        pub(crate) Rc<RefCell<VecDeque<Request>>>,
    );

    impl Clone for Sx {
        fn clone(&self) -> Self {
            Self(self.0.handle(), Rc::clone(&self.1))
        }
    }

    impl std::fmt::Debug for Sx {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Sx")
        }
    }

    /// Why the SimpleX runtime refused a request: it is closed.
    #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
    #[error("the SimpleX client is closed")]
    pub struct SimplexClosed;

    pub(crate) type SxError = SimplexClosed;

    impl Sx {
        /// Queues `request`; the run sends it once the driver is done.
        #[allow(clippy::unnecessary_wraps, reason = "the native client's signature")]
        pub(crate) fn request(&self, request: Request) -> Result<(), SxError> {
            self.1.borrow_mut().push_back(request);
            Ok(())
        }

        pub(crate) fn connect_new_incognito(&self, link: &str) -> Result<(), SxError> {
            self.request(Request::ConnectNewIncognito(link.to_owned()))
        }

        pub(crate) fn remove_friend(&self, friend: i64) -> Result<(), SxError> {
            self.request(Request::RemoveFriend(friend))
        }
    }

    pub(crate) fn friend_ready(sx: &Sx, id: i64) -> Option<bool> {
        sx.0.known_friend(id).map(|f| f.ready)
    }

    pub(crate) fn friend_pq(sx: &Sx, id: i64) -> Option<bool> {
        sx.0.known_friend(id).map(|f| f.pq)
    }

    pub(crate) fn friend_label(sx: &Sx, id: i64) -> Option<String> {
        sx.0.known_friend(id).and_then(|f| f.label)
    }

    pub(crate) fn send_frames(sx: &Sx, friend: i64, texts: &[String]) -> Result<(), SxError> {
        sx.request(Request::SendDataBatch {
            friend,
            tag: DATA_TAG.to_owned(),
            items: texts.iter().map(|t| data(t)).collect(),
            fallback_text: FALLBACK_TEXT.to_owned(),
        })
    }
}

pub(crate) use imp::*;
