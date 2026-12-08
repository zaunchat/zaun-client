//! An upload's progress for the JS that asked (`onProgress` in `upload`'s options): the driver's latest bytes, told on each run as bytes of the file.

use crossbeam_channel::{Receiver, TryRecvError};
use wasm_bindgen::JsValue;

use super::shared::{Shared, web_error};
use crate::driver::UploadProgress;
use crate::upload::sent_of;

/// A JS callback waiting for an upload's progress.
pub(super) struct Watch {
    told: Receiver<(u64, u64)>,
    call: js_sys::Function,
    /// The file's own size, which JS knows the file by.
    size: u64,
}

/// A number JS holds exactly: attachments are at most 1 GiB.
#[allow(clippy::cast_precision_loss, reason = "attachments are at most 1 GiB")]
fn number(n: u64) -> JsValue {
    JsValue::from_f64(n as f64)
}

impl Shared {
    /// Where the driver tells upload progress, for `call` with bytes of a file of `size`;
    /// `None` when nobody asked.
    pub(super) fn watch_upload(
        &self,
        call: Option<js_sys::Function>,
        size: u64,
    ) -> Option<UploadProgress> {
        let call = call?;
        let (tx, told) = crossbeam_channel::unbounded();
        self.uploads.borrow_mut().push(Watch { told, call, size });
        Some(tx)
    }

    /// Calls each watcher once with its upload's latest progress; a watcher whose upload the
    /// driver let go of (answered, failed, given up) leaves.
    pub(super) fn tell_progress(&self) {
        let mut calls = Vec::new();
        self.uploads.borrow_mut().retain(|w| {
            let mut last = None;
            let open = loop {
                match w.told.try_recv() {
                    Ok(p) => last = Some(p),
                    Err(TryRecvError::Empty) => break true,
                    Err(TryRecvError::Disconnected) => break false,
                }
            };
            if let Some((sent, total)) = last {
                calls.push((w.call.clone(), sent_of(sent, total, w.size), w.size));
            }
            open
        });
        for (call, sent, size) in calls {
            if let Err(e) = call.call2(&JsValue::NULL, &number(sent), &number(size)) {
                web_error("zaun-client: an upload's onProgress threw", &e);
            }
        }
    }
}
