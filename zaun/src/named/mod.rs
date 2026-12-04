//! Any command by its wire name and JSON body, as a typed one is sent: the body is decoded as
//! that command's type, so the session checks it the same way.

use serde_json::Value;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::driver::SendFn;

/// `by_name! { "wire.name" => BodyType; … }`: `NAMES` and `send_fn`.
macro_rules! by_name {
    ($($name:literal => $body:ty;)*) => {
        /// Every command name the table knows, in the protocol's order.
        #[cfg(test)]
        pub(crate) const NAMES: &[&str] = &[$($name),*];

        /// The send of command `name` with `body`, or why there is none.
        pub(crate) fn send_fn(
            name: &str,
            body: serde_json::Value,
            community: zaun_community_protocol::ids::CommunityId,
            channel: Option<zaun_community_protocol::ids::ChannelId>,
        ) -> Result<(crate::driver::SendFn, &'static str), String> {
            match name {
                $($name => {
                    let body: $body = serde_json::from_value(body)
                        .map_err(|e| format!("{}: {e}", $name))?;
                    let send: crate::driver::SendFn = Box::new(
                        move |s: &mut zaun_community_protocol::client::Session, now| {
                            s.send(&body, Some(community), channel, now)
                        },
                    );
                    Ok((send, $name))
                })*
                _ => Err(format!("no command is called {name:?}")),
            }
        }
    };
}

mod table;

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
    // DM: the direct-message commands, until the protocol crate's table has them.
    if let Some(found) = crate::dm::named(name, &body, community, channel) {
        return found;
    }
    table::send_fn(name, body, community, channel)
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
    use zaun_community_protocol::command::Command;

    #[test]
    fn the_table_names_every_command_of_the_protocol() {
        assert_eq!(super::table::NAMES, Command::NAMES);
    }
}
