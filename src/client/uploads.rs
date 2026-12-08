//! Files put up once for many friends: upload, send to a friend, delete.

use std::path::Path;

use super::error::Result;
use super::handle::Client;
use super::sending::SendHandle;
use crate::types::model::{ChatRef, ChunkPlan, SenderDescription};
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

    /// [`upload_file`](Self::upload_file) with chunks cut by `plan`: `ChunkPlan::Streaming`
    /// for audio and video read while they download.
    pub fn upload_file_planned(
        &self,
        name: &str,
        path: impl AsRef<Path>,
        plan: ChunkPlan,
    ) -> Result<()> {
        self.request(Request::UploadPlanned {
            name: name.to_owned(),
            path: path.as_ref().to_owned(),
            plan,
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

    /// Takes over, as upload `name`, a file another client put on the servers, from its
    /// `sender` description (`Request::AdoptUpload`): [`send_uploaded`](Self::send_uploaded)
    /// then sends it as `file_name` of `size` bytes, adding recipients on the servers, and
    /// [`delete_upload`](Self::delete_upload) deletes it. Usable until `expires` (epoch
    /// seconds) less two hours; told as `Event::Upload`.
    pub fn adopt_upload(
        &self,
        name: &str,
        sender: SenderDescription,
        file_name: &str,
        size: u64,
        expires: Option<i64>,
    ) -> Result<()> {
        self.request(Request::AdoptUpload {
            name: name.to_owned(),
            sender,
            file_name: file_name.to_owned(),
            size,
            expires,
        })
    }

    /// Forgets upload `name` without taking it off the servers (`Request::ReleaseUpload`); a
    /// ready one's sender description arrives as `Event::Upload` (`Released`).
    pub fn release_upload(&self, name: &str) -> Result<()> {
        self.request(Request::ReleaseUpload {
            name: name.to_owned(),
        })
    }
}
