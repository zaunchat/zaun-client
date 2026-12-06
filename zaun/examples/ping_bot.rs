//! A bot that joins a Zaun community and answers `!ping`, `!members`, `!can` and `!kick`.
//!
//! ```sh
//! ZAUN_BOT_KEY='store passphrase' cargo run -p zaun-client --example ping_bot -- ./bot 'zaun://join/…'
//! ```
//!
//! The invitation is needed only the first time; later runs reconnect from `./bot`.

use zaun_client::protocol::bits::Permissions;
use zaun_client::{Client, Event, Message};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: ping_bot DIR [INVITE_LINK]")?;
    let key = std::env::var("ZAUN_BOT_KEY").map_err(|_| "set ZAUN_BOT_KEY")?;
    // It reads every channel, so the host pushes them all in full, not only the viewed one.
    let client = Client::builder(&dir)
        .name("Ping bot")
        .key(key)
        .all_channels(true)
        .start()?;
    if let Some(link) = args.next() {
        let community = client.join(&link, "Ping bot")?;
        println!("joined {community}");
    }
    for event in client.events() {
        match event {
            Event::Ready(community) => {
                println!(
                    "ready in {community} ({} channels)",
                    community.channels().len()
                );
            }
            Event::MessageCreate(message) if !message.is_mine() => {
                if let Err(e) = answer(&message) {
                    eprintln!("could not answer: {e}");
                }
            }
            Event::MemberAdd(member) => {
                println!("{member} joined {}", member.community());
            }
            Event::CommunityDelete { community, reason } => {
                println!("removed from {}: {reason:?}", community.id().to_b64());
            }
            _ => {}
        }
    }
    Ok(())
}

fn answer(message: &Message) -> zaun_client::Result<()> {
    let author = message.author();
    match message.content().trim() {
        "!ping" => {
            message.reply("pong")?;
        }
        "!members" => {
            let members = message.community().fetch_members()?;
            message
                .channel()
                .send(format!("{} members", members.len()))?;
        }
        "!can" => {
            let ok = author.can(Permissions::SEND_MESSAGES, Some(message.channel()));
            message.reply(format!(
                "you {} post here",
                if ok { "can" } else { "cannot" }
            ))?;
        }
        text if text.starts_with("!kick ") => {
            let name = text.trim_start_matches("!kick ").trim();
            if !author.can(Permissions::KICK_MEMBERS, None) {
                message.reply("you cannot kick")?;
            } else if let Some(target) =
                (message.community().members().into_iter()).find(|m| m.display_name() == name)
            {
                target.kick(Some("asked to"))?;
                message.react("👋")?;
            }
        }
        _ => {}
    }
    Ok(())
}
