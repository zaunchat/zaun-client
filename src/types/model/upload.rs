//! What became of a file put up once with `Request::UploadFile`, told against its name.

use serde::{Deserialize, Serialize};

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
}
