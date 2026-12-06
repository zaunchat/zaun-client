//! The thread that sends a voice session's commands (`voice.signal`, `voice.keys`,
//! `voice.keys.request`), so the media thread never waits for the host.

use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, TrySendError};
use zaun_community_protocol::command::voice::{Keys, KeysRequest, Signal};
use zaun_community_protocol::ids::CommunityId;

use super::VoiceEvent;
use crate::client::Client;

/// A command for the host.
pub(crate) enum Cmd {
    Signal(Signal),
    Keys(Keys),
    KeysRequest(KeysRequest),
}

/// Runs until the media thread drops its sender.
pub(crate) fn spawn(
    client: Client,
    community: CommunityId,
    cmds: Receiver<Cmd>,
    out: Sender<VoiceEvent>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("zaun-voice-signal".into())
        .spawn(move || {
            for cmd in cmds {
                let refused = match cmd {
                    Cmd::Signal(body) => client
                        .command(community, None, body)
                        .err()
                        .map(|e| format!("a signal was not relayed: {e}")),
                    Cmd::Keys(body) => client
                        .command(community, None, body)
                        .err()
                        .map(|e| format!("the keys were not relayed: {e}")),
                    Cmd::KeysRequest(body) => client
                        .command(community, None, body)
                        .err()
                        .map(|e| format!("a request for keys was not relayed: {e}")),
                };
                if let Some(text) = refused
                    && let Err(TrySendError::Disconnected(_)) =
                        out.try_send(VoiceEvent::Warning(text))
                {
                    return;
                }
            }
        })
}
