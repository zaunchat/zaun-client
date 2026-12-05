//! An attachment read while it downloads (`openAttachment`): reads at any offset from chunks each checked against the file's description, and the whole-file verdict (size and SHA3-256 against the attachment's) once every chunk went through.
//!
//! What a read returns is the plaintext of ciphertext chunks whose SHA-256 the host's file
//! description named; the description came over the same post-quantum connection, from the same
//! host that vouches for the attachment's `sha3_256`. A file server or the network cannot change
//! a byte without a SHA-256 second preimage. The attachment's own hash (and XFTP's whole-file
//! digest and tag) can only be checked once every chunk was read in order: `verified()` settles
//! then, and a failure there fails every read after it.

use std::rc::{Rc, Weak};

use simplex_client::engine::FileStream;
use simplex_client::types::model::ChatRef;
use simplex_client::xftp::Failure;
use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::object::Attachment;
use zaun_community_protocol::ids::AttachmentId;

use super::convert::{error, failure};
use super::shared::Shared;
use crate::driver::Request;
use crate::error::Error;

/// A failure as JS sees it: `mismatch` when a check failed, `closed` once closed, else `transfer`.
fn rejection(f: &Failure) -> JsValue {
    let code = if f.integrity {
        "mismatch"
    } else if f.detail == simplex_client::xftp::XftpError::Cancelled.to_string() {
        "closed"
    } else {
        "transfer"
    };
    failure(code, &f.detail)
}

fn aborted(signal: &JsValue) -> bool {
    !signal.is_undefined()
        && !signal.is_null()
        && js_sys::Reflect::get(signal, &"aborted".into()).is_ok_and(|a| a.is_truthy())
}

/// What `openAttachment` resolves with.
#[wasm_bindgen]
pub struct RawAttachmentReader {
    shared: Weak<Shared>,
    stream: FileStream,
    id: AttachmentId,
    size: u64,
    sha3_256: Vec<u8>,
    name: String,
    mime: String,
}

impl RawAttachmentReader {
    pub(super) fn new(shared: &Rc<Shared>, stream: FileStream, a: &Attachment) -> Self {
        Self {
            shared: Rc::downgrade(shared),
            stream,
            id: a.attachment_id,
            size: a.size,
            sha3_256: a.sha3_256.clone(),
            name: crate::files::safe_name(&a.name),
            mime: a.mime.clone(),
        }
    }

    fn watch(
        &self,
        poll: Box<dyn FnMut() -> Option<Result<JsValue, JsValue>>>,
        what: &'static str,
    ) -> js_sys::Promise {
        match self.shared.upgrade() {
            Some(s) => s.watch(poll, s.transfer_timeout_ms, what),
            None => js_sys::Promise::reject(&error(&Error::Closed)),
        }
    }
}

#[wasm_bindgen]
impl RawAttachmentReader {
    /// The attachment's size in bytes; the file's own was checked against it.
    #[wasm_bindgen(getter)]
    #[allow(clippy::cast_precision_loss, reason = "attachments are at most 1 GiB")]
    pub fn size(&self) -> f64 {
        self.size as f64
    }

    /// The attachment's name, made safe.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// The media type the attachment declares (unchecked: the sender's word).
    #[wasm_bindgen(getter)]
    pub fn mime(&self) -> String {
        self.mime.clone()
    }

    /// Encrypted bytes fetched so far (again after an eviction too), and of the whole file.
    #[allow(clippy::cast_precision_loss, reason = "attachments are at most 1 GiB")]
    #[wasm_bindgen(unchecked_return_type = "{ fetched: number, total: number }")]
    pub fn progress(&self) -> JsValue {
        let (fetched, total) = self.stream.progress();
        super::convert::to_js(&serde_json::json!({ "fetched": fetched, "total": total }))
    }

    /// Up to `length` bytes from `offset`: fewer when the range runs past what is downloaded,
    /// none at the end. It waits for the first chunk the range needs, fetched before anything
    /// else. `signal` (an `AbortSignal`) gives the read up: it rejects with `aborted`. Rejects
    /// with `mismatch` once a check failed, `closed` once closed.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "whole, non-negative byte counts"
    )]
    #[wasm_bindgen(unchecked_return_type = "Promise<Uint8Array>")]
    pub fn read(
        &self,
        offset: f64,
        length: f64,
        #[wasm_bindgen(unchecked_optional_param_type = "AbortSignal")] signal: Option<JsValue>,
    ) -> js_sys::Promise {
        if !(offset.is_finite() && length.is_finite() && offset >= 0.0 && length >= 0.0) {
            return js_sys::Promise::reject(&failure("bad_argument", "not a byte range"));
        }
        let (offset, length) = (offset as u64, length as u64);
        let stream = self.stream.clone();
        let signal = signal.unwrap_or(JsValue::UNDEFINED);
        let poll = Box::new(move || {
            if aborted(&signal) {
                stream.release(offset);
                return Some(Err(failure("aborted", "the read was given up")));
            }
            match stream.read(offset, length) {
                Ok(Some(bytes)) => Some(Ok(js_sys::Uint8Array::from(bytes.as_slice()).into())),
                Ok(None) => None,
                Err(f) => Some(Err(rejection(&f))),
            }
        });
        self.watch(poll, "a read of the attachment")
    }

    /// Resolves once every chunk went through the whole-file checks and the file's size and
    /// SHA3-256 are the attachment's; rejects with `mismatch` (and fails every read after it)
    /// when they are not, or with why the download stopped.
    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn verified(&self) -> js_sys::Promise {
        let stream = self.stream.clone();
        let (size, hash) = (self.size, self.sha3_256.clone());
        let poll = Box::new(move || match stream.verdict() {
            Some(Ok(c)) if c.size == size && c.sha3_256.as_slice() == hash.as_slice() => {
                Some(Ok(JsValue::UNDEFINED))
            }
            Some(Ok(_)) => {
                stream.refuse("the attachment's size and hash");
                Some(Err(failure(
                    "mismatch",
                    "the file does not match the attachment's size and hash",
                )))
            }
            Some(Err(f)) => Some(Err(rejection(&f))),
            None => stream.failure().map(|f| Err(rejection(&f))),
        });
        self.watch(poll, "the attachment's checks")
    }

    /// Stops the download; reads waiting or after reject with `closed`.
    pub fn close(&self) {
        self.stream.close();
        if let Some(s) = self.shared.upgrade() {
            s.tell_driver(Request::Forget(self.id));
        }
    }
}

impl Drop for RawAttachmentReader {
    fn drop(&mut self) {
        self.stream.close();
    }
}

/// Settles `openAttachment` once the file's stream is open and its first chunk told a length
/// that is the attachment's: first the message the host's offer made (`at`), then its stream.
pub(super) fn opened(
    shared: &Rc<Shared>,
    rx: crossbeam_channel::Receiver<crate::Result<(i64, i64)>>,
    a: Attachment,
) -> Box<dyn FnMut() -> Option<Result<JsValue, JsValue>>> {
    let weak = Rc::downgrade(shared);
    let mut at: Option<(i64, i64)> = None;
    Box::new(move || {
        match rx.try_recv() {
            Ok(Ok(got)) => at = Some(got),
            Ok(Err(e)) => return Some(Err(error(&e))),
            Err(crossbeam_channel::TryRecvError::Empty) => {}
            Err(crossbeam_channel::TryRecvError::Disconnected) if at.is_none() => {
                return Some(Err(error(&Error::Closed)));
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => {}
        }
        let (friend, item) = at?;
        let shared = weak.upgrade()?;
        let stream = shared.sx.file_stream(ChatRef::Direct(friend), item)?;
        if let Some(f) = stream.failure() {
            return Some(Err(rejection(&f)));
        }
        match stream.size()? {
            n if n == a.size => Some(Ok(RawAttachmentReader::new(&shared, stream, &a).into())),
            _ => {
                stream.refuse("the attachment's size");
                Some(Err(failure(
                    "mismatch",
                    "the file's length is not the attachment's",
                )))
            }
        }
    })
}
