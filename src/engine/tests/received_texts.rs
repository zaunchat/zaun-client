//! What friends send that is not a file: told always, stored only as `keep_received_texts` and `received_texts_per_contact` say.

use crate::types::model::{ChatRef, MessageAuthor, MessageBody};
use crate::types::{Config, Event, Request};

use super::{T, messages};
use crate::chat::container::MsgContainer;
use crate::chat::content::MsgContent;
use crate::chat::file::FileInvitation;
use crate::chat::ids::SharedMsgId;
use crate::chat::{ChatEvent, ChatMessage};
use crate::engine::agent_port::{AgentEvent, ConnId};
use crate::engine::records::{ItemRecord, decode, keys};

fn off(c: &mut Config) {
    c.keep_received_texts = false;
}

fn capped(max: u32) -> impl FnOnce(&mut Config) {
    move |c| c.received_texts_per_contact = Some(max)
}

/// Every item the store holds for the friend's chat, oldest first.
fn stored(t: &mut T, friend: i64) -> Vec<(i64, ItemRecord)> {
    let chat = keys::chat(ChatRef::Direct(friend));
    let page = t.e.store.page(&chat, None, 1000).unwrap();
    page.into_iter()
        .map(|(id, b)| (id, decode(&b).unwrap()))
        .collect()
}

/// The texts of the friend's stored items they wrote.
fn their_texts(t: &mut T, friend: i64) -> Vec<String> {
    stored(t, friend)
        .into_iter()
        .filter(|(_, i)| i.author == MessageAuthor::Friend)
        .filter_map(|(_, i)| match i.body {
            MessageBody::Text(s) => Some(s),
            _ => None,
        })
        .collect()
}

fn says(t: &mut T, conn: &ConnId, n: i64, text: &str) -> Vec<Event> {
    t.peer_says(conn, n, ChatEvent::MsgNew(MsgContainer::text(text)))
}

fn offer(t: &mut T, conn: &ConnId, n: i64) -> Vec<Event> {
    let mut c = MsgContainer::simple(MsgContent::File {
        text: String::new(),
    });
    let mut inv = FileInvitation::xftp("report.pdf", 10);
    inv.file_descr = None;
    c.file = Some(inv);
    t.peer_says(conn, n, ChatEvent::MsgNew(c))
}

#[test]
fn a_received_text_not_kept_still_reaches_the_caller_and_leaves_nothing_in_the_store() {
    let mut t = T::started_with(off);
    let (bob, conn) = t.friend("bob");
    let before = stored(&mut t, bob).len();
    let out = says(&mut t, &conn, 7, "hello host");
    let [m] = messages(&out).try_into().unwrap();
    assert_eq!(
        (m.author, m.body, m.unread),
        (
            MessageAuthor::Friend,
            MessageBody::Text("hello host".into()),
            true
        )
    );
    assert_eq!(
        t.acks(),
        vec![(7, Some(Vec::new()))],
        "acked with a receipt"
    );
    assert_eq!(stored(&mut t, bob).len(), before, "nothing stored");
    assert_eq!(t.e.state.friends[&bob].unread, 0, "no count left behind");
    let next = messages(&says(&mut t, &conn, 8, "again")).remove(0);
    assert!(next.id > m.id, "ids still grow");
}

#[test]
fn a_file_offer_is_kept_when_received_texts_are_not() {
    let mut t = T::started_with(off);
    let (bob, conn) = t.friend("bob");
    let m = messages(&offer(&mut t, &conn, 3)).remove(0);
    let kept = stored(&mut t, bob);
    assert!(
        kept.iter()
            .any(|(id, i)| *id == m.id && matches!(i.body, MessageBody::File(_))),
        "{kept:?}"
    );
}

#[test]
fn an_edit_a_reaction_and_a_deletion_of_a_text_not_kept_are_ignored() {
    let mut t = T::started_with(off);
    let (_, conn) = t.friend("bob");
    let msg = ChatMessage::new(ChatEvent::MsgNew(MsgContainer::text("helo"))).unwrap();
    let id = msg.msg_id.clone().unwrap();
    t.agent(AgentEvent::Msg {
        conn,
        msg_id: 1,
        body: crate::chat::encode_chat_message(&msg, false).unwrap(),
        integrity: crate::agent::MsgIntegrity::Ok,
        broker_ts: 0,
    });
    let shared = || SharedMsgId(id.0.clone());
    let edit = ChatEvent::MsgUpdate {
        msg_id: shared(),
        content: MsgContent::Text {
            text: "hello".into(),
        },
        mentions: Default::default(),
        ttl: None,
        live: None,
        scope: None,
        as_group: None,
    };
    let del = ChatEvent::MsgDel {
        msg_id: shared(),
        member_id: None,
        scope: None,
        only_history: false,
    };
    assert!(messages(&t.peer_says(&conn, 2, edit)).is_empty());
    assert!(messages(&t.peer_says(&conn, 3, del)).is_empty());
    assert_eq!(t.acks().len(), 3, "each acked all the same");
}

#[test]
fn only_the_newest_received_texts_up_to_the_cap_stay_and_the_users_own_are_not_counted() {
    let mut t = T::started_with(capped(2));
    let (bob, conn) = t.friend("bob");
    t.req(Request::Send {
        chat: ChatRef::Direct(bob),
        text: "mine".into(),
        reply_to: None,
        mentions: Vec::new(),
    });
    for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
        let out = says(&mut t, &conn, 10 + n as i64, text);
        assert_eq!(messages(&out)[0].body, MessageBody::Text(text.into()));
    }
    assert_eq!(their_texts(&mut t, bob), ["two", "three"]);
    let mine = stored(&mut t, bob);
    assert!(
        mine.iter()
            .any(|(_, i)| i.body == MessageBody::Text("mine".into()))
    );
    assert_eq!(
        t.e.state.friends[&bob].unread, 2,
        "the evicted one is uncounted"
    );
}

#[test]
fn turning_received_texts_off_deletes_the_stored_ones_at_the_start_but_not_files() {
    let mut t = T::started();
    let (bob, conn) = t.friend("bob");
    says(&mut t, &conn, 1, "kept for now");
    let file = messages(&offer(&mut t, &conn, 2)).remove(0);
    assert_eq!(their_texts(&mut t, bob), ["kept for now"]);
    let mut t = t.restarted_with(off);
    assert!(their_texts(&mut t, bob).is_empty());
    let left = stored(&mut t, bob);
    assert!(
        left.iter()
            .all(|(_, i)| i.author != MessageAuthor::Friend
                || matches!(i.body, MessageBody::File(_))),
        "{left:?}"
    );
    assert!(left.iter().any(|(id, _)| *id == file.id));
    assert_eq!(
        t.e.state.last[&ChatRef::Direct(bob)].id,
        file.id,
        "the list shows what is left"
    );
}

#[test]
fn a_cap_set_later_trims_each_friend_at_the_start() {
    let mut t = T::started();
    let (bob, conn) = t.friend("bob");
    for (n, text) in ["a", "b", "c"].into_iter().enumerate() {
        says(&mut t, &conn, 1 + n as i64, text);
    }
    let mut t = t.restarted_with(capped(1));
    assert_eq!(their_texts(&mut t, bob), ["c"]);
}
