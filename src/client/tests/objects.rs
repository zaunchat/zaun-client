//! The objects events carry act on the client: requests, friends, groups and messages.

use super::{builder, invitation, start, wait_for};
use crate::chat::profile::Profile;
use crate::chat::{ChatEvent, ChatMessage};
use crate::client::{Chat, Error, Event, Friend};
use crate::engine::agent_port::{AgentEvent, ConnId};
use crate::engine::tests::{Dir, FakeAgent, x_info};
use crate::types::RequestKind;
use crate::types::model::Membership;

const ADDRESS: &str = "simplex:/contact#/?v=6-8&smp=smp%3A%2F%2FAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE%3D%40fake.test%2F-FWjHkx7I4TOSuF3q4l2S4jD2BgprZRG%23%2F%3Fv%3D1-4%26dh%3DMCowBQYDK2VuAyEAQWIOFJ7ZTMqTFfTsHuyRYNDwszkpHQfRxObZXAWAIRU%253D%26q%3Dc";

fn contact(name: &str) -> Vec<u8> {
    let msg = ChatMessage::without_id(ChatEvent::Contact {
        profile: Profile::new(name, ""),
        member_key: None,
        contact_req_id: None,
        welcome_msg_id: None,
        request_msg: None,
    });
    msg.to_json().unwrap()
}

fn friend_added(client: &crate::client::Client) -> Friend {
    let Event::FriendAdd(f) = wait_for(client, |e| matches!(e, Event::FriendAdd(_))) else {
        unreachable!()
    };
    f
}

#[test]
fn a_request_object_accepts_and_the_requester_becomes_a_friend() {
    let dir = Dir::new();
    let (address, friend) = (ConnId(1), ConnId(2));
    // The agent says the address is made only after making it: a request queued by the test
    // could otherwise reach the engine after the event.
    let mut agent = FakeAgent::default();
    agent.on_address = vec![AgentEvent::Address {
        conn: address,
        full: ADDRESS.into(),
        short: None,
    }];
    let b = builder(&dir).timeout(std::time::Duration::from_secs(10));
    let (client, smp) = start(b, agent);
    client.create_address().unwrap();
    let conn_info = contact("carol");
    let invitation = vec![5];
    smp.send(AgentEvent::Req {
        conn: address,
        invitation,
        conn_info,
        pq: true,
    })
    .unwrap();
    let Event::Request(req) = wait_for(&client, |e| matches!(e, Event::Request(_))) else {
        unreachable!()
    };
    assert_eq!(req.name(), "carol");
    req.accept().unwrap();
    // `accept` only queues the request: wait until the engine made the connection, or the
    // network events below could reach it first and name a connection it does not know.
    let mut tries = 0;
    while client.friends().is_empty() {
        tries += 1;
        assert!(tries < 1_000, "the accept was never processed within 5 s");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let conn_info = x_info("carol");
    smp.send(AgentEvent::Info {
        conn: friend,
        conn_info,
    })
    .unwrap();
    smp.send(AgentEvent::Con { conn: friend }).unwrap();
    let carol = friend_added(&client);
    assert_eq!(carol.name(), "carol");
    assert!(client.friend(carol.id()).is_some_and(|f| f.ready()));
}

#[test]
fn a_new_friend_is_written_to_through_its_object() {
    let dir = Dir::new();
    let mut agent = FakeAgent::default();
    agent.on_invitation = vec![invitation()];
    let (client, smp) = start(builder(&dir), agent);
    client.create_invite().unwrap();
    let conn_info = x_info("bob");
    smp.send(AgentEvent::Conf {
        conn: ConnId(1),
        conn_info,
    })
    .unwrap();
    smp.send(AgentEvent::Con { conn: ConnId(1) }).unwrap();
    let bob = friend_added(&client);
    assert_eq!(client.friends().len(), 1);

    bob.send("welcome").unwrap();
    let Event::Message(m) = wait_for(&client, |e| matches!(e, Event::Message(m) if m.mine()))
    else {
        unreachable!()
    };
    assert_eq!(m.text(), "welcome");
    assert!(matches!(m.chat(), Chat::Friend(f) if f.id() == bob.id() && f.name() == "bob"));
}

#[test]
fn a_reply_goes_to_the_messages_chat_quoting_it() {
    let dir = Dir::new();
    let (client, _smp) = start(builder(&dir), FakeAgent::default());
    let club = client.create_group("Club").unwrap();
    assert_eq!(club.name(), "Club");
    club.send("hello").unwrap();
    let pick =
        |text: &'static str| move |e: &Event| matches!(e, Event::Message(m) if m.text() == text);
    let Event::Message(hello) = wait_for(&client, pick("hello")) else {
        unreachable!()
    };
    hello.reply("again").unwrap();
    let Event::Message(again) = wait_for(&client, pick("again")) else {
        unreachable!()
    };
    let quoted = again.info().reply.as_ref().and_then(|q| q.id);
    assert_eq!(quoted, Some(hello.id()));
    assert!(matches!(again.chat(), Chat::Group(g) if g.id() == club.id()));
}

#[test]
fn the_group_cache_follows_the_chat_list() {
    let dir = Dir::new();
    let (client, _smp) = start(builder(&dir), FakeAgent::default());
    let club = client.create_group("Club").unwrap();
    assert!(client.group(club.id()).is_some_and(|g| g.info().owner));
    club.leave().unwrap();
    let Event::GroupRemove(gone) = wait_for(&client, |e| matches!(e, Event::GroupRemove(_))) else {
        unreachable!()
    };
    assert_eq!(gone.id(), club.id());
    let left = client.group(club.id()).map(|g| g.info().membership);
    assert_eq!(left, Some(Membership::Left));
}

#[test]
fn a_refused_group_fails_its_create_call() {
    let dir = Dir::new();
    let (client, _smp) = start(builder(&dir), FakeAgent::default());
    let r = client.create_group("  ");
    assert!(
        matches!(
            r,
            Err(Error::Failed {
                request: RequestKind::Group,
                ..
            })
        ),
        "{r:?}"
    );
}

#[test]
fn a_client_hearing_deltas_gets_no_chat_list_until_it_asks() {
    let dir = Dir::new();
    let mut agent = FakeAgent::default();
    agent.on_invitation = vec![invitation()];
    let (client, smp) = start(builder(&dir).roster_deltas(true), agent);
    client.create_invite().unwrap();
    smp.send(AgentEvent::Conf {
        conn: ConnId(1),
        conn_info: x_info("bob"),
    })
    .unwrap();
    smp.send(AgentEvent::Con { conn: ConnId(1) }).unwrap();
    let mut lists = 0;
    let bob = loop {
        match client
            .next_event(std::time::Duration::from_secs(5))
            .unwrap()
        {
            Event::FriendAdd(f) => break f,
            Event::Raw(crate::types::Event::Chats { .. }) => lists += 1,
            _ => {}
        }
    };
    assert_eq!(lists, 0, "no whole list was heard");
    assert_eq!(client.friends().len(), 1, "the cache is current");
    client.refresh().unwrap();
    let list = wait_for(&client, |e| {
        matches!(e, Event::Raw(crate::types::Event::Chats { .. }))
    });
    let Event::Raw(crate::types::Event::Chats { friends, .. }) = list else {
        unreachable!()
    };
    assert_eq!(friends[0].id, bob.id());
    let team = client.create_group("team").unwrap();
    assert_eq!(
        client.group(team.id()).map(|g| g.name().to_owned()),
        Some("team".into())
    );
}

#[test]
fn after_a_restart_friends_are_listed_when_start_returns_and_not_announced_again() {
    let dir = Dir::new();
    let mut agent = FakeAgent::default();
    agent.on_invitation = vec![invitation()];
    let (client, smp) = start(builder(&dir), agent);
    client.create_invite().unwrap();
    smp.send(AgentEvent::Conf {
        conn: ConnId(1),
        conn_info: x_info("bob"),
    })
    .unwrap();
    smp.send(AgentEvent::Con { conn: ConnId(1) }).unwrap();
    let bob = friend_added(&client);
    client.close();
    drop(smp);

    let (client, _smp) = start(builder(&dir), FakeAgent::default());
    let listed: Vec<_> = client.friends().iter().map(Friend::id).collect();
    assert_eq!(listed, [bob.id()], "complete as soon as start returns");
    while let Ok(e) = client.next_event(std::time::Duration::from_millis(200)) {
        assert!(!matches!(e, Event::FriendAdd(_)), "not announced again");
    }
}
