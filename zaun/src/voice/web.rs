//! Voice in WebAssembly: the stay's rules, keys, policy and signals shared with the native
//! build, and the routes the driver hands the host's voice events through. The transport is
//! the browser's WebRTC (`wasm/voice.rs` and `js/voice.js`), or werift in Node.js and Bun
//! (`js/voice-node.mjs`), which plays Ogg Opus read here.

pub(crate) mod consent;
pub(crate) mod keys;
pub(crate) mod ogg;
pub(crate) mod policy;
pub(crate) mod signal;
pub(crate) mod stay;
pub(crate) mod video;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use zaun_community_protocol::event::Event as Catalogue;
use zaun_community_protocol::ids::CommunityId;

use stay::HostInput;
pub use stay::VoiceEvent;

/// The most host events kept for a voice session between two runs.
const QUEUE: usize = 1024;

/// The host's voice events waiting for each community's voice session, filled by the driver
/// and emptied after each of its runs.
pub(crate) type Routes = Arc<Mutex<BTreeMap<CommunityId, VecDeque<HostInput>>>>;

/// Queues a voice event, or a voice channel's `channel.updated` (its bitrate), for the
/// community's session. Returns whether the event is the session's alone (`voice.signal`,
/// `voice.keys`, `voice.keys.request`), so the application does not see it; with no session
/// those are dropped all the same.
pub(crate) fn route(routes: &Routes, community: CommunityId, event: &Catalogue) -> bool {
    let input = match event {
        Catalogue::VoiceJoined(j) => HostInput::Joined(j.participant.clone()),
        Catalogue::VoiceUpdated(u) => HostInput::Updated(u.participant.clone()),
        Catalogue::VoiceLeft(l) => HostInput::Left(*l),
        Catalogue::VoiceSignal(s) => HostInput::Signal(s.clone()),
        Catalogue::VoiceKeys(k) => HostInput::Keys(k.clone()),
        Catalogue::VoiceKeysRequest(r) => HostInput::KeysRequest(*r),
        Catalogue::ChannelUpdated(c) => match c.bitrate {
            Some(bps) => HostInput::Bitrate(c.channel_id, bps),
            None => return false,
        },
        _ => return false,
    };
    let private = matches!(
        input,
        HostInput::Signal(_) | HostInput::Keys(_) | HostInput::KeysRequest(_)
    );
    let mut map = routes.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(queue) = map.get_mut(&community)
        && queue.len() < QUEUE
    {
        queue.push_back(input);
    }
    private
}

/// Ends the community's voice session: its host connection is gone or the member was removed.
pub(crate) fn end(routes: &Routes, community: CommunityId) {
    let mut map = routes.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(queue) = map.get_mut(&community) {
        queue.push_back(HostInput::Gone);
    }
}
