//! The `Client` class JS gets (`ZaunClient` in Rust): start, events, the cache, typed calls, `command` for any
//! other, save and close.

use std::rc::Rc;

use command::object::Embed;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use zaun_community_protocol::client::member::InvitePayload;
use zaun_community_protocol::client::owner::{HostInfo, generate_recovery_key, generate_root_key};
use zaun_community_protocol::command::{self, Body};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};
use zaun_community_protocol::keys::PublicKey;

use super::convert::{error, failure, from_js, plain, to_js};
use super::shared::{Input, Shared};
use super::timer::Timer;
use crate::driver::{Driver, Request, Shares};
use crate::error::Error;
use crate::store::Store;
use crate::sx::Sx;
use crate::wire::DATA_TAG;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** What `on`, `once` and `off` take. Ids are base64url strings; data objects use the
 * protocol's snake_case field names. */
export type ZaunEvent =
  | "ready" | "message" | "update" | "removed" | "moving" | "moved" | "moveRefused"
  | "disconnected" | "offline" | "online" | "warning" | "resync" | "change"
  | "downloadProgress" | "messageSent" | "messageSendFailed" | "rateLimited"
  | "rateLimitCleared";

/** What a call rejects with: a lowercase `code` for a local failure (`timeout`, `closed`,
 * `bad_link`, `unknown_community`, `protocol`, …), or the host's own code (`FORBIDDEN`,
 * `RATE_LIMITED`, …) with the `command` it refused and the whole error `body`. `BLOCKED` (a
 * review bot refused a post or edit) carries the bot's `reason` instead of a body. */
export type ZaunError = { code: string; detail: string; command?: string; body?: unknown; reason?: string };
"#;

/// A Zaun client in this tab or process: one SimpleX client underneath and a post-quantum
/// connection per community to its host. Methods return Promises that reject with a
/// `ZaunError`.
#[wasm_bindgen(js_name = RawClient)]
pub struct ZaunClient {
    pub(super) shared: Rc<Shared>,
}

pub(super) fn id<T: DeserializeOwned>(text: &str, what: &str) -> Result<T, JsValue> {
    serde_json::from_value(Value::String(text.to_owned()))
        .map_err(|_| failure("bad_argument", format!("{what} is not a valid id")))
}

fn opt_id<T: DeserializeOwned>(text: Option<String>, what: &str) -> Result<Option<T>, JsValue> {
    text.map(|t| id(&t, what)).transpose()
}

pub(super) fn rejected(e: &JsValue) -> js_sys::Promise {
    js_sys::Promise::reject(e)
}

/// A whole number of milliseconds from `options[name]`, or `default`.
#[allow(clippy::cast_possible_truncation, reason = "whole milliseconds")]
fn millis(options: &JsValue, name: &str, default: i64) -> i64 {
    js_sys::Reflect::get(options, &name.into())
        .ok()
        .and_then(|v| v.as_f64())
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .map_or(default, |ms| ms as i64)
}

/// The start options as the SimpleX client takes them, with Zaun's data tag added.
fn simplex_options(options: &JsValue) -> Result<JsValue, JsValue> {
    if !options.is_object() {
        return Err(failure("bad_argument", "start takes an options object"));
    }
    let copy = js_sys::Object::assign(&js_sys::Object::new(), options.unchecked_ref());
    let tags = js_sys::Array::new();
    if let Ok(given) = js_sys::Reflect::get(options, &"dataTags".into())
        && js_sys::Array::is_array(&given)
    {
        for t in js_sys::Array::from(&given).iter() {
            tags.push(&t);
        }
    }
    tags.push(&DATA_TAG.into());
    js_sys::Reflect::set(&copy, &"dataTags".into(), &tags)?;
    Ok(copy.into())
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Starts the SimpleX client (`key`, `name`, `relays`, `tunnel`, `snapshot`, `changes`,
    /// … as `simplex-client`'s `Client.start` takes them) and the Zaun driver over it.
    /// `commandTimeout` (60 000 ms) bounds each command, `joinTimeout` (120 000 ms) a join or
    /// a community creation. It resolves once the store is loaded: `saved()` then lists the
    /// communities kept in it, which reconnect by themselves, each saying `ready`.
    #[wasm_bindgen(unchecked_return_type = "Promise<RawClient>")]
    pub fn start(options: JsValue) -> js_sys::Promise {
        let client = match Self::open(&options) {
            Ok(client) => client,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&client.shared);
        let js = JsValue::from(client);
        js_sys::Promise::new(&mut |resolve, _| {
            *shared.started.borrow_mut() = Some((resolve, js.clone()));
        })
    }

    /// The communities kept in the store, connected or not: after a restart, the ones this
    /// client is still a member of.
    pub fn saved(&self) -> Vec<String> {
        Store::new(self.shared.port.clone())
            .load_all()
            .iter()
            .map(|s| s.community_id.to_b64())
            .collect()
    }

    /// Calls `handler` for each `name` event: `ready` (`{community}`: connected, cache
    /// loaded), `message`, `update` (`{community, channel, actor, type, event}`, after the
    /// cache applied it), `removed`, `moving`, `moved`, `moveRefused`, `disconnected`,
    /// `offline`, `online`, `warning` and `change` (the store changed: `save` or
    /// `saveChanges` it).
    pub fn on(
        &self,
        #[wasm_bindgen(unchecked_param_type = "ZaunEvent")] name: &str,
        handler: js_sys::Function,
    ) {
        self.add(name, handler, false);
    }

    /// Stops calling `handler` for `name`.
    pub fn off(
        &self,
        #[wasm_bindgen(unchecked_param_type = "ZaunEvent")] name: &str,
        handler: &js_sys::Function,
    ) {
        if let Some(list) = self.shared.handlers.borrow_mut().get_mut(name) {
            list.retain(|(f, _)| f != handler);
        }
        if name == "change" {
            self.shared.sx.off("change", handler);
        }
    }

    /// The next `name` event: `handler`, if given, runs for it once, and the promise
    /// resolves with what it carries.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn once(
        &self,
        #[wasm_bindgen(unchecked_param_type = "ZaunEvent")] name: &str,
        handler: Option<js_sys::Function>,
    ) -> js_sys::Promise {
        if let Some(h) = handler {
            self.add(name, h, true);
        }
        let mut resolve = None;
        let p = js_sys::Promise::new(&mut |r, _| resolve = Some(r));
        if let Some(r) = resolve {
            self.add(name, r, true);
        }
        p
    }

    /// The SimpleX client underneath (`SimplexClient`), for what Zaun does not wrap.
    #[wasm_bindgen(getter)]
    pub fn simplex(&self) -> simplex_client::wasm::Client {
        self.shared.sx.handle()
    }

    /// The communities this client belongs to.
    pub fn communities(&self) -> Vec<String> {
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.keys().map(CommunityId::to_b64).collect()
    }

    /// A copy of a community's cache (`id`, `me`, `is_owner`, `profile`, `channels`, `roles`,
    /// `members`, `attachments`), or `null`.
    pub fn community(&self, community: &str) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(cache.get(&c).map_or(JsValue::NULL, plain))
    }

    /// What this member may do in `community` (or in `channel`), as the cache sees it:
    /// `{ permissions, timed_out, waiting }` with the effective permission bits as a decimal string, or `null`
    /// for a member not in the cache. The host still decides.
    pub fn permissions(
        &self,
        community: &str,
        member: Option<String>,
        channel: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let channel: Option<ChannelId> = opt_id(channel, "channel")?;
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(community) = cache.get(&c) else {
            return Ok(JsValue::NULL);
        };
        let member: MemberId = match member {
            Some(m) => id(&m, "member")?,
            None => community.me,
        };
        let now = u64::try_from(super::shared::wall_ms()).unwrap_or(0);
        Ok(community
            .permissions(&member, channel.as_ref(), now)
            .map_or(JsValue::NULL, |r| {
                plain(&json!({
                    "permissions": r.effective,
                    "timed_out": r.timed_out,
                    "waiting": r.waiting,
                }))
            }))
    }

    /// Joins a community with an invitation link (`zaun://join/…`) under `displayName`, and
    /// resolves with its id once the host admitted this member; `ready` follows.
    #[wasm_bindgen(unchecked_return_type = "Promise<string>")]
    pub fn join(&self, link: &str, display_name: &str) -> js_sys::Promise {
        let Ok(link) = InvitePayload::parse(link.trim()) else {
            return rejected(&error(&Error::BadLink));
        };
        let name = display_name.to_owned();
        self.shared.ask(
            |reply| Request::Join {
                link: Box::new(link),
                name,
                reply,
            },
            |c: CommunityId| Ok(c.to_b64().into()),
            self.shared.join_timeout_ms,
            "the join",
        )
    }

    /// Creates a community named `name` on the host at `hostAddress` whose public key is
    /// `hostKey` (what `zaun-host id` prints), as its owner `displayName`. The root key and
    /// the recovery key (the next root key the community id commits to) are made here and
    /// kept in the store: the root key is the community's identity, so save the store, and
    /// have the user export the recovery key (`exportRecoveryKey`) and keep it elsewhere.
    #[wasm_bindgen(js_name = createCommunity, unchecked_return_type = "Promise<string>")]
    pub fn create_community(
        &self,
        host_address: &str,
        host_key: &str,
        name: &str,
        display_name: &str,
    ) -> js_sys::Promise {
        let key: PublicKey = match serde_json::from_value(Value::String(host_key.to_owned())) {
            Ok(k) => k,
            Err(_) => return rejected(&failure("bad_argument", "hostKey is not a host key")),
        };
        let (Ok(root), Ok(recovery)) = (generate_root_key(), generate_recovery_key()) else {
            return rejected(&failure("protocol", "no randomness"));
        };
        let host = HostInfo::new(key, vec![host_address.to_owned()]);
        let (name, display_name) = (name.to_owned(), display_name.to_owned());
        self.shared.ask(
            |reply| Request::Create {
                host,
                name,
                display_name,
                root,
                recovery,
                reply,
            },
            |c: CommunityId| Ok(c.to_b64().into()),
            self.shared.join_timeout_ms,
            "the community creation",
        )
    }

    /// Sends any command by its name (`"channel.update"`, …) with its body as the
    /// specification writes it, and resolves with the response body. `channel` is the
    /// envelope's channel, for channel commands.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn command(
        &self,
        community: &str,
        channel: Option<String>,
        name: &str,
        body: JsValue,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, opt_id::<ChannelId>(channel, "channel")?)));
        match target {
            Ok((c, ch)) => self.named(c, ch, name, from_js(&body)),
            Err(e) => rejected(&e),
        }
    }

    /// Asks `member` of `community` for a direct message (ADR-0025); once they accept, this
    /// client joins the contact by `persona` (`{ name, picture?: { bytes, mime } }`, for that
    /// contact only). Resolves with the request object.
    #[wasm_bindgen(js_name = sendDmRequest, unchecked_return_type = "Promise<any>")]
    pub fn send_dm_request(
        &self,
        community: &str,
        member: &str,
        note: Option<String>,
        persona: JsValue,
    ) -> js_sys::Promise {
        let args = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<MemberId>(member, "member")?, persona_of(&persona)?)));
        let (community, member, persona) = match args {
            Ok(a) => a,
            Err(e) => return rejected(&e),
        };
        self.shared.ask(
            |reply| Request::DmAsk {
                community,
                member,
                note,
                persona,
                reply,
            },
            |r: zaun_community_protocol::client::Response| {
                let v = r
                    .decode::<command::dm_request::Send>()
                    .map_err(|e| crate::error::refused("dm.request.send", e))?;
                Ok(plain(&v))
            },
            self.shared.timeout_ms,
            "dm.request.send",
        )
    }

    /// Accepts `request` (the request object, made to this member) by `persona`: checks it,
    /// makes a one-time invitation for that person only and answers with it sealed.
    #[wasm_bindgen(js_name = acceptDmRequest, unchecked_return_type = "Promise<void>")]
    pub fn accept_dm_request(
        &self,
        community: &str,
        request: JsValue,
        persona: JsValue,
    ) -> js_sys::Promise {
        let args = id::<CommunityId>(community, "community").and_then(|c| {
            let request: command::dm_request::DmRequest = serde_json::from_value(from_js(&request))
                .map_err(|e| failure("bad_argument", format!("not a request: {e}")))?;
            Ok((c, Box::new(request), persona_of(&persona)?))
        });
        let (community, request, persona) = match args {
            Ok(a) => a,
            Err(e) => return rejected(&e),
        };
        self.shared.ask(
            |reply| Request::DmAccept {
                community,
                request,
                persona,
                reply,
            },
            |r: zaun_community_protocol::client::Response| {
                r.decode::<command::dm_request::Accept>()
                    .map_err(|e| crate::error::refused("dm.request.accept", e))?;
                Ok(JsValue::UNDEFINED)
            },
            self.shared.timeout_ms * 3,
            "dm.request.accept",
        )
    }

    /// A one-time SimpleX link by `persona`, for anyone (the official SimpleX app too).
    #[wasm_bindgen(js_name = contactLink, unchecked_return_type = "Promise<string>")]
    pub fn contact_link(&self, persona: JsValue) -> js_sys::Promise {
        let persona = match persona_of(&persona) {
            Ok(p) => p,
            Err(e) => return rejected(&e),
        };
        self.shared.ask(
            |reply| Request::ContactLink { persona, reply },
            |link: String| Ok(JsValue::from_str(&link)),
            self.shared.timeout_ms * 3,
            "the contact link",
        )
    }

    /// Connects through a SimpleX link (a one-time link or an address) by `persona`.
    #[wasm_bindgen(js_name = openContactLink, unchecked_return_type = "Promise<void>")]
    pub fn open_contact_link(&self, link: &str, persona: JsValue) -> js_sys::Promise {
        let persona = match persona_of(&persona) {
            Ok(p) => p,
            Err(e) => return rejected(&e),
        };
        let link = link.to_owned();
        self.shared.ask(
            |reply| Request::OpenContactLink {
                link,
                persona,
                reply,
            },
            |()| Ok(JsValue::UNDEFINED),
            self.shared.timeout_ms,
            "the contact link",
        )
    }

    /// Accepts request `request` through the user's SimpleX address by `persona`.
    #[wasm_bindgen(js_name = acceptContactRequest, unchecked_return_type = "Promise<void>")]
    pub fn accept_contact_request(&self, request: f64, persona: JsValue) -> js_sys::Promise {
        let persona = match persona_of(&persona) {
            Ok(p) => p,
            Err(e) => return rejected(&e),
        };
        if !(request.is_finite() && request.fract() == 0.0) {
            return rejected(&failure("bad_argument", "request is not an id"));
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a whole number, checked above"
        )]
        let request = request as i64;
        self.shared.ask(
            |reply| Request::ContactAccept {
                request,
                persona,
                reply,
            },
            |()| Ok(JsValue::UNDEFINED),
            self.shared.timeout_ms,
            "the contact request",
        )
    }

    /// Posts `content` in `channel`.
    #[wasm_bindgen(js_name = sendMessage, unchecked_return_type = "Promise<any>")]
    pub fn send_message(&self, community: &str, channel: &str, content: &str) -> js_sys::Promise {
        self.in_channel(
            community,
            channel,
            <command::message::Send as Body>::NAME,
            json!({ "content": content }),
        )
    }

    /// Posts `content` in `channel` as an answer to message `to`.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn reply(
        &self,
        community: &str,
        channel: &str,
        to: &str,
        content: &str,
    ) -> js_sys::Promise {
        let body = json!({ "content": content, "reply_to": to });
        self.in_channel(
            community,
            channel,
            <command::message::Send as Body>::NAME,
            body,
        )
    }

    /// Replaces the text of one of this member's messages.
    #[wasm_bindgen(js_name = editMessage, unchecked_return_type = "Promise<any>")]
    pub fn edit_message(
        &self,
        community: &str,
        channel: &str,
        message: &str,
        content: &str,
    ) -> js_sys::Promise {
        let body = json!({ "message_id": message, "content": content });
        self.in_channel(
            community,
            channel,
            <command::message::Edit as Body>::NAME,
            body,
        )
    }

    /// Checks `embeds` (the protocol's shape; a picture not uploaded yet may name any
    /// well-formed attachment id) by the protocol's rules, and that `community`'s host keeps
    /// embeds: what `send` does before it uploads anything. Throws a `ZaunError`-shaped value
    /// (`protocol`, `bad_argument`, `unknown_community`, `unsupported`).
    #[wasm_bindgen(js_name = checkEmbeds)]
    pub fn check_embeds(&self, community: &str, embeds: JsValue) -> Result<(), JsValue> {
        let c: CommunityId = id(community, "community")?;
        self.embeds_for(c, &from_js(&embeds)).map(drop)
    }

    /// Posts a message as `message.send` takes it: `{ content, embeds?, attachments?, mentions?,
    /// reply_to? }`, with attachments uploaded before (`upload`) and every embed picture one
    /// of them. Embeds are refused (`unsupported`) for a host that does not keep them.
    #[wasm_bindgen(js_name = sendMessageWith, unchecked_return_type = "Promise<any>")]
    pub fn send_message_with(
        &self,
        community: &str,
        channel: &str,
        message: JsValue,
    ) -> js_sys::Promise {
        let body = from_js(&message);
        let checked = id::<CommunityId>(community, "community").and_then(|c| {
            self.embeds_for(c, &body["embeds"])?;
            self.stickers_for(c, &body["sticker_ids"])
        });
        match checked {
            Ok(_) => self.in_channel(
                community,
                channel,
                <command::message::Send as Body>::NAME,
                body,
            ),
            Err(e) => rejected(&e),
        }
    }

    /// Edits one of this member's messages: `{ content, embeds?, mentions? }`. Without
    /// `embeds` they stay; `[]` removes them; new ones may show only attachments the message
    /// has. Without `mentions` they stay; given, they replace them all (an empty set clears).
    #[wasm_bindgen(js_name = editMessageWith, unchecked_return_type = "Promise<any>")]
    pub fn edit_message_with(
        &self,
        community: &str,
        channel: &str,
        message: &str,
        edit: JsValue,
    ) -> js_sys::Promise {
        let edit = from_js(&edit);
        let body = crate::edit::body(message, &edit);
        let checked = id::<CommunityId>(community, "community")
            .and_then(|c| self.embeds_for(c, &edit["embeds"]));
        match checked {
            Ok(_) => self.in_channel(
                community,
                channel,
                <command::message::Edit as Body>::NAME,
                body,
            ),
            Err(e) => rejected(&e),
        }
    }

    /// Deletes a message (one's own, or any with `MANAGE_MESSAGES`).
    #[wasm_bindgen(js_name = deleteMessage, unchecked_return_type = "Promise<any>")]
    pub fn delete_message(&self, community: &str, channel: &str, message: &str) -> js_sys::Promise {
        let body = json!({ "message_id": message });
        self.in_channel(
            community,
            channel,
            <command::message::Delete as Body>::NAME,
            body,
        )
    }

    /// Adds `emoji` to a message as this member.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn react(
        &self,
        community: &str,
        channel: &str,
        message: &str,
        emoji: &str,
    ) -> js_sys::Promise {
        let body = json!({ "message_id": message, "emoji": emoji });
        self.in_channel(
            community,
            channel,
            <command::message::ReactionAdd as Body>::NAME,
            body,
        )
    }

    /// Takes this member's `emoji` off a message.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn unreact(
        &self,
        community: &str,
        channel: &str,
        message: &str,
        emoji: &str,
    ) -> js_sys::Promise {
        let body = json!({ "message_id": message, "emoji": emoji });
        self.in_channel(
            community,
            channel,
            <command::message::ReactionRemove as Body>::NAME,
            body,
        )
    }

    /// A page of `channel`'s messages before sequence `before` (the newest below it, or of
    /// all), or with `after` the oldest above it; oldest first either way. With both, the
    /// oldest between them (`after < before`).
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn history(
        &self,
        community: &str,
        channel: &str,
        before: Option<f64>,
        limit: u32,
        after: Option<f64>,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        let (c, ch) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let page = command::message::History {
            before: before.map(whole),
            after: after.map(whole),
            limit,
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let mut out = shared.command(c, Some(ch), page).await?;
            // Encrypted channels: the text this member read, which the host never had.
            shared.e2ee.open_history(c, &mut out);
            Ok(plain(&out))
        })
    }

    /// Loads every member into the cache, a page at a time; resolves with how many.
    #[wasm_bindgen(js_name = fetchMembers, unchecked_return_type = "Promise<number>")]
    pub fn fetch_members(&self, community: &str) -> js_sys::Promise {
        let c: CommunityId = match id(community, "community") {
            Ok(c) => c,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let ids = member_pages(&shared, c, json!({})).await?;
            Ok(u32::try_from(ids.len()).unwrap_or(u32::MAX).into())
        })
    }

    /// Loads the members who joined after `sinceMs` (raid triage: `member.list` by join
    /// time) into the cache; resolves with their ids, oldest first.
    #[wasm_bindgen(
        js_name = fetchMembersJoinedAfter,
        unchecked_return_type = "Promise<string[]>"
    )]
    pub fn fetch_members_joined_after(&self, community: &str, since_ms: f64) -> js_sys::Promise {
        let c: CommunityId = match id(community, "community") {
            Ok(c) => c,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&self.shared);
        let filter = json!({ "order": "joined", "joined_after": whole(since_ms) });
        wasm_bindgen_futures::future_to_promise(async move {
            let ids = member_pages(&shared, c, filter).await?;
            let ids: Vec<String> = ids.iter().map(MemberId::to_b64).collect();
            Ok(plain(&ids))
        })
    }

    /// Adds and removes roles of `member`.
    #[wasm_bindgen(js_name = setRoles, unchecked_return_type = "Promise<any>")]
    pub fn set_roles(
        &self,
        community: &str,
        member: &str,
        add: Vec<String>,
        remove: Vec<String>,
    ) -> js_sys::Promise {
        let body = json!({ "member_id": member, "add": add, "remove": remove });
        self.in_community(
            community,
            <command::member::RolesUpdate as Body>::NAME,
            body,
        )
    }

    /// Removes `member`; they may join again with a new invitation.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn kick(&self, community: &str, member: &str, reason: Option<String>) -> js_sys::Promise {
        let body = json!({ "member_id": member, "reason": reason });
        self.in_community(community, <command::member::Kick as Body>::NAME, body)
    }

    /// Removes `member` and keeps them out.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn ban(&self, community: &str, member: &str, reason: Option<String>) -> js_sys::Promise {
        let body = json!({
            "member_id": member, "reason": reason, "delete_messages_s": 0, "revoke_invites": false,
        });
        self.in_community(community, <command::member::BanMember as Body>::NAME, body)
    }

    /// Times `member` out until `untilMs` (ms since the epoch), or lifts it with `null`.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn timeout(
        &self,
        community: &str,
        member: &str,
        until_ms: Option<f64>,
        reason: Option<String>,
    ) -> js_sys::Promise {
        let body = json!({ "member_id": member, "until": until_ms.map(whole), "reason": reason });
        self.in_community(community, <command::member::Timeout as Body>::NAME, body)
    }

    /// Leaves `community`; once the host accepts, it is forgotten (state and member key) and
    /// `removed` follows with `{ t: "left" }`.
    #[wasm_bindgen(unchecked_return_type = "Promise<any>")]
    pub fn leave(&self, community: &str) -> js_sys::Promise {
        self.in_community(
            community,
            <command::community::Leave as Body>::NAME,
            json!({}),
        )
    }

    /// Creates a channel: `kind` is `"text"`, `"announcement"`, `"voice"` or `"category"`.
    #[wasm_bindgen(js_name = createChannel, unchecked_return_type = "Promise<any>")]
    pub fn create_channel(
        &self,
        community: &str,
        name: &str,
        kind: &str,
        parent: Option<String>,
    ) -> js_sys::Promise {
        // The protocol writes a kind as `{"t": "text"}`.
        let body = json!({ "kind": { "t": kind }, "name": name, "parent_id": parent });
        self.in_community(community, <command::channel::Create as Body>::NAME, body)
    }

    /// Deletes a channel or category.
    #[wasm_bindgen(js_name = deleteChannel, unchecked_return_type = "Promise<any>")]
    pub fn delete_channel(&self, community: &str, channel: &str) -> js_sys::Promise {
        let body = json!({ "channel_id": channel });
        self.in_channel(
            community,
            channel,
            <command::channel::Delete as Body>::NAME,
            body,
        )
    }

    /// Creates a role with `permissions` as a decimal string of permission bits.
    #[wasm_bindgen(js_name = createRole, unchecked_return_type = "Promise<any>")]
    pub fn create_role(&self, community: &str, name: &str, permissions: &str) -> js_sys::Promise {
        let body = json!({ "name": name, "permissions": permissions });
        self.in_community(community, <command::role::Create as Body>::NAME, body)
    }

    /// Deletes a role.
    #[wasm_bindgen(js_name = deleteRole, unchecked_return_type = "Promise<any>")]
    pub fn delete_role(&self, community: &str, role: &str) -> js_sys::Promise {
        self.in_community(
            community,
            <command::role::Delete as Body>::NAME,
            json!({ "role_id": role }),
        )
    }

    /// Makes an invitation link for `maxUses` joins (0: no limit), expiring after
    /// `expiresInS` seconds if given. The link is a secret: give it only to who should join.
    #[wasm_bindgen(js_name = createInvite, unchecked_return_type = "Promise<string>")]
    pub fn create_invite(
        &self,
        community: &str,
        max_uses: u32,
        expires_in_s: Option<f64>,
    ) -> js_sys::Promise {
        let body = json!({ "max_uses": max_uses, "expires_in_s": expires_in_s.map(whole) });
        let p = self.in_community(community, <command::invite::Create as Body>::NAME, body);
        wasm_bindgen_futures::future_to_promise(async move {
            let created = JsFuture::from(p).await?;
            js_sys::Reflect::get(&created, &"link".into())
        })
    }

    /// The fingerprint of `member`'s key in `community` (this member's own, or the one pinned
    /// on first sight), to compare out of band; `null` when none is known.
    #[wasm_bindgen(js_name = memberKeyFingerprint)]
    pub fn member_key_fingerprint(
        &self,
        community: &str,
        member: &str,
    ) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let m: MemberId = id(member, "member")?;
        let me = (self.shared.cache.lock().ok()).and_then(|cache| cache.get(&c).map(|x| x.me));
        let hash = if me == Some(m) {
            let store = Store::new(self.shared.port.clone());
            store
                .load_key(&c, "member.key")
                .ok()
                .map(|k| crate::pins::key_hash(&k.public_key()))
        } else {
            (self.shared.driver.try_borrow().ok())
                .as_ref()
                .and_then(|d| d.as_ref())
                .and_then(|d| d.pins.lock().ok()?.get(&c)?.get(&m).copied())
        };
        Ok(hash.map_or(JsValue::NULL, |h| crate::pins::fingerprint(&h).into()))
    }

    /// Follows `community` to the host the owner named, when no descriptor update arrived;
    /// resolves with the new host's id.
    #[wasm_bindgen(unchecked_return_type = "Promise<string>")]
    pub fn follow(&self, community: &str, host_address: &str, host_key: &str) -> js_sys::Promise {
        let c: CommunityId = match id(community, "community") {
            Ok(c) => c,
            Err(e) => return rejected(&e),
        };
        let key: PublicKey = match serde_json::from_value(Value::String(host_key.to_owned())) {
            Ok(k) => k,
            Err(_) => return rejected(&failure("bad_argument", "hostKey is not a host key")),
        };
        let host = HostInfo::new(key, vec![host_address.to_owned()]);
        self.shared.ask(
            |reply| Request::Follow {
                community: c,
                host,
                reply,
            },
            |h: zaun_community_protocol::ids::HostId| Ok(h.to_b64().into()),
            self.shared.join_timeout_ms,
            "the move to the new host",
        )
    }

    /// As the owner, hands `community` to the host at `hostAddress` whose key is `hostKey`,
    /// and resolves with `{descriptor, delegation}` for `zaun-host import --descriptor`.
    #[wasm_bindgen(js_name = handOff, unchecked_return_type = "Promise<any>")]
    pub fn hand_off(&self, community: &str, host_address: &str, host_key: &str) -> js_sys::Promise {
        let c: CommunityId = match id(community, "community") {
            Ok(c) => c,
            Err(e) => return rejected(&e),
        };
        let key: PublicKey = match serde_json::from_value(Value::String(host_key.to_owned())) {
            Ok(k) => k,
            Err(_) => return rejected(&failure("bad_argument", "hostKey is not a host key")),
        };
        let Ok(root) = Store::new(self.shared.port.clone()).load_key(&c, "root.key") else {
            return rejected(&failure(
                "protocol",
                "this client does not hold the root key",
            ));
        };
        let host = HostInfo::new(key, vec![host_address.to_owned()]);
        self.shared.ask(
            |reply| Request::HandOff {
                community: c,
                host,
                root,
                reply,
            },
            |h: crate::HandOff| Ok(plain(&h)),
            self.shared.timeout_ms,
            "the hand-off",
        )
    }

    /// Posts `content` with attachments uploaded before (their ids).
    #[wasm_bindgen(js_name = sendWithAttachments, unchecked_return_type = "Promise<any>")]
    pub fn send_with_attachments(
        &self,
        community: &str,
        channel: &str,
        content: &str,
        attachments: Vec<String>,
    ) -> js_sys::Promise {
        let body = json!({ "content": content, "attachments": attachments });
        self.in_channel(
            community,
            channel,
            <command::message::Send as Body>::NAME,
            body,
        )
    }

    /// Downloads one of a message's `attachments` (as the `message` event carries it) and
    /// resolves with `{ name, bytes }` once its size and SHA3-256 match the attachment's.
    #[wasm_bindgen(unchecked_return_type = "Promise<{ name: string, bytes: Uint8Array }>")]
    pub fn download(&self, community: &str, channel: &str, attachment: JsValue) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        let (c, ch) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let a: command::object::Attachment = match serde_json::from_value(from_js(&attachment)) {
            Ok(a) => a,
            Err(_) => return rejected(&failure("bad_argument", "not an attachment")),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let id = a.attachment_id;
            let name = crate::files::safe_name(&a.name);
            let sx = shared.sx.handle();
            let expected = (a.size, a.sha3_256.clone());
            let arrival = shared.ask(
                |reply| Request::Expect {
                    community: c,
                    attachment: Box::new(a),
                    dest: std::path::PathBuf::new(),
                    reply,
                },
                move |path: std::path::PathBuf| {
                    let (_, bytes) = sx
                        .files_take(&path)
                        .ok_or(Error::Transfer("the file is no longer in memory"))?;
                    let out = js_sys::Object::new();
                    let _ = js_sys::Reflect::set(&out, &"name".into(), &name.as_str().into());
                    let bytes = js_sys::Uint8Array::from(bytes.as_slice());
                    let _ = js_sys::Reflect::set(&out, &"bytes".into(), &bytes);
                    Ok(out.into())
                },
                shared.transfer_timeout_ms,
                "the download",
            );
            let body = command::attachment::Download { attachment_id: id };
            let checked = match shared.command(c, Some(ch), body).await {
                Ok(h) if h.size == expected.0 && h.sha3_256 == expected.1 => Ok(()),
                Ok(_) => Err(error(&Error::Transfer(
                    "the host's attachment differs from the message's",
                ))),
                Err(e) => Err(e),
            };
            let got = match checked {
                Ok(()) => JsFuture::from(arrival).await,
                Err(e) => {
                    // Forgotten below, it settles soon; nobody else is waiting for it.
                    wasm_bindgen_futures::spawn_local(async move {
                        let _ = JsFuture::from(arrival).await;
                    });
                    Err(e)
                }
            };
            if got.is_err() {
                shared.tell_driver(Request::Forget(id));
            }
            got
        })
    }

    /// Opens one of a message's `attachments` to read while it downloads, and resolves with a
    /// `RawAttachmentReader` once its first chunk is here and the file's length is the
    /// attachment's. Each read is plaintext of chunks checked against the file's description
    /// (sent by the host over this connection); `verified()` settles once every chunk went
    /// through the whole-file checks and the file's size and SHA3-256 are the attachment's.
    /// The host's `attachment.download` permission and limits apply as for `download`.
    #[wasm_bindgen(
        js_name = openAttachment,
        unchecked_return_type = "Promise<RawAttachmentReader>"
    )]
    pub fn open_attachment(
        &self,
        community: &str,
        channel: &str,
        attachment: JsValue,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        let (c, ch) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let a: command::object::Attachment = match serde_json::from_value(from_js(&attachment)) {
            Ok(a) => a,
            Err(_) => return rejected(&failure("bad_argument", "not an attachment")),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let id = a.attachment_id;
            // Unbounded: the driver answers twice at most and never waits on it.
            let (tx, rx) = crossbeam_channel::unbounded();
            shared.tell_driver(Request::ExpectStream {
                community: c,
                attachment: Box::new(a.clone()),
                reply: tx,
            });
            // Made before the command: dropped unsettled, it closes a stream the offer opened.
            let poll = super::reader_open::opened(&shared, rx, a.clone());
            let body = command::attachment::Download { attachment_id: id };
            let checked = match shared.command(c, Some(ch), body).await {
                Ok(h) if h.size == a.size && h.sha3_256 == a.sha3_256 => Ok(()),
                Ok(_) => Err(error(&Error::Transfer(
                    "the host's attachment differs from the message's",
                ))),
                Err(e) => Err(e),
            };
            let got = match checked {
                Ok(()) => {
                    let wait = shared.transfer_timeout_ms;
                    JsFuture::from(shared.watch(poll, wait, "the attachment's first chunk")).await
                }
                Err(e) => Err(e),
            };
            if got.is_err() {
                shared.tell_driver(Request::Forget(id));
            }
            got
        })
    }

    /// Joins the voice channel `channel` and resolves with its `Voice` once the stay began.
    /// `options`: `track` (a `MediaStreamTrack` of audio to send; `voice.setTrack` later),
    /// `selfMute`, `selfDeaf`, and `allowDirect` (a direct path, where the host allows one: it
    /// shows participants each other's addresses). Media is relayed through the host's TURN
    /// server otherwise, and the join fails when no relay can be had. Every frame is sealed
    /// end to end (SFrame, post-quantum key exchange) in this module; a browser that cannot
    /// hand its frames over is refused (`unsupported`), as is Node.js for now.
    #[wasm_bindgen(js_name = joinVoice, unchecked_return_type = "Promise<RawVoice>")]
    pub fn join_voice(&self, community: &str, channel: &str, options: JsValue) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        let (c, ch) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(super::voice::join(shared, c, ch, options))
    }

    /// The whole store, Zaun's communities and keys included, sealed under the key, for
    /// `Client.start({snapshot})` later.
    pub fn save(&self) -> Result<Vec<u8>, JsValue> {
        self.flush_state();
        self.shared.sx.save()
    }

    /// Only what changed since the last `save` or `saveChanges`, sealed, as `simplex-client`'s
    /// `saveChanges`.
    #[wasm_bindgen(js_name = saveChanges)]
    pub fn save_changes(&self) -> Result<Vec<u8>, JsValue> {
        self.flush_state();
        self.shared.sx.save_changes()
    }

    /// Saves, closes every connection and the SimpleX client; waiting calls reject with
    /// `closed`. A voice stay ends at once (nothing more is sent); the promise resolves once
    /// the host was told (`voice.leave`, at most 3 s) and everything is closed.
    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn close(&self) -> js_sys::Promise {
        let left = self.shared.end_all_voices();
        let shared = Rc::clone(&self.shared);
        if left.is_empty() {
            shared.stop();
            shared.sx.close();
            return js_sys::Promise::resolve(&JsValue::UNDEFINED);
        }
        wasm_bindgen_futures::future_to_promise(async move {
            for community in left {
                let leave = command::voice::Leave {};
                let _ = shared.command_within(community, None, leave, 3_000).await;
            }
            shared.stop();
            shared.sx.close();
            Ok(JsValue::UNDEFINED)
        })
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a JS number meant as a whole count"
)]
fn whole(n: f64) -> u64 {
    n.max(0.0) as u64
}

/// Every page of `member.list` with `filter`'s fields, into the cache; the members' ids.
async fn member_pages(
    shared: &Rc<Shared>,
    c: CommunityId,
    filter: Value,
) -> Result<Vec<MemberId>, JsValue> {
    let mut after: Option<String> = None;
    let mut ids = Vec::new();
    loop {
        let mut body = json!({ "after": after, "limit": 100 });
        if let (Some(b), Some(f)) = (body.as_object_mut(), filter.as_object()) {
            b.extend(f.clone());
        }
        let page = JsFuture::from(named(
            shared,
            c,
            None,
            <command::member::List as Body>::NAME,
            body,
        ))
        .await?;
        let page = from_js(&page);
        let members = page["members"].as_array().cloned().unwrap_or_default();
        if let Ok(mut cache) = shared.cache.lock()
            && let Some(community) = cache.get_mut(&c)
        {
            for m in members {
                if let Ok(m) = serde_json::from_value::<command::object::Member>(m) {
                    ids.push(m.member_id);
                    community.members.insert(m.member_id, m);
                }
            }
        }
        match page["next"].as_str() {
            Some(next) => after = Some(next.to_owned()),
            None => return Ok(ids),
        }
    }
}

pub(super) fn named(
    shared: &Rc<Shared>,
    community: CommunityId,
    channel: Option<ChannelId>,
    name: &str,
    body: Value,
) -> js_sys::Promise {
    // DM: the request body is kept for the answer's cache update.
    let request = body_for_dm(name, &body);
    let (send, kind) = match crate::named::named(name, body, community, channel) {
        Ok(s) => s,
        Err(e) => return rejected(&failure("protocol", e)),
    };
    // DM: a DM command's answer updates the cache and says dmCreated / dmClosed.
    let dm_shared = Rc::clone(shared);
    shared.ask(
        |reply| Request::Command {
            community,
            kind,
            channel,
            send,
            reply,
        },
        move |r| {
            let v = crate::named::answer(kind, r)?;
            if let Ok(mut cache) = dm_shared.cache.lock() {
                crate::named::settle(&mut cache, community, kind, &v);
            }
            if let Some(request) = &request {
                for e in crate::dm::settle(&dm_shared.cache, community, kind, request, &v) {
                    dm_shared.tell_driver(Request::Emit(e));
                }
            }
            Ok(to_js(&v))
        },
        shared.timeout_ms,
        kind,
    )
}

/// DM: the request body kept for [`crate::dm::settle`], for the DM commands only.
fn body_for_dm(kind: &str, body: &Value) -> Option<Value> {
    kind.starts_with("dm.").then(|| body.clone())
}

impl ZaunClient {
    /// `start` without the Promise, for Rust callers.
    ///
    /// # Errors
    /// Bad options, or a store that does not open.
    pub fn open(options: &JsValue) -> Result<Self, JsValue> {
        let sx = simplex_client::wasm::Client::open(&simplex_options(options)?)?;
        let timeouts = (
            millis(options, "commandTimeout", 60_000),
            millis(options, "joinTimeout", 120_000),
            millis(options, "transferTimeout", 600_000),
        );
        let (out, events) = crossbeam_channel::bounded(4096);
        let cache = crate::driver::Shared::default();
        let pins = crate::pins::Book::default();
        let routes = crate::voice::Routes::default();
        let e2ee = crate::e2ee::Shared::default();
        let shares = Shares {
            cache: std::sync::Arc::clone(&cache),
            pins: std::sync::Arc::clone(&pins),
            voice: std::sync::Arc::clone(&routes),
            stats: crate::sync_stats::Shared::default(),
            outbox: crate::driver::OutboxView::default(),
            rate: crate::driver::RateView::default(),
            e2ee: e2ee.clone(),
        };
        let port = Sx(sx.handle(), Rc::default());
        let store = Store::new(port.clone());
        let join_ms = u64::try_from(timeouts.1).unwrap_or(120_000);
        let mut driver = Driver::new(port.clone(), store, shares, out, join_ms);
        driver.viewing_out.all_channels = js_sys::Reflect::get(options, &"allChannels".into())
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let relays: Vec<String> = js_sys::Reflect::get(options, &"relays".into())
            .ok()
            .filter(js_sys::Array::is_array)
            .map(|a| {
                js_sys::Array::from(&a)
                    .iter()
                    .filter_map(|r| r.as_string())
                    .collect()
            })
            .unwrap_or_default();
        let servers = crate::files::upload_servers(&relays);
        let shared = Rc::new(Shared::new(
            port,
            driver,
            cache,
            events,
            timeouts,
            servers,
            (pins, routes, e2ee),
        ));
        let weak = Rc::downgrade(&shared);
        sx.listen(Box::new(move |heard| {
            if let Some(shared) = weak.upgrade() {
                let input = match heard {
                    simplex_client::wasm::Heard::Ready => Input::Restore,
                    h => Input::Wire(crate::wire::heard(h)),
                };
                shared.post(input);
            }
        }));
        let weak = Rc::downgrade(&shared);
        let timer = Timer::new(move || {
            if let Some(shared) = weak.upgrade() {
                shared.run();
            }
        });
        timer.arm(crate::driver::TICK.as_millis().try_into().unwrap_or(100));
        *shared.timer.borrow_mut() = Some(timer);
        Ok(Self { shared })
    }

    fn add(&self, name: &str, handler: js_sys::Function, once: bool) {
        if name == "change" {
            // The store is the SimpleX client's: its `change` covers Zaun's rows too.
            if once {
                let _ = self.shared.sx.once("change", Some(handler));
            } else {
                self.shared.sx.on("change", handler);
            }
            return;
        }
        let mut handlers = self.shared.handlers.borrow_mut();
        handlers
            .entry(name.to_owned())
            .or_default()
            .push((handler, once));
    }

    fn named(
        &self,
        community: CommunityId,
        channel: Option<ChannelId>,
        name: &str,
        body: Value,
    ) -> js_sys::Promise {
        named(&self.shared, community, channel, name, body)
    }

    /// `embeds` (`null`: none) decoded, checked by the protocol's rules and allowed for
    /// `community`'s host.
    fn embeds_for(&self, community: CommunityId, embeds: &Value) -> Result<Vec<Embed>, JsValue> {
        let list: Vec<Embed> = match embeds {
            Value::Null => Vec::new(),
            v => serde_json::from_value(v.clone())
                .map_err(|e| failure("bad_argument", format!("embeds: {e}")))?,
        };
        crate::embed::check(&list, None).map_err(|e| error(&e))?;
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&Error::Closed))?;
        crate::embed::allowed(cache.get(&community), &list).map_err(|e| error(&e))?;
        Ok(list)
    }

    pub(super) fn in_community(&self, community: &str, name: &str, body: Value) -> js_sys::Promise {
        match id::<CommunityId>(community, "community") {
            Ok(c) => self.named(c, None, name, body),
            Err(e) => rejected(&e),
        }
    }

    fn in_channel(
        &self,
        community: &str,
        channel: &str,
        name: &str,
        body: Value,
    ) -> js_sys::Promise {
        let target = id::<CommunityId>(community, "community")
            .and_then(|c| Ok((c, id::<ChannelId>(channel, "channel")?)));
        match target {
            Ok((c, ch)) => self.named(c, Some(ch), name, body),
            Err(e) => rejected(&e),
        }
    }

    /// Writes every community's cursors now, so a save right after has them. Inside a run
    /// (a handler of an event it caused) they are a second old at most, and saved next tick.
    fn flush_state(&self) {
        if let Ok(mut d) = self.shared.driver.try_borrow_mut()
            && let Some(d) = d.as_mut()
        {
            d.save_all(true);
        }
    }
}

/// A persona from JS: `{ name, picture?: { bytes, mime }, label? }`; the label is set here.
fn persona_of(v: &JsValue) -> Result<simplex_client::types::model::Persona, JsValue> {
    serde_json::from_value(from_js(v))
        .map_err(|e| failure("bad_argument", format!("not a persona: {e}")))
}
