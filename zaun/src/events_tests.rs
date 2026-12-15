//! Events as the application sees them: an edit says what became of the message's mentions.

use serde_json::{Value, json};
use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::event::{Event as Catalogue, Parsed};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, MessageId};

use crate::event::Event as Inner;
use crate::events::Event;

const COMMUNITY: CommunityId = CommunityId::from_bytes([9; 32]);
const CHANNEL: ChannelId = ChannelId::from_bytes([3; 16]);
const AUTHOR: MemberId = MemberId::from_bytes([1; 16]);
const ADA: MemberId = MemberId::from_bytes([2; 16]);
const MESSAGE: MessageId = MessageId::from_bytes([5; 16]);

/// A client on a relay that is never reached (nothing is dialled: it has no communities).
fn offline_client(dir: &std::path::Path) -> crate::Client {
    crate::Client::builder(dir)
        .name("events")
        .key("zaun-client-events-test-only")
        .relay("smp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1")
        .log(std::io::sink())
        .start()
        .unwrap()
}

fn updated(body: &Value) -> Inner {
    let Ok(Parsed::Known(event)) = Catalogue::parse("message.updated", &body.to_string()) else {
        panic!("message.updated did not parse");
    };
    Inner::Update {
        community: COMMUNITY,
        channel: Some(CHANNEL),
        actor: Some(AUTHOR),
        event: Box::new(event),
    }
}

#[test]
fn an_edit_event_carries_the_new_mentions_and_none_when_they_stayed() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(dir.path());
    let mentioned = json!({ "everyone": false, "members": [ADA.to_b64()], "roles": [] });
    let edits = [
        json!({ "message_id": MESSAGE.to_b64(), "content": "hi", "edited_at": 2,
                "mentions": mentioned }),
        json!({ "message_id": MESSAGE.to_b64(), "content": "hi", "edited_at": 3 }),
    ];
    let seen: Vec<Option<Mentions>> = edits
        .iter()
        .map(|body| match client.wrap(updated(body)) {
            Event::MessageUpdate {
                message, mentions, ..
            } if message.id() == MESSAGE => mentions,
            other => panic!("{other:?}"),
        })
        .collect();
    let ada = Mentions {
        everyone: false,
        members: vec![ADA],
        roles: Vec::new(),
    };
    assert_eq!(seen, vec![Some(ada), None]);
    client.close();
}

#[test]
fn an_attachment_update_from_either_stream_is_its_own_event_and_progress_too() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(dir.path());
    let id = zaun_community_protocol::ids::AttachmentId::from_bytes([4; 16]);
    let body = json!({ "attachment_id": id.to_b64(), "name": "a.png", "size": 3,
                       "mime": "image/png", "sha3_256": "A".repeat(43),
                       "availability": "stored", "width": 2, "height": 2 });
    let Ok(Parsed::Known(event)) = Catalogue::parse("attachment.updated", &body.to_string()) else {
        panic!("attachment.updated did not parse");
    };
    for channel in [Some(CHANNEL), None] {
        let inner = Inner::Update {
            community: COMMUNITY,
            channel,
            actor: None,
            event: Box::new(event.clone()),
        };
        match client.wrap(inner) {
            Event::AttachmentUpdate {
                channel: seen,
                attachment,
                ..
            } => {
                assert_eq!(seen.map(|c| c.id()), channel);
                assert_eq!(attachment.attachment_id, id);
                assert_eq!(attachment.media.width, Some(2));
            }
            other => panic!("{other:?}"),
        }
    }
    let progress = Inner::DownloadProgress {
        community: COMMUNITY,
        attachment: id,
        received: 30,
        total: 100,
    };
    assert!(matches!(
        client.wrap(progress),
        Event::DownloadProgress {
            received: 30,
            total: 100,
            ..
        }
    ));
    client.close();
}

#[test]
fn a_bot_answer_carries_the_options_its_command_was_used_with() {
    let body = json!({ "message_id": MESSAGE.to_b64(), "channel_id": CHANNEL.to_b64(),
        "author_id": AUTHOR.to_b64(), "content": "Playing", "attachments": [],
        "mentions": { "everyone": false, "members": [], "roles": [] },
        "interaction_metadata": { "interaction_id": "6g0IK4usHDCKC2UiWRN5Fg", "type": 2,
            "name": "music", "member_id": ADA.to_b64(), "options": [
                { "name": "play", "type": 1, "options": [
                    { "name": "song", "type": 3, "value": "lofi" },
                    { "name": "times", "type": 4, "value": 2.0 } ] } ] } });
    let Ok(Parsed::Known(Catalogue::MessageCreated(m))) =
        Catalogue::parse("message.created", &body.to_string())
    else {
        panic!("message.created did not parse");
    };
    let meta = m.interaction_metadata.expect("metadata");
    assert_eq!(meta.member_id, ADA);
    let play = &meta.options[0];
    assert_eq!((play.name.as_str(), play.options.len()), ("play", 2));
    assert_eq!(
        serde_json::to_value(&play.options[0]).unwrap(),
        json!({ "name": "song", "type": 3, "value": "lofi" })
    );
    // An older host's metadata has no options.
    let mut old = body;
    old["interaction_metadata"]
        .as_object_mut()
        .unwrap()
        .remove("options");
    let Ok(Parsed::Known(Catalogue::MessageCreated(m))) =
        Catalogue::parse("message.created", &old.to_string())
    else {
        panic!("message.created did not parse");
    };
    assert!(m.interaction_metadata.unwrap().options.is_empty());
}
