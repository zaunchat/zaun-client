//! What JS gets: events as `(name, plain object)`, and failures as `{ code, detail }`.

use serde_json::{Value, json};
use wasm_bindgen::JsValue;

use crate::error::Error;
use crate::event::Event;

/// A serde value as a plain JS object.
pub(super) fn to_js(v: &Value) -> JsValue {
    js_sys::JSON::parse(&v.to_string()).unwrap_or(JsValue::UNDEFINED)
}

/// A JS value as JSON; `null` for what JSON cannot hold.
pub(super) fn from_js(v: &JsValue) -> Value {
    if v.is_undefined() {
        return Value::Null;
    }
    let text = js_sys::JSON::stringify(v).ok().and_then(|s| s.as_string());
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

pub(super) fn plain(v: &impl serde::Serialize) -> JsValue {
    to_js(&serde_json::to_value(v).unwrap_or(Value::Null))
}

pub(super) fn failure(code: &str, detail: impl std::fmt::Display) -> JsValue {
    to_js(&json!({ "code": code, "detail": detail.to_string() }))
}

/// A refusal carries the host's code (`FORBIDDEN`, …), the command and the whole error body;
/// local failures have a lowercase code.
pub(super) fn error(e: &Error) -> JsValue {
    let code = match e {
        Error::Refused { kind, code, body } => {
            return to_js(&json!({
                "code": code,
                "command": kind,
                "detail": e.to_string(),
                "body": body,
            }));
        }
        Error::Blocked { kind, reason } => {
            return to_js(&json!({
                "code": "BLOCKED",
                "command": kind,
                "detail": e.to_string(),
                "reason": reason,
            }));
        }
        Error::Simplex(_) => "simplex",
        Error::BadLink => "bad_link",
        Error::UnknownCommunity => "unknown_community",
        Error::NotPostQuantum => "not_post_quantum",
        Error::HostRejected(_) => "host_rejected",
        Error::HostAddressNotDelegated => "host_not_delegated",
        Error::Protocol(_) => "protocol",
        Error::Unsupported(_) => "unsupported",
        Error::Timeout(_) => "timeout",
        Error::Transfer(_) => "transfer",
        Error::VoiceConsent(policy) => {
            return to_js(&json!({
                "code": "voice_consent",
                "detail": e.to_string(),
                "policy": policy,
                "question": crate::voice::consent::consent_text(*policy),
            }));
        }
        Error::Voice(_) => "voice",
        Error::Audio(_) => "audio",
        Error::Store(_) => "store",
        Error::Image(_) => "bad_image",
        Error::Closed => "closed",
        Error::Search(_) => "search",
    };
    failure(code, e)
}

/// The handler name and what it gets.
pub(super) fn event(e: &Event) -> (&'static str, Value) {
    match e {
        Event::Ready(c) => ("ready", json!({ "community": c })),
        Event::Apps(c) => ("apps", json!({ "community": c })),
        Event::Presences(c) => ("presences", json!({ "community": c })),
        Event::Message(m) => (
            "message",
            json!({
                "community": m.community,
                "channel": m.channel,
                "sequence": m.sequence,
                "id": m.id,
                "author": m.author,
                "content": m.content,
                "embeds": m.embeds,
                "components": m.components,
                "flags": m.flags,
                "interaction_metadata": m.interaction,
                "reply_to": m.reply_to,
                "mentions": m.mentions,
                "attachments": m.attachments,
                "sticker_ids": m.stickers,
                "kind": m.kind,
                "reference": m.reference,
                "timestamp": m.timestamp,
                "is_dm": m.is_dm,
            }),
        ),
        Event::Update {
            community,
            channel,
            actor,
            event,
        } => (
            "update",
            json!({
                "community": community,
                "channel": channel,
                "actor": actor,
                "type": event.name(),
                "event": event,
            }),
        ),
        Event::Removed { community, reason } => (
            "removed",
            json!({ "community": community, "reason": reason }),
        ),
        Event::Moving { community, host } => {
            ("moving", json!({ "community": community, "host": host }))
        }
        Event::Moved { community, host } => {
            ("moved", json!({ "community": community, "host": host }))
        }
        Event::MoveRefused { community, code } => (
            "moveRefused",
            json!({ "community": community, "code": code }),
        ),
        Event::Disconnected(c) => ("disconnected", json!({ "community": c })),
        Event::HostNotDelegated(c) => ("hostNotDelegated", json!({ "community": c })),
        Event::ConnectionProblem { community, problem } => (
            "connectionProblem",
            json!({ "community": community, "problem": problem }),
        ),
        Event::ConnectionRepairing {
            community,
            manual,
            attempt,
        } => (
            "connectionRepairing",
            json!({ "community": community, "manual": manual, "attempt": attempt }),
        ),
        Event::ConnectionBroken { community, detail } => (
            "connectionBroken",
            json!({ "community": community, "detail": detail }),
        ),
        Event::ConnectionRepaired(c) => ("connectionRepaired", json!({ "community": c })),
        Event::Offline(true) => ("offline", Value::Null),
        Event::Offline(false) => ("online", Value::Null),
        Event::Warning(w) => ("warning", json!({ "detail": w })),
        // DM: direct messages with bots.
        Event::DmCreated { community, dm } => {
            ("dmCreated", json!({ "community": community, "dm": dm }))
        }
        Event::DmClosed { community, channel } => (
            "dmClosed",
            json!({ "community": community, "channel": channel }),
        ),
        // Direct messages between people (ADR-0025).
        Event::DmRequestAdded { community, request } => (
            "dmRequestAdded",
            json!({ "community": community, "request": request }),
        ),
        Event::DmRequestClosed {
            community,
            request,
            reason,
        } => (
            "dmRequestClosed",
            json!({ "community": community, "request": request, "reason": reason }),
        ),
        Event::DmRequestAccepted {
            community,
            request,
            member,
        } => (
            "dmRequestAccepted",
            json!({ "community": community, "request": request, "member": member }),
        ),
        Event::DmRequestFailed {
            community,
            request,
            detail,
        } => (
            "dmRequestFailed",
            json!({ "community": community, "request": request, "detail": detail }),
        ),
        Event::ContactChanged(f) => ("contactChanged", json!({ "friend": f })),
        Event::ContactRemoved(id) => ("contactRemoved", json!({ "friend": id })),
        Event::ContactMessage { message, update } => (
            if *update {
                "contactMessageUpdated"
            } else {
                "contactMessage"
            },
            json!({ "message": message }),
        ),
        Event::ContactRequest(r) => ("contactRequest", json!({ "request": r })),
        Event::ChannelResync { community, channel } => (
            "resync",
            json!({ "community": community, "channel": channel }),
        ),
        Event::DownloadProgress {
            community,
            attachment,
            received,
            total,
        } => (
            "downloadProgress",
            json!({ "community": community, "attachment": attachment,
                    "received": received, "total": total }),
        ),
        // `send_pending` is native only: in JS `send` already returns a promise.
        Event::Sent {
            pending,
            message: m,
        } => (
            "messageSent",
            json!({ "pending": pending, "community": m.community, "channel": m.channel,
                    "id": m.id, "sequence": m.sequence, "timestamp": m.timestamp }),
        ),
        Event::SendFailed {
            pending,
            community,
            channel,
            error,
        } => (
            "messageSendFailed",
            json!({ "pending": pending, "community": community, "channel": channel,
                    "error": error }),
        ),
        Event::RateLimited(hold) => ("rateLimited", json!(hold)),
        Event::RateLimitCleared(hold) => ("rateLimitCleared", json!(hold)),
    }
}
