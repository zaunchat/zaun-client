//! Files put up once for many friends: upload, send to a friend, delete.

use std::path::Path;

use super::error::Result;
use super::handle::Client;
use super::sending::SendHandle;
use crate::types::model::ChatRef;
use crate::types::{FileKind, Request};

impl Client {
    /// Puts a file from the client's folder on the file servers once, as `name`; what became
    /// of it arrives as `Event::Upload`. A usable upload of that name is kept.
    pub fn upload_file(&self, name: &str, path: impl AsRef<Path>) -> Result<()> {
        self.request(Request::UploadFile {
            name: name.to_owned(),
            path: path.as_ref().to_owned(),
        })
    }

    /// Sends upload `name` to a friend as an ordinary file message with `caption`, without
    /// uploading it again; its handle tells whether it was queued or refused.
    pub fn send_uploaded(&self, chat: ChatRef, name: &str, caption: &str) -> Result<SendHandle> {
        self.tagged(Request::SendUploaded {
            chat,
            name: name.to_owned(),
            kind: FileKind::File,
            preview: None,
            duration: None,
            text: caption.to_owned(),
        })
    }

    /// Takes upload `name` off the file servers and forgets it.
    pub fn delete_upload(&self, name: &str) -> Result<()> {
        self.request(Request::DeleteUpload {
            name: name.to_owned(),
        })
    }
}
