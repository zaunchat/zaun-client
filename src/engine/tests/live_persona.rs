//! Personas against the official CLI 7.1.4: it sees the chosen name and picture, and the two
//! talk both ways; run as `live_cli` says.

use serde_json::{Value, json};

use crate::types::model::{ChatRef, MessageBody, Persona, Picture};
use crate::types::{Event, Request};

use super::Dir;
use super::live_cli::{Native, cli_event, cli_send, engine_msg, until, var};
use crate::agent::tests::cli::{Cli, kind};

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
#[ignore = "needs a local smp-server, xftp-server and CLI; see live_cli"]
fn the_cli_knows_a_persona_by_its_name_and_picture_and_they_talk() {
    let dir = Dir::new();
    let mut n = Native::start(&dir);
    let mut c = Cli::open(var("SIMPLEX_TEST_CLI").parse().unwrap());
    n.req(Request::CreateInviteAs(Persona {
        name: "Ada at Kestrel".into(),
        picture: Some(Picture {
            bytes: PNG.to_vec(),
            mime: "image/png".into(),
        }),
        label: None,
    }));
    let link = until(&mut n, &mut c, "the invitation", |n, _| {
        n.events.iter().find_map(|e| match e {
            Event::Invite(l) => Some(l.clone()),
            _ => None,
        })
    });
    let r = c.cmd(&format!("/connect {link}"));
    assert!(!kind(&r).contains("Error"), "{r}");
    let contact = until(&mut n, &mut c, "the CLI's new contact", |_, c| {
        c.take(|e| (kind(e) == "contactConnected").then(|| e["contact"].clone()))
    });
    let profile = &contact["profile"];
    assert_eq!(profile["displayName"], "Ada at Kestrel");
    let image = profile["image"].as_str().unwrap_or_default();
    assert!(image.starts_with("data:image/png;base64,"), "{profile}");
    assert!(profile.get("shortDescr").is_none_or(Value::is_null));
    let cid = contact["contactId"].as_i64().unwrap();

    // Messages both ways.
    let friend = until(&mut n, &mut c, "the engine's friend", |n, _| {
        n.e.state.friends.values().find(|f| f.ready).map(|f| f.id)
    });
    n.req(Request::Send {
        chat: ChatRef::Direct(friend),
        text: "hello from zaun".into(),
        reply_to: None,
        mentions: Vec::new(),
    });
    until(&mut n, &mut c, "the CLI hears it", |_, c| {
        cli_event(c, "newChatItems", |e| {
            e.pointer("/chatItems/0/chatItem/content/msgContent/text")
                .and_then(Value::as_str)
                == Some("hello from zaun")
        })
    });
    cli_send(
        &mut c,
        cid,
        json!({"msgContent": {"type": "text", "text": "hello back"}}),
    );
    until(&mut n, &mut c, "zaun hears the answer", |n, _| {
        engine_msg(n, |m| m.body == MessageBody::Text("hello back".into()))
    });
}
