//! Typing signals out (`signal.typing`, specification §10.5): never in an `off` channel, a
//! start (or refresh) at most once per channel per 3 s, the most the host takes (it drops the
//! rest, each at the cost of a SimpleX message and a `commands` token), and a stop at once
//! when a start went within the host's 6 s, so others stop seeing this member type.

use std::collections::HashMap;

use zaun_community_protocol::command::signal::Typing;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::limits::TYPING_TTL_MS;
use zaun_community_protocol::model::TypingMode;

use super::run::Driver;

impl Driver {
    /// Tells the host this member is typing in `channel`, unless the channel takes no typing.
    /// A signal has no answer; one the host throttles or refuses is simply dropped.
    pub(crate) fn typing(&mut self, community: CommunityId, channel: ChannelId) {
        let off = self.cache.lock().ok().is_none_or(|cache| {
            cache
                .get(&community)
                .is_none_or(|c| c.typing_mode(&channel) == TypingMode::Off)
        });
        let now = self.now();
        if off || !self.typing_out.may_send(channel, now) {
            return;
        }
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(community))
        else {
            return;
        };
        let body = Typing {
            channel_id: Some(channel),
            stopped: false,
        };
        let _ = link
            .session
            .send_signal(&body, Some(community), Some(channel));
    }
}

impl Driver {
    /// Tells the host this member stopped typing in `channel`, if it said it typed there
    /// lately; the next start goes at once.
    pub(crate) fn stop_typing(&mut self, community: CommunityId, channel: ChannelId) {
        let now = self.now();
        if !self.typing_out.stop(channel, now) {
            return;
        }
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(community))
        else {
            return;
        };
        let body = Typing {
            channel_id: Some(channel),
            stopped: true,
        };
        let _ = link
            .session
            .send_signal(&body, Some(community), Some(channel));
    }
}

/// One signal per channel per this many ms (§10.5, §12 "Signals").
pub(crate) const TYPING_EVERY_MS: u64 = 3_000;

/// When each channel's last typing signal went.
#[derive(Debug, Default)]
pub(crate) struct TypingOut {
    /// Eviction: entries older than [`TYPING_EVERY_MS`] leave at the next send.
    sent: HashMap<ChannelId, u64>,
    /// The last start per channel, for the stop. Eviction: older than the host's typing time,
    /// or stopped.
    recent: HashMap<ChannelId, u64>,
}

impl TypingOut {
    /// Whether a typing signal for `channel` may go at `now`; records it when it may.
    pub(crate) fn may_send(&mut self, channel: ChannelId, now: u64) -> bool {
        self.sent
            .retain(|_, at| now.saturating_sub(*at) < TYPING_EVERY_MS);
        if self.sent.contains_key(&channel) {
            return false;
        }
        self.sent.insert(channel, now);
        self.recent.insert(channel, now);
        true
    }

    /// Whether a stop for `channel` is worth sending at `now`: a start went within the host's
    /// typing time. Either way the channel's window ends, so the next start goes at once.
    pub(crate) fn stop(&mut self, channel: ChannelId, now: u64) -> bool {
        self.recent
            .retain(|_, at| now.saturating_sub(*at) < TYPING_TTL_MS);
        self.sent.remove(&channel);
        self.recent.remove(&channel).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{TYPING_EVERY_MS, TypingOut};
    use zaun_community_protocol::ids::ChannelId;

    #[test]
    fn typing_goes_at_most_once_per_channel_per_three_seconds() {
        let (a, b) = (
            ChannelId::from_bytes([1; 16]),
            ChannelId::from_bytes([2; 16]),
        );
        let mut out = TypingOut::default();
        assert!(out.may_send(a, 0));
        assert!(
            !out.may_send(a, 100),
            "keystrokes within the window send nothing"
        );
        assert!(out.may_send(b, 100), "another channel has its own window");
        assert!(!out.may_send(a, TYPING_EVERY_MS - 1));
        assert!(out.may_send(a, TYPING_EVERY_MS));
    }

    #[test]
    fn a_stop_goes_only_after_a_recent_start_and_lets_the_next_start_go_at_once() {
        let a = ChannelId::from_bytes([1; 16]);
        let mut out = TypingOut::default();
        assert!(!out.stop(a, 0), "nothing to stop");
        assert!(out.may_send(a, 1_000));
        assert!(out.stop(a, 1_500), "a stop right after the start");
        assert!(!out.stop(a, 1_600), "once");
        assert!(out.may_send(a, 1_700), "the next start is not held back");
        assert!(
            !out.stop(a, 1_700 + zaun_community_protocol::limits::TYPING_TTL_MS),
            "the host forgot it"
        );
    }
}
