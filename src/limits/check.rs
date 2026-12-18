//! The rules a request can be held to before the engine looks anything up: what the official client refuses on sight.

use crate::types::model::ChatRef;
use crate::types::{ErrorCode, Request};

use super::{MAX_ENCODED_MSG_LENGTH, MAX_SENT_MENTIONS, is_valid_name, json_len, wire_reaction};

/// Why a request breaks a limit: one of the limit codes, and words for a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: ErrorCode,
    pub detail: String,
}

fn refuse(code: ErrorCode, detail: impl Into<String>) -> Result<(), Refusal> {
    Err(Refusal {
        code,
        detail: detail.into(),
    })
}

/// A message's text alone longer than a whole message may be (`SELargeMsg`); the engine
/// checks the message as sent.
fn text_fits(text: &str) -> Result<(), Refusal> {
    if json_len(text) > MAX_ENCODED_MSG_LENGTH {
        return refuse(ErrorCode::TextTooLong, "message too large");
    }
    Ok(())
}

/// Most bytes in the caller's name for a file put up once (`Request::UploadFile`).
pub const MAX_UPLOAD_NAME: usize = 128;

fn upload_name(name: &str) -> Result<(), Refusal> {
    if name.is_empty() || name.len() > MAX_UPLOAD_NAME {
        return refuse(
            ErrorCode::RequestFailed,
            "an upload's name is 1 to 128 bytes",
        );
    }
    Ok(())
}

/// Checks what a request carries against the limits that need no state: the reaction set,
/// text size, the mention count in a group and a new group's name (trimmed, as the engine
/// keeps it). The engine checks the rest (roles, preferences, the reactions already given,
/// the edit window, file sizes, a changed display name or bio) when it handles the request.
pub fn check(request: &Request) -> Result<(), Refusal> {
    match request {
        Request::Tagged { request, .. } => check(request),
        Request::React { emoji, .. } => {
            if wire_reaction(emoji).is_none() {
                return refuse(
                    ErrorCode::ReactionNotAllowed,
                    format!("not one of the reactions: {emoji}"),
                );
            }
            Ok(())
        }
        Request::Send {
            chat,
            text,
            mentions,
            ..
        } => {
            if matches!(chat, ChatRef::Group(_)) && mentions.len() > MAX_SENT_MENTIONS {
                return refuse(ErrorCode::TooManyMentions, "more than 3 mentions");
            }
            text_fits(text)
        }
        Request::SendData {
            tag,
            json,
            fallback_text,
            ..
        }
        | Request::SendSignedData {
            tag,
            json,
            fallback_text,
            ..
        } => {
            if let Some(why) = crate::chat::app_data::refusal(tag, json) {
                return refuse(ErrorCode::RequestFailed, why);
            }
            text_fits(fallback_text)
        }
        Request::SendDataBatch {
            tag,
            items,
            fallback_text,
            ..
        } => {
            if let Some(why) = items
                .iter()
                .find_map(|json| crate::chat::app_data::refusal(tag, json))
            {
                return refuse(ErrorCode::RequestFailed, why);
            }
            text_fits(fallback_text)
        }
        Request::UploadFile { name, .. }
        | Request::UploadPlanned { name, .. }
        | Request::DeleteUpload { name }
        | Request::AdoptUpload { name, .. }
        | Request::ReleaseUpload { name } => upload_name(name),
        Request::SendUploaded { name, text, .. } => {
            upload_name(name)?;
            text_fits(text)
        }
        Request::Edit { text, .. }
        | Request::SendFile { text, .. }
        | Request::SendLink { text, .. }
        | Request::SendLive { text, .. }
        | Request::SetAddressSettings {
            auto_reply: Some(text),
            ..
        }
        | Request::UpdateLive { text, .. } => text_fits(text),
        Request::NewGroup(name)
        | Request::NewChannel(name)
        | Request::SetGroupProfile { name, .. } => {
            if !is_valid_name(name.trim()) {
                return refuse(
                    ErrorCode::InvalidName,
                    format!("not a valid name: {name:?}"),
                );
            }
            Ok(())
        }
        Request::SetProfile(_)
        | Request::SetPicture(_)
        | Request::SetGroupPicture { .. }
        | Request::CreateInvite
        | Request::CreateIncognitoInvite
        | Request::ConnectIncognito(_)
        | Request::AcceptIncognito(_)
        | Request::Connect(_)
        | Request::ConnectNew(_)
        | Request::ConnectNewIncognito(_)
        | Request::CreateInviteAs(_)
        | Request::ConnectNewAs { .. }
        | Request::AcceptAs { .. }
        | Request::Accept(_)
        | Request::Reject(_)
        | Request::CreateAddress
        | Request::DeleteAddress
        | Request::ReceiveFile { .. }
        | Request::StreamFile { .. }
        | Request::CancelFile { .. }
        | Request::OpenFile { .. }
        | Request::LocateFile { .. }
        | Request::CreateGroupLink(_)
        | Request::DeleteGroupLink(_)
        | Request::Delete { .. }
        | Request::SetMuted { .. }
        | Request::SetTimer { .. }
        | Request::SetPrefs { .. }
        | Request::SetMemberRole { .. }
        | Request::BlockMemberForAll { .. }
        | Request::RemoveMember { .. }
        | Request::DeleteGroup(_)
        | Request::SetGroupPrefs { .. }
        | Request::Moderate { .. }
        | Request::DeleteForMe { .. }
        | Request::ClearChat(_)
        | Request::MarkReadUpTo { .. }
        | Request::SetUnreadMark { .. }
        | Request::SetAlias { .. }
        | Request::SetMessageTtl { .. }
        | Request::Forward { .. }
        | Request::ContactMember { .. }
        | Request::SyncRatchet { .. }
        | Request::ShareAddress(_)
        | Request::SetAddressSettings {
            auto_reply: None, ..
        }
        | Request::SetBlocked { .. }
        | Request::SetMemberBlocked { .. }
        | Request::ShowCode(_)
        | Request::Verify { .. }
        | Request::Members(_)
        | Request::MarkRead(_)
        | Request::History { .. }
        | Request::Refresh
        | Request::Reconnect
        | Request::SetChatRelays(_)
        | Request::TestChatRelay(_)
        | Request::AddChannelRelays { .. }
        | Request::AddMember { .. }
        | Request::JoinGroup(_)
        | Request::LeaveGroup(_)
        | Request::RemoveFriend(_)
        | Request::Call(_)
        | Request::Stream(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests;
