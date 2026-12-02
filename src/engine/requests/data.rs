//! SendData: application data as `x.msg.new` with a content type the apps do not know, kept nowhere (Protocol.hs `MCUnknown`).

use serde_json::{Map, Value};

use crate::types::model::ChatRef;

use crate::chat::container::MsgContainer;
use crate::chat::{ChatEvent, ChatMessage, app_data};
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;
use crate::engine::requests::sized;
use crate::limits::ROLE_TO_SEND;

use super::invite::PQ;
use super::size::encode_sized;
use crate::chat::batch::encode_json_batch;
use crate::limits::{MAX_BATCH_ELEMENT_COUNT, MAX_ENCODED_MSG_LENGTH_PQ};

impl<A: AgentPort> Engine<A> {
    /// The chat's timer goes with it, so the fallback an official app shows goes when the
    /// chat's messages do.
    pub(crate) fn send_data(
        &mut self,
        chat: ChatRef,
        tag: &str,
        json: &Map<String, Value>,
        fallback: &str,
    ) -> Result<()> {
        self.send_data_as(chat, tag, json, fallback, false)
    }

    /// `signed`: in a channel, signed with the user's member key (`sign=on`).
    pub(crate) fn send_data_as(
        &mut self,
        chat: ChatRef,
        tag: &str,
        json: &Map<String, Value>,
        fallback: &str,
        signed: bool,
    ) -> Result<()> {
        if let Some(why) = app_data::refusal(tag, json) {
            return Err(fail(Code::RequestFailed, why));
        }
        let mut container = MsgContainer::simple(app_data::content(tag, json, fallback));
        container.ttl = self.outgoing_timed(chat)?.map(|t| t.ttl);
        let msg = ChatMessage::new(ChatEvent::MsgNew(container))?;
        match chat {
            ChatRef::Direct(id) => {
                let f = self.friend(id)?;
                if !f.reachable() {
                    return Err(fail(Code::RequestFailed, "not connected"));
                }
                let body = encode_sized(&msg, PQ)?;
                self.agent_send(&f.conn, f.pq, body)?;
            }
            ChatRef::Group(group) => {
                let g = self.group(group)?;
                Self::assert_my_role(&g, &ROLE_TO_SEND)?;
                sized(&msg)?;
                if g.channel.is_some() {
                    self.send_to_channel(group, &msg, signed)?;
                } else {
                    self.send_to_group(group, &msg, None)?;
                }
            }
        }
        Ok(())
    }

    /// `SendDataBatch`: the items as consecutive messages to `friend`, packed into as few
    /// SimpleX messages as fit [`MAX_ENCODED_MSG_LENGTH_PQ`] uncompressed and
    /// [`MAX_BATCH_ELEMENT_COUNT`] elements; an item that only fits compressed goes alone.
    pub(crate) fn send_data_batch(
        &mut self,
        friend: i64,
        tag: &str,
        items: &[Map<String, Value>],
        fallback: &str,
    ) -> Result<()> {
        let f = self.friend(friend)?;
        if !f.reachable() {
            return Err(fail(Code::RequestFailed, "not connected"));
        }
        let ttl = self.outgoing_timed(ChatRef::Direct(friend))?.map(|t| t.ttl);
        let mut bodies = Vec::with_capacity(items.len());
        for json in items {
            if let Some(why) = app_data::refusal(tag, json) {
                return Err(fail(Code::RequestFailed, why));
            }
            let mut container = MsgContainer::simple(app_data::content(tag, json, fallback));
            container.ttl = ttl;
            let msg = ChatMessage::new(ChatEvent::MsgNew(container))?;
            sized(&msg)?;
            let plain = msg.to_json()?;
            bodies.push(if plain.len() <= MAX_ENCODED_MSG_LENGTH_PQ {
                Packed::Plain(plain)
            } else {
                Packed::Alone(encode_sized(&msg, PQ)?)
            });
        }
        for body in pack(bodies)? {
            self.agent_send(&f.conn, f.pq, body)?;
        }
        Ok(())
    }
}

/// One item's body: its JSON, or the compressed body of one too large to share a message.
enum Packed {
    Plain(Vec<u8>),
    Alone(Vec<u8>),
}

/// The SimpleX message bodies for `items`, in order: runs of plain JSON as `[a,b]` batches
/// within the limits (one element goes bare), each compressed body alone.
fn pack(items: Vec<Packed>) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    let mut run: Vec<Vec<u8>> = Vec::new();
    // `[`, `]` and a comma before every element but the first.
    let mut run_len = 2;
    for item in items {
        match item {
            Packed::Plain(json) => {
                let full = run.len() == MAX_BATCH_ELEMENT_COUNT
                    || run_len + json.len() + usize::from(!run.is_empty())
                        > MAX_ENCODED_MSG_LENGTH_PQ;
                if full && !run.is_empty() {
                    out.push(encode_json_batch(&std::mem::take(&mut run))?);
                    run_len = 2;
                }
                run_len += json.len() + usize::from(!run.is_empty());
                run.push(json);
            }
            Packed::Alone(body) => {
                if !run.is_empty() {
                    out.push(encode_json_batch(&std::mem::take(&mut run))?);
                    run_len = 2;
                }
                out.push(body);
            }
        }
    }
    if !run.is_empty() {
        out.push(encode_json_batch(&run)?);
    }
    Ok(out)
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    fn plain(n: usize) -> Packed {
        Packed::Plain(vec![b'x'; n])
    }

    #[test]
    fn small_items_share_a_message_and_large_ones_do_not() {
        let out = pack(vec![plain(10), plain(20), plain(30)]).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), 2 + 10 + 20 + 30 + 2);
        assert_eq!(out[0][0], b'[');

        let big = MAX_ENCODED_MSG_LENGTH_PQ - 10;
        let out = pack(vec![plain(big), plain(20), plain(30)]).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].len(), big, "one element goes bare");
        assert!(out.iter().all(|b| b.len() <= MAX_ENCODED_MSG_LENGTH_PQ));

        let exact = MAX_ENCODED_MSG_LENGTH_PQ - 2;
        assert_eq!(pack(vec![plain(exact)]).unwrap()[0].len(), exact);
    }

    #[test]
    fn a_compressed_item_goes_alone_in_order() {
        let out = pack(vec![plain(5), Packed::Alone(vec![b'X'; 7]), plain(6)]).unwrap();
        assert_eq!(out, vec![vec![b'x'; 5], vec![b'X'; 7], vec![b'x'; 6]]);
    }

    #[test]
    fn a_batch_holds_at_most_255_elements() {
        let items = (0..300).map(|_| plain(1)).collect();
        let out = pack(items).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].iter().filter(|b| **b == b'x').count(), 255);
    }
}
