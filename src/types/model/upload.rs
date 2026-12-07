//! What became of a file put up once with `Request::UploadFile`, told against its name.

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c", rename_all = "snake_case")]
pub enum UploadState {
    /// Up on the servers; `SendUploaded` sends it without uploading again. `expires` is when
    /// the servers may drop it, epoch seconds, when they say.
    Ready { expires: Option<i64> },
    /// It did not go up, or the servers no longer have it; `UploadFile` makes it again.
    Failed { detail: String },
    /// Taken off the servers and forgotten (`Request::DeleteUpload`).
    Deleted,
    /// Forgotten here and left on the servers (`Request::ReleaseUpload`): `sender` adds
    /// recipients and deletes the file, so whoever holds it now owns the upload.
    Released {
        sender: SenderDescription,
        expires: Option<i64>,
    },
}

/// The sender's description of a file on the XFTP servers: its keys add recipients and delete
/// the file. Never printed, and wiped when dropped.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SenderDescription(String);

impl SenderDescription {
    #[must_use]
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The description's YAML.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SenderDescription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SenderDescription(..)")
    }
}

impl Drop for SenderDescription {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
