//! Any command by its wire name and JSON body, checked as the protocol's typed command
//! (`Command::parse`) and sent through `Session::send_command`, as a typed one is.

use serde_json::Value;
use zaun_community_protocol::client::ClientError;
use zaun_community_protocol::command::Command;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::driver::SendFn;

/// The send of command `name`, refusing the ones the client sends itself (`session.hello`) and
/// signals, which have no response.
pub(crate) fn named(
    name: &str,
    body: Value,
    community: CommunityId,
    channel: Option<ChannelId>,
) -> Result<(SendFn, &'static str), String> {
    if name == "session.hello" || name.starts_with("signal.") {
        return Err(format!("{name} is not sent through command()"));
    }
    let command = Command::parse(name, &body.to_string()).map_err(|e| format!("{name}: {e}"))?;
    let kind = command.name();
    let send: SendFn = Box::new(move |s, now| {
        s.send_command(&command, Some(community), channel, now)?
            .ok_or(ClientError::WrongKind(kind))
    });
    Ok((send, kind))
}

/// A response's body as JSON, or the host's refusal.
pub(crate) fn answer(
    kind: &'static str,
    r: zaun_community_protocol::client::Response,
) -> crate::Result<Value> {
    match r.result {
        Ok(raw) => serde_json::from_str(raw.get()).map_err(|_| crate::error::refused(kind, None)),
        Err(e) => Err(crate::error::refused(kind, Some(e))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zaun_community_protocol::ids::CommunityId;

    #[test]
    fn every_protocol_command_but_hello_and_signals_is_sendable_by_name() {
        let c = CommunityId::from_bytes([1; 32]);
        assert!(super::named("command.list", json!({}), c, None).is_ok());
        assert!(super::named("bot.list", json!({}), c, None).is_ok());
        assert!(super::named("session.hello", json!({}), c, None).is_err());
        assert!(super::named("signal.typing", json!({}), c, None).is_err());
        assert!(super::named("no.such", json!({}), c, None).is_err());
    }
}
