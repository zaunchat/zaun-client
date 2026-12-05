//! `openAttachment`'s wait: the host's offer accepted, then the file's stream open with the attachment's promise handed to it, and its first chunk's length checked.

use std::rc::Rc;

use simplex_client::types::model::ChatRef;
use wasm_bindgen::JsValue;
use zaun_community_protocol::command::object::Attachment;

use super::convert::{error, failure};
use super::reader::{RawAttachmentReader, rejection};
use super::shared::Shared;
use crate::error::Error;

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
        // The stream holds the attachment's promise itself, so a mismatch stops every read
        // even when nobody waits on `verified()`.
        match <[u8; 32]>::try_from(a.sha3_256.as_slice()) {
            Ok(hash) => stream.expect(a.size, hash),
            Err(_) => stream.refuse("the attachment's hash"),
        }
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
