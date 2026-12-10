//! SimpleX events reduced to what a Zaun connection needs, and frames sent as application data.

use std::path::PathBuf;

use simplex_client::types::model::UploadState;
use simplex_client::{ChatMessage, ChatRef, FileState, MessageBody};
pub(crate) use zaun_community_protocol::framing::app_data::{DATA_TAG, FALLBACK_TEXT, data, frame};

/// What every relay upload's name starts with: only those uploads reach the driver, so one
/// the application makes through the SimpleX client is never touched.
pub(crate) const RELAY_PREFIX: &str = "zaun-relay/";

/// A SimpleX event as the driver sees it. Ids are SimpleX friend ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wire {
    /// A friend finished connecting; `true` when its ratchet has post-quantum on both ways.
    Opened(i64, bool),
    /// A friend changed; its post-quantum state now.
    Changed(i64, bool),
    /// A frame from a friend.
    Frame(i64, String),
    /// A friend was removed by either side.
    Closed(i64),
    /// No relay is reachable (`true`), or one is again.
    Offline(bool),
    /// A friend offers a file (`item` is its chat item).
    FileOffered {
        friend: i64,
        item: i64,
        caption: String,
        size: u64,
    },
    /// A file this client asked to receive arrived at `path`.
    FileArrived {
        friend: i64,
        item: i64,
        path: PathBuf,
    },
    /// Part of a file this client is receiving arrived.
    FileProgress { friend: i64, item: i64, percent: u8 },
    /// What became of relay upload `name`.
    Upload { name: String, state: UploadState },
    /// How far relay upload `name` got: `sent` of its `total` encrypted bytes.
    UploadProgress { name: String, sent: u64, total: u64 },
    /// Part of a file this client sends a friend went up: `percent` of its `size`.
    FileSendProgress {
        friend: i64,
        caption: String,
        percent: u8,
        size: u64,
    },
    /// A file this client was receiving failed or was cancelled.
    FileFailed { friend: i64, item: i64 },
    /// A file this client sent finished uploading (`ok`), or failed.
    FileSendEnded {
        friend: i64,
        caption: String,
        ok: bool,
    },
    /// SimpleX told a friend's ratchet re-sync state (a notice in their chat).
    Sync(i64, simplex_client::types::model::SyncStatus),
    /// A friend's message did not decrypt (a notice in their chat).
    Undecryptable(i64),
    /// SimpleX refused or failed a request, in its words.
    Refused(String),
    /// The SimpleX client stopped.
    Exited,
    /// Anything else.
    Ignored,
}

/// Reduces one SimpleX event.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn classify(event: simplex_client::Event) -> Wire {
    use simplex_client::Event as SxEvent;
    match event {
        SxEvent::FriendAdd(f) => Wire::Opened(f.id(), f.info().pq),
        SxEvent::FriendUpdate(f) => Wire::Changed(f.id(), f.info().pq),
        SxEvent::FriendRemove(f) => Wire::Closed(f.id()),
        SxEvent::Data {
            chat: ChatRef::Direct(id),
            member: None,
            tag,
            json,
        } => frame(&tag, &json).map_or(Wire::Ignored, |text| Wire::Frame(id, text.to_owned())),
        SxEvent::Message(m) => notice(m.info()).unwrap_or_else(|| offered(m.info())),
        SxEvent::MessageUpdate(m) => notice(m.info()).unwrap_or_else(|| file_update(m.info())),
        SxEvent::Raw(simplex_client::types::Event::Failed {
            request, detail, ..
        }) => Wire::Refused(format!("{request:?}: {detail}")),
        SxEvent::Offline(offline) => Wire::Offline(offline),
        SxEvent::Raw(simplex_client::types::Event::Exited { .. }) => Wire::Exited,
        SxEvent::Raw(simplex_client::types::Event::Upload { name, state }) => upload(name, state),
        SxEvent::Raw(simplex_client::types::Event::UploadProgress { name, sent, total }) => {
            upload_progress(name, sent, total)
        }
        _ => Wire::Ignored,
    }
}

/// Reduces one thing the WebAssembly runtime heard, as [`classify`] reduces an event.
#[cfg(target_arch = "wasm32")]
pub(crate) fn heard(h: simplex_client::wasm::Heard) -> Wire {
    use simplex_client::wasm::Heard;
    match h {
        Heard::FriendAdd(f) => Wire::Opened(f.id, f.pq),
        Heard::FriendUpdate(f) => Wire::Changed(f.id, f.pq),
        Heard::FriendRemove(f) => Wire::Closed(f.id),
        Heard::Data {
            chat: ChatRef::Direct(id),
            member: None,
            tag,
            json,
        } => frame(&tag, &json).map_or(Wire::Ignored, |text| Wire::Frame(id, text.to_owned())),
        Heard::Message(m) => notice(&m).unwrap_or_else(|| offered(&m)),
        Heard::MessageUpdate(m) => notice(&m).unwrap_or_else(|| file_update(&m)),
        Heard::Failed { request, detail } => Wire::Refused(format!("{request:?}: {detail}")),
        Heard::Offline(offline) => Wire::Offline(offline),
        Heard::Exited => Wire::Exited,
        Heard::Upload { name, state } => upload(name, state),
        Heard::UploadProgress { name, sent, total } => upload_progress(name, sent, total),
        Heard::Data { .. } | Heard::Ready => Wire::Ignored,
    }
}

/// A relay upload's news; any other upload's is the application's own.
fn upload(name: String, state: UploadState) -> Wire {
    if name.starts_with(RELAY_PREFIX) {
        Wire::Upload { name, state }
    } else {
        Wire::Ignored
    }
}

/// A relay upload's progress; any other upload's is the application's own.
fn upload_progress(name: String, sent: u64, total: u64) -> Wire {
    if name.starts_with(RELAY_PREFIX) {
        Wire::UploadProgress { name, sent, total }
    } else {
        Wire::Ignored
    }
}

/// The friend and file of a direct-chat file message.
fn direct_file(info: &ChatMessage) -> Option<(i64, &simplex_client::Media)> {
    let ChatRef::Direct(friend) = info.chat else {
        return None;
    };
    match &info.body {
        MessageBody::File(media) => Some((friend, media)),
        _ => None,
    }
}

/// A connection notice in a friend's chat: a ratchet re-sync state, or a message that did not
/// decrypt.
fn notice(info: &ChatMessage) -> Option<Wire> {
    use simplex_client::types::model::ChatNotice;
    let ChatRef::Direct(friend) = info.chat else {
        return None;
    };
    match &info.body {
        MessageBody::Notice(ChatNotice::RatchetSync { status, .. }) => {
            Some(Wire::Sync(friend, *status))
        }
        MessageBody::Notice(ChatNotice::DecryptionError { .. }) => {
            Some(Wire::Undecryptable(friend))
        }
        _ => None,
    }
}

fn offered(info: &ChatMessage) -> Wire {
    match direct_file(info) {
        Some((friend, media)) if !info.mine() && media.state == FileState::Offered => {
            Wire::FileOffered {
                friend,
                item: info.id,
                caption: media.caption.clone(),
                size: media.size,
            }
        }
        _ => Wire::Ignored,
    }
}

fn file_update(info: &ChatMessage) -> Wire {
    let Some((friend, media)) = direct_file(info) else {
        return Wire::Ignored;
    };
    let item = info.id;
    match (&media.state, info.mine()) {
        (FileState::Sent, true) => Wire::FileSendEnded {
            friend,
            caption: media.caption.clone(),
            ok: true,
        },
        (FileState::Failed | FileState::Cancelled, true) => Wire::FileSendEnded {
            friend,
            caption: media.caption.clone(),
            ok: false,
        },
        (FileState::Received(path), false) => Wire::FileArrived {
            friend,
            item,
            path: path.clone(),
        },
        (FileState::Failed | FileState::Cancelled, false) => Wire::FileFailed { friend, item },
        (FileState::Sending { percent }, true) => Wire::FileSendProgress {
            friend,
            caption: media.caption.clone(),
            percent: *percent,
            size: media.size,
        },
        (FileState::Receiving { percent }, false) => Wire::FileProgress {
            friend,
            item,
            percent: *percent,
        },
        _ => Wire::Ignored,
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
