//! `openAttachment`'s wait: the host's offer accepted, then the file's stream taken and held with the attachment's promise handed to it, and its first chunk's length checked.

use std::rc::{Rc, Weak};

use simplex_client::engine::FileStream;
use simplex_client::types::model::ChatRef;
use wasm_bindgen::JsValue;
use zaun_community_protocol::command::object::Attachment;

use super::convert::{error, failure};
use super::reader::{RawAttachmentReader, rejection};
use super::shared::Shared;
use crate::error::Error;

type Offer = crossbeam_channel::Receiver<crate::Result<(i64, i64)>>;

/// The wait's own state. The stream, once taken, is held until a reader has it: one taken and
/// let go ends once every chunk is checked, which may be before the next poll. Dropped before
/// a reader has it (a failure, a timeout, the client closing, the host's refusal before the
/// wait began), the wait closes the stream its offer opened.
struct Opening {
    shared: Weak<Shared>,
    rx: Offer,
    a: Attachment,
    /// The host's chat (friend) and the message its offer made.
    at: Option<(i64, i64)>,
    stream: Option<FileStream>,
    /// A reader has the stream.
    handed: bool,
}

impl Opening {
    fn poll(&mut self) -> Option<Result<JsValue, JsValue>> {
        let got = self.step();
        self.handed = matches!(got, Some(Ok(_)));
        got
    }

    fn step(&mut self) -> Option<Result<JsValue, JsValue>> {
        match self.rx.try_recv() {
            Ok(Ok(got)) => self.at = Some(got),
            Ok(Err(e)) => return Some(Err(error(&e))),
            Err(crossbeam_channel::TryRecvError::Empty) => {}
            Err(crossbeam_channel::TryRecvError::Disconnected) if self.at.is_none() => {
                return Some(Err(error(&Error::Closed)));
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => {}
        }
        let (friend, item) = self.at?;
        let shared = self.shared.upgrade()?;
        if self.stream.is_none() {
            let stream = shared.sx.file_stream(ChatRef::Direct(friend), item)?;
            // The stream holds the attachment's promise itself, so a mismatch stops every read
            // even when nobody waits on `verified()`.
            match <[u8; 32]>::try_from(self.a.sha3_256.as_slice()) {
                Ok(hash) => stream.expect(self.a.size, hash),
                Err(_) => stream.refuse("the attachment's hash"),
            }
            self.stream = Some(stream);
        }
        let stream = self.stream.as_ref()?;
        if let Some(f) = stream.failure() {
            return Some(Err(rejection(&f)));
        }
        if stream.size()? != self.a.size {
            stream.refuse("the attachment's size");
            return Some(Err(failure(
                "mismatch",
                "the file's length is not the attachment's",
            )));
        }
        let stream = self.stream.take()?;
        Some(Ok(RawAttachmentReader::new(&shared, stream, &self.a).into()))
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if self.handed {
            return;
        }
        let at = self.at.or_else(|| self.rx.try_recv().ok()?.ok());
        let open = self.stream.take().or_else(|| {
            let (friend, item) = at?;
            (self.shared.upgrade()?.sx).file_stream(ChatRef::Direct(friend), item)
        });
        if let Some(stream) = open {
            stream.close();
        }
    }
}

/// Settles `openAttachment` once the file's stream is open and its first chunk told a length
/// that is the attachment's: first the message the host's offer made, then its stream.
pub(super) fn opened(
    shared: &Rc<Shared>,
    rx: Offer,
    a: Attachment,
) -> Box<dyn FnMut() -> Option<Result<JsValue, JsValue>>> {
    let mut opening = Opening {
        shared: Rc::downgrade(shared),
        rx,
        a,
        at: None,
        stream: None,
        handed: false,
    };
    Box::new(move || opening.poll())
}
