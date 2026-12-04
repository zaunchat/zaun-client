//! An external bot (over SimpleX) with a slash command, a button and a modal. The community's
//! owner marks its member as a bot first (`bot.register`, Settings → Bots in the app).
//!
//! ```sh
//! ZAUN_BOT_KEY='store passphrase' cargo run -p zaun-client --example slash_bot -- ./bot 'zaun://join/…'
//! ```

use zaun_client::protocol::command::object::InteractionType;
use zaun_client::ui::{ActionRow, Button, CommandBuilder, Modal, OptionBuilder, TextInput};
use zaun_client::{Client, Event, Interaction, Response};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("usage: slash_bot DIR [INVITE_LINK]")?;
    let key = std::env::var("ZAUN_BOT_KEY").map_err(|_| "set ZAUN_BOT_KEY")?;
    let client = Client::builder(&dir).name("Slash bot").key(key).start()?;
    if let Some(link) = args.next() {
        client.join(&link, "Slash bot")?;
    }
    for event in client.events() {
        match event {
            Event::AppsReady(community) => {
                let commands = vec![
                    CommandBuilder::slash("ping", "Check the bot is alive").build(),
                    CommandBuilder::slash("echo", "Say something back")
                        .option(OptionBuilder::string("text", "What to say").required())
                        .build(),
                    CommandBuilder::slash("feedback", "Tell us what you think").build(),
                ];
                match community.set_commands(commands) {
                    Ok(set) => println!("{} commands set in {community}", set.len()),
                    Err(e) => eprintln!("set_commands: {e} (is this member a bot?)"),
                }
            }
            Event::InteractionCreate(interaction) => {
                if let Err(e) = answer(&interaction) {
                    eprintln!("could not answer: {e}");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn answer(i: &Interaction) -> zaun_client::Result<()> {
    match (i.kind(), i.command_name(), i.custom_id()) {
        (InteractionType::ApplicationCommand, Some("ping"), _) => {
            let mut body = zaun_client::protocol::command::object::MessageBody {
                content: Some("pong".into()),
                ..Default::default()
            };
            body.components = Some(vec![
                ActionRow::buttons([Button::primary("again", "Ping again")]).build(),
            ]);
            i.respond(Response::message(body))?;
        }
        (InteractionType::ApplicationCommand, Some("echo"), _) => {
            let text = i.options().first().and_then(|o| o.value.clone());
            i.reply(format!("{text:?}"))?;
        }
        (InteractionType::ApplicationCommand, Some("feedback"), _) => {
            let modal = Modal::new("feedback", "Feedback").input(
                "What could be better?",
                TextInput::paragraph("text").length(1, 1000),
            );
            i.respond(Response::show(modal))?;
        }
        (InteractionType::MessageComponent, _, Some("again")) => {
            i.respond(Response::update(
                zaun_client::protocol::command::object::MessageBody {
                    content: Some("pong, again".into()),
                    ..Default::default()
                },
            ))?;
        }
        (InteractionType::ModalSubmit, _, Some("feedback")) => {
            let n = i.field("text").map_or(0, str::len);
            i.reply_ephemeral(format!("Thanks! ({n} characters)"))?;
        }
        _ => {}
    }
    Ok(())
}
