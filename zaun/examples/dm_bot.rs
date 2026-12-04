//! A bot that sends every new member a direct message, and echoes what they reply in it.
//!
//! ```sh
//! ZAUN_BOT_KEY='store passphrase' cargo run -p zaun-client --example dm_bot -- ./bot 'zaun://join/…'
//! ```
//!
//! Members can turn DMs from bots off; opening one then fails with `FORBIDDEN` (`dms_closed`).

use zaun_client::{Client, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: dm_bot DIR [INVITE_LINK]")?;
    let key = std::env::var("ZAUN_BOT_KEY").map_err(|_| "set ZAUN_BOT_KEY")?;
    let client = Client::builder(&dir).name("Welcome bot").key(key).start()?;
    if let Some(link) = args.next() {
        client.join(&link, "Welcome bot")?;
    }
    for event in client.events() {
        match event {
            Event::MemberAdd(member) if !member.is_me() => {
                let hello = format!(
                    "Welcome to {}! Reply here and I will echo it.",
                    member.community()
                );
                if let Err(e) = member.send(hello) {
                    eprintln!("could not DM {member}: {e}");
                }
            }
            Event::DmCreate { channel, recipient } => {
                println!("DM open with {recipient} ({})", channel.id());
            }
            Event::MessageCreate(message) if message.channel().is_dm() && !message.is_mine() => {
                if let Err(e) = message.reply(format!("you said: {}", message.content())) {
                    eprintln!("could not answer: {e}");
                }
            }
            _ => {}
        }
    }
    Ok(())
}
