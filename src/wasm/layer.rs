//! For a Rust layer built into the same module (zaun-client): what it hears and how it acts,
//! without going through JS.
use std::path::{Path, PathBuf};
use std::rc::Rc;

use wasm_bindgen::JsValue;

use super::client::Client;
use super::convert::{closed, error};
use super::shared::Shared;
use crate::roster::Note;
use crate::store::StoreError;
use crate::types::model::{ChatMessage, ChatRef, Friend, FriendRequest, UploadState};
use crate::types::{Event, Request};

/// What a layer hears, in the order it happened, after the JS handlers of the same run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// The engine started and the chat list is loaded: what a layer saved can resume.
    Ready,
    FriendAdd(Friend),
    FriendRemove(Friend),
    /// Someone asked to connect through the user's address; answer with `Accept`,
    /// `AcceptAs` or `Reject`.
    Request(FriendRequest),
    /// The link of the invitation just made (`CreateInvite`, `CreateInviteAs`, …).
    Invite(String),
    /// The user's address, made or deleted.
    Address(Option<String>),
    /// Only for a client started with `rosterDeltas: true`.
    FriendUpdate(Friend),
    Message(ChatMessage),
    MessageUpdate(ChatMessage),
    /// Application data under one of the client's `dataTags`.
    Data {
        chat: ChatRef,
        member: Option<i64>,
        tag: String,
        json: serde_json::Map<String, serde_json::Value>,
    },
    Offline(bool),
    /// What became of a file put up once (`Request::UploadFile`, `ReleaseUpload`).
    Upload {
        name: String,
        state: UploadState,
    },
    /// How far a file put up once got: `sent` of its `total` encrypted bytes
    /// (`Event::UploadProgress`).
    UploadProgress {
        name: String,
        sent: u64,
        total: u64,
    },
    /// The engine refused or failed a request (`Event::Failed`), in its own words.
    Failed {
        request: crate::types::RequestKind,
        detail: String,
    },
    /// The engine stopped.
    Exited,
}

impl Heard {
    pub(super) fn of_note(note: &Note) -> Option<Self> {
        Some(match note {
            Note::Ready(_) => Self::Ready,
            Note::FriendAdd(f) => Self::FriendAdd(f.clone()),
            Note::FriendRemove(f) => Self::FriendRemove(f.clone()),
            Note::FriendUpdate(f) => Self::FriendUpdate(f.clone()),
            Note::Request(r) => Self::Request(r.clone()),
            Note::Message(m) => Self::Message(m.clone()),
            Note::MessageUpdate(m) => Self::MessageUpdate(m.clone()),
            Note::Data {
                chat,
                member,
                tag,
                json,
            } => Self::Data {
                chat: *chat,
                member: *member,
                tag: tag.clone(),
                json: json.clone(),
            },
            Note::Offline(o) => Self::Offline(*o),
            _ => return None,
        })
    }

    pub(super) fn of_event(e: &Event) -> Option<Self> {
        match e {
            Event::Exited { .. } => Some(Self::Exited),
            Event::Invite(link) => Some(Self::Invite(link.clone())),
            Event::Address(a) => Some(Self::Address(a.clone())),
            Event::Failed {
                request, detail, ..
            } => Some(Self::Failed {
                request: *request,
                detail: detail.clone(),
            }),
            Event::Upload { name, state } => Some(Self::Upload {
                name: name.clone(),
                state: state.clone(),
            }),
            Event::UploadProgress { name, sent, total } => Some(Self::UploadProgress {
                name: name.clone(),
                sent: *sent,
                total: *total,
            }),
            _ => None,
        }
    }
}

/// A layer's listener. It runs with nothing borrowed, so it may call the client back; the
/// requests it sends then run once it returns.
pub type Listener = Box<dyn FnMut(Heard)>;

impl Client {
    /// Another handle to this client, for a layer to keep. JS never sees it.
    #[doc(hidden)]
    #[must_use]
    pub fn handle(&self) -> Client {
        Client {
            shared: Rc::clone(&self.shared),
        }
    }

    /// Calls `listener` with what the client hears from now on.
    #[doc(hidden)]
    pub fn listen(&self, listener: Listener) {
        self.shared.layers.borrow_mut().push(listener);
        if let Some(core) = self.shared.core.borrow_mut().as_mut() {
            core.layered = true;
        }
    }

    /// Hands the engine `request`; it runs now, or after the run under way.
    ///
    /// # Errors
    /// `closed` once the client is closed.
    #[doc(hidden)]
    pub fn send(&self, request: Request) -> Result<(), JsValue> {
        self.shared.tell(request)
    }

    /// The friend `id` from the last chat list.
    #[doc(hidden)]
    #[must_use]
    pub fn known_friend(&self, id: i64) -> Option<Friend> {
        let core = self.shared.core.borrow();
        core.as_ref()?.roster.friends.get(&id).cloned()
    }

    /// The store's sealed key-value table, namespace `ns`: what a layer keeps there goes into
    /// `save` and `saveChanges` with the rest, and a write tells JS `change`.
    ///
    /// # Errors
    /// The store's error, or `closed` (as `StoreError::Invalid`).
    #[doc(hidden)]
    pub fn kv_get(&self, ns: &str, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        self.with_store(|s| s.get(ns, key))
    }

    /// See [`kv_get`](Self::kv_get).
    ///
    /// # Errors
    /// As [`kv_get`](Self::kv_get).
    #[doc(hidden)]
    pub fn kv_put(&self, ns: &str, key: &[u8], value: &[u8]) -> Result<(), StoreError> {
        self.with_store(|s| s.put(ns, key, value))?;
        self.shared.wake();
        Ok(())
    }

    /// See [`kv_get`](Self::kv_get).
    ///
    /// # Errors
    /// As [`kv_get`](Self::kv_get).
    #[doc(hidden)]
    pub fn kv_delete(&self, ns: &str, key: &[u8]) -> Result<(), StoreError> {
        self.with_store(|s| s.delete(ns, key))?;
        self.shared.wake();
        Ok(())
    }

    /// See [`kv_get`](Self::kv_get).
    ///
    /// # Errors
    /// As [`kv_get`](Self::kv_get).
    #[doc(hidden)]
    pub fn kv_keys(&self, ns: &str, prefix: &[u8]) -> Result<Vec<Vec<u8>>, StoreError> {
        self.with_store(|s| s.keys_with_prefix(ns, prefix))
    }

    /// Keeps `bytes` in the client's file memory under a path of their own, for a
    /// `SendFile` request to send.
    ///
    /// # Errors
    /// Too large for the file limit, too many files held, or `closed`.
    #[doc(hidden)]
    pub fn files_put(&self, name: &str, bytes: Vec<u8>) -> Result<PathBuf, JsValue> {
        let core = self.shared.core.try_borrow().map_err(|_| closed())?;
        let core = core.as_ref().ok_or_else(closed)?;
        (core.files.mem.put(name, bytes, false)).map_err(|e| error(e.code.name(), e.detail))
    }

    /// The name and bytes of a file in memory (one put there, or one received), which
    /// leave memory.
    #[doc(hidden)]
    #[must_use]
    pub fn files_take(&self, path: &Path) -> Option<(String, Vec<u8>)> {
        let core = self.shared.core.try_borrow().ok()?;
        core.as_ref()?.files.mem.take(path)
    }

    /// The stream of the file of message `item` in `chat`, read while it downloads, once
    /// `Request::StreamFile` opened it and until it is closed or fails. It waits for this
    /// call however late it comes (after the last chunk too); once taken, it ends when its
    /// checks are done and every handle is dropped, so a reader holds one until it is done.
    #[doc(hidden)]
    #[must_use]
    pub fn file_stream(&self, chat: ChatRef, item: i64) -> Option<crate::engine::FileStream> {
        let core = self.shared.core.try_borrow().ok()?;
        core.as_ref()?.files.stream(chat, item)
    }

    /// Runs `f` on the bytes of a file in memory, which stay there.
    #[doc(hidden)]
    pub fn files_with<R>(&self, path: &Path, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let core = self.shared.core.try_borrow().ok()?;
        core.as_ref()?.files.mem.with_bytes(path, f)
    }

    fn with_store<T>(
        &self,
        f: impl FnOnce(&mut crate::store::Store) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut core = self
            .shared
            .core
            .try_borrow_mut()
            .map_err(|_| StoreError::Invalid("the store is busy"))?;
        let core = core
            .as_mut()
            .ok_or(StoreError::Invalid("the client is closed"))?;
        f(&mut core.engine.store)
    }
}

impl Shared {
    /// Tells each layer what one run heard, with no borrow held.
    pub(super) fn tell_layers(&self, heard: Vec<Heard>) {
        if heard.is_empty() {
            return;
        }
        let mut layers = std::mem::take(&mut *self.layers.borrow_mut());
        for h in heard {
            for l in &mut layers {
                l(h.clone());
            }
        }
        let mut now = self.layers.borrow_mut();
        layers.append(&mut now);
        *now = layers;
    }

    /// A run soon, on the timer: one that writes outside a run gets its `change` told.
    pub(super) fn wake(&self) {
        if let Some(timer) = self.timer.borrow().as_ref() {
            timer.arm(0);
        }
    }
}
