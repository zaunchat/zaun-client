//! SimpleX events reduced to what a Zaun connection needs, and frames sent as application data.

use simplex_client::client::SendHandle;
use simplex_client::{ChatRef, Client, Event as SxEvent};
pub(crate) use zaun_community_protocol::framing::app_data::{DATA_TAG, FALLBACK_TEXT, data, frame};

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
    /// The SimpleX client stopped.
    Exited,
    /// Anything else.
    Ignored,
}

/// Reduces one SimpleX event.
pub(crate) fn classify(event: SxEvent) -> Wire {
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
        SxEvent::Offline(offline) => Wire::Offline(offline),
        SxEvent::Raw(simplex_client::types::Event::Exited { .. }) => Wire::Exited,
        _ => Wire::Ignored,
    }
}

/// Sends one frame to `friend` as application data, which keeps no chat item on either side.
pub(crate) fn send_frame(
    client: &Client,
    friend: i64,
    text: &str,
) -> simplex_client::Result<SendHandle> {
    client.send_data(ChatRef::Direct(friend), DATA_TAG, data(text), FALLBACK_TEXT)
}
