//! A bot that joins a Zaun community and answers `!ping`, `!members` and `!can`.
//!
//! ```sh
//! ZAUN_BOT_KEY='store passphrase' cargo run -p zaun-client --example ping_bot -- ./bot 'zaun://join/…'
//! ```
//!
//! The invitation is needed only the first time; later runs reconnect from `./bot`.

use zaun_client::protocol::bits::Permissions;
use zaun_client::{Client, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: ping_bot DIR [INVITE_LINK]")?;
    let key = std::env::var("ZAUN_BOT_KEY").map_err(|_| "set ZAUN_BOT_KEY")?;
    let zaun = Client::builder(&dir).name("Ping bot").key(key).start()?;
    if let Some(link) = args.next() {
        let community = zaun.join(&link, "Ping bot")?;
        println!("joined {}", community.to_b64());
    }
    for event in zaun.events() {
        match event {
            Event::Ready(id) => {
                let channels = zaun.community(&id).map_or(0, |c| c.channels.len());
                println!("ready in {} ({channels} channels)", id.to_b64());
            }
            Event::Message(m) => {
                let answer = match m.content.trim() {
                    "!ping" => Some("pong".to_owned()),
                    "!members" => Some(match zaun.fetch_members(m.community) {
                        Ok(n) => format!("{n} members"),
                        Err(e) => format!("cannot list members: {e}"),
                    }),
                    "!can" => zaun.community(&m.community).map(|c| {
                        let send = Permissions::SEND_MESSAGES;
                        let ok = c.can(&m.author, Some(&m.channel), send, zaun.now_ms());
                        format!("you {} post here", if ok { "can" } else { "cannot" })
                    }),
                    _ => None,
                };
                if let Some(text) = answer
                    && let Err(e) = zaun.reply(m.community, m.channel, m.id, &text)
                {
                    eprintln!("reply failed: {e}");
                }
            }
            Event::Removed { community, reason } => {
                println!("removed from {}: {reason:?}", community.to_b64());
            }
            Event::Moved { community, host } => {
                println!("{} moved to host {}", community.to_b64(), host.to_b64());
            }
            Event::Update { .. }
            | Event::Moving { .. }
            | Event::MoveRefused { .. }
            | Event::Disconnected(_)
            | Event::Offline(_)
            | Event::Warning(_) => {}
        }
    }
    Ok(())
}
