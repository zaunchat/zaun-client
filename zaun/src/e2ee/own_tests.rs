//! This member's own sealed messages read back: MLS never opens them, so the echo reads what was sealed, and the history what the echo kept.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::mls::SealedBody;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, MessageId};

use zaun_community_protocol::command::message::HistoryPage;
use zaun_community_protocol::command::object::{Mentions, Message, Opaque};

use super::{Groups, SENT_KEPT, Sent, Shared, State};

const COMMUNITY: CommunityId = CommunityId::from_bytes([3; 32]);
const CH: ChannelId = ChannelId::from_bytes([7; 16]);
const ME: MemberId = MemberId::from_bytes([1; 16]);
const MSG: MessageId = MessageId::from_bytes([5; 16]);

/// A one-member group: this member, alone in channel `CH`.
fn alone() -> State {
    let me = Groups::load(ME, SecretKey::generate().unwrap(), None);
    me.create(CH).unwrap();
    let mut s = State::default();
    s.groups.insert(COMMUNITY, me);
    s
}

fn text(s: &str) -> SealedBody {
    SealedBody::text(s)
}

#[test]
fn own_sealed_message_reads_its_text_on_echo_and_in_history() {
    let mut s = alone();
    let sealed = s.seal(COMMUNITY, CH, &text("hi")).unwrap().unwrap();
    // MLS itself can't open it: the sender's own message.
    assert!(s.groups[&COMMUNITY].open(CH, &sealed.0).is_err());
    let (content, _) = s.open(COMMUNITY, CH, MSG, ME, &sealed.0).unwrap().unwrap();
    assert_eq!(content, "hi");
    // Read again (the history, a second copy of the event): from what was kept.
    assert_eq!(s.plain[&COMMUNITY].get(&MSG).unwrap().content, "hi");
    let (again, _) = s.open(COMMUNITY, CH, MSG, ME, &sealed.0).unwrap().unwrap();
    assert_eq!(again, "hi");
}

#[test]
fn own_edit_echo_reads_the_new_text_not_the_old() {
    let mut s = alone();
    let first = s.seal(COMMUNITY, CH, &text("before")).unwrap().unwrap();
    s.open(COMMUNITY, CH, MSG, ME, &first.0).unwrap().unwrap();
    let edit = s.seal(COMMUNITY, CH, &text("after")).unwrap().unwrap();
    let (content, _) = s.open(COMMUNITY, CH, MSG, ME, &edit.0).unwrap().unwrap();
    assert_eq!(content, "after");
    assert_eq!(s.plain[&COMMUNITY].get(&MSG).unwrap().content, "after");
}

#[test]
fn own_sealed_bytes_under_another_author_stay_unread() {
    let mut s = alone();
    let sealed = s.seal(COMMUNITY, CH, &text("mine")).unwrap().unwrap();
    let other = MemberId::from_bytes([2; 16]);
    assert!(s.open(COMMUNITY, CH, MSG, other, &sealed.0).is_none());
    assert!(
        s.plain
            .get(&COMMUNITY)
            .is_none_or(|p| p.get(&MSG).is_none())
    );
}

#[test]
fn sent_keeps_at_most_its_bound_oldest_out() {
    let mut sent = Sent::default();
    for i in 0..=SENT_KEPT {
        sent.keep(&i.to_le_bytes(), text("x"));
    }
    assert!(sent.take(&0usize.to_le_bytes()).is_none());
    assert!(sent.take(&SENT_KEPT.to_le_bytes()).is_some());
    // Taken once: its echo reads it, a replay doesn't.
    assert!(sent.take(&SENT_KEPT.to_le_bytes()).is_none());
}

fn sealed_message(id: MessageId, sealed: &Opaque) -> Message {
    Message {
        message_id: id,
        channel_id: CH,
        sequence: 1,
        author_id: ME,
        created_at: 1,
        edited_at: None,
        content: String::new(),
        embeds: Vec::new(),
        components: Vec::new(),
        flags: 0,
        interaction_metadata: None,
        reply_to: None,
        mentions: Mentions::default(),
        attachments: Vec::new(),
        sticker_ids: Vec::new(),
        reactions: Vec::new(),
        kind: Default::default(),
        reference: None,
        pinned: false,
        sealed: Some(sealed.clone()),
    }
}

#[test]
fn history_reads_what_was_kept_and_leaves_the_unread_empty() {
    let shared = Shared::default();
    let (kept, never) = (MSG, MessageId::from_bytes([6; 16]));
    let sealed = shared.with(|s| {
        let me = Groups::load(ME, SecretKey::generate().unwrap(), None);
        me.create(CH).unwrap();
        s.groups.insert(COMMUNITY, me);
        let sealed = s.seal(COMMUNITY, CH, &text("hi")).unwrap().unwrap();
        s.open(COMMUNITY, CH, kept, ME, &sealed.0).unwrap().unwrap();
        sealed
    });
    let mut page = HistoryPage {
        messages: vec![
            sealed_message(kept, &sealed),
            sealed_message(never, &sealed),
        ],
        has_more: false,
        floor: 0,
    };
    shared.open_history(COMMUNITY, &mut page);
    assert_eq!(page.messages[0].content, "hi");
    assert_eq!(page.messages[1].content, "");
}
