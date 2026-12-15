//! Voice in the browser: `client.joinVoice` and the `Voice` class. The stay's rules, keys and
//! policy are the native build's (`voice/stay.rs`); the transport is the browser's WebRTC
//! (`js/voice.js`), whose encoded frames are sealed and opened here, so SFrame keys never
//! reach JS. Media is relayed by default, as natively.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use serde_json::json;
use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::object::{IcePolicy, IceServer, Opaque};
use zaun_community_protocol::command::voice::{
    Join, Joined, KeysRequest, Leave, Signal as SignalBody, Update,
};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, VoiceSessionId};

use super::convert::{error, failure, plain, to_js};
use super::shared::{Shared, wall_ms};
use crate::driver::Request;
use crate::error::Error;
use crate::pins::{KeyHash, Pins, Seen};
use crate::store::Store;
use crate::voice::VoiceEvent;
use crate::voice::consent;
use crate::voice::keys::StayKeys;
use crate::voice::policy::{self, Paths};
use crate::voice::signal::Signal;
use crate::voice::stay::{Act, HostInput, Stay, public};
use crate::voice::video::VideoKind;

/// How long the TURN relay has to give a candidate before the join fails.
const RELAY_PROBE_MS: u32 = 8_000;

#[wasm_bindgen(module = "/js/voice.js")]
extern "C" {
    #[wasm_bindgen(js_name = voiceSupport)]
    fn voice_support() -> Option<String>;
    #[wasm_bindgen(js_name = videoSupport)]
    fn video_support() -> Option<String>;
    #[wasm_bindgen(js_name = probeRelay)]
    fn probe_relay(config: &JsValue, ms: u32) -> js_sys::Promise;

    type Peers;
    #[wasm_bindgen(constructor)]
    fn new(config: &JsValue, hooks: &JsValue, track: &JsValue) -> Peers;
    #[wasm_bindgen(method)]
    fn open(this: &Peers, session: &str, offer: bool) -> js_sys::Promise;
    #[wasm_bindgen(method)]
    fn signal(this: &Peers, session: &str, json: &str) -> js_sys::Promise;
    #[wasm_bindgen(method)]
    fn close(this: &Peers, session: &str);
    #[wasm_bindgen(method, js_name = setTrack, catch)]
    fn set_track(this: &Peers, track: &JsValue) -> Result<(), JsValue>;
    #[wasm_bindgen(method, js_name = setVideo, catch)]
    fn set_video_track(this: &Peers, kind: &str, track: &JsValue) -> Result<(), JsValue>;
    #[wasm_bindgen(method, js_name = hideVideo)]
    fn hide_video(this: &Peers, session: &str, kind: &str);
    #[wasm_bindgen(method, js_name = sendFrame, catch)]
    fn send_frame(this: &Peers, frame: &[u8], samples: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, js_name = closeAll)]
    fn close_all(this: &Peers);
    #[wasm_bindgen(method, js_name = setBitrate)]
    fn set_bitrate(this: &Peers, bps: u32);
}

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** What a `Voice`'s `on` takes: `joined` and `updated` (a participant), `left`
 * (`{member, reason}`), `connected` (`{member}`: media is up), `track` (`{member, stream}`:
 * play it; browsers), `video` (`{member, kind, stream}`: a camera or screen share started, or
 * ended with `stream: null`; browsers), `audio` (`{member, frame}`: one opened Opus frame;
 * Node.js and Bun), `rekeyed` (`{epoch}`), `bitrate` (`{bitrate}`: the channel's Opus bitrate
 * changed; a browser already encodes at it), `keyChanged` (`{member}`: not the pinned key; no
 * connection), `ended` (`{reason, moved_to}`) and `warning` (`{detail}`). */
export type VoiceEventName =
  | "joined" | "updated" | "left" | "connected" | "track" | "video" | "audio" | "rekeyed"
  | "bitrate" | "keyChanged" | "ended" | "warning";
"#;

/// A stay's pins in the browser: read from the client's copy, saved through the driver, which
/// keeps them in the store before it answers.
struct WebPins {
    shared: Weak<Shared>,
    community: CommunityId,
}

impl Pins for WebPins {
    fn pinned(&self, member: &MemberId) -> Option<KeyHash> {
        let shared = self.shared.upgrade()?;
        let pins = shared.pins.lock().ok()?;
        pins.get(&self.community)?.get(member).copied()
    }

    fn pin(&mut self, member: MemberId, hash: KeyHash) -> Result<Seen, String> {
        let shared = self.shared.upgrade().ok_or("the client is closed")?;
        let (reply, answer) = crossbeam_channel::bounded(1);
        let mut driver = shared
            .driver
            .try_borrow_mut()
            .map_err(|_| "the client is busy".to_owned())?;
        let driver = driver.as_mut().ok_or("the client is closed")?;
        driver.on_request(Request::Pin {
            community: self.community,
            member,
            hash,
            reply,
        });
        match answer.try_recv() {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err("the pin was not saved".into()),
        }
    }
}

/// One stay, shared by the `Voice` object, the client's runs and the transport's hooks.
pub(super) struct VoiceInner {
    shared: Weak<Shared>,
    pub(super) community: CommunityId,
    channel: ChannelId,
    session: VoiceSessionId,
    paths: Paths,
    stay: RefCell<Stay>,
    peers: RefCell<Option<Peers>>,
    /// The transport's hooks; they live as long as the stay.
    hooks: RefCell<Vec<Box<dyn std::any::Any>>>,
    handlers: RefCell<HashMap<String, Vec<js_sys::Function>>>,
    /// Each open connection's member, by session: a link that closes after its peer left
    /// (its videos end then) still names whose it was. Goes when the link closes.
    links: RefCell<HashMap<String, MemberId>>,
    ended: Cell<bool>,
    /// What the join decided, carried out on the first run, once the application has had
    /// the `Voice` and could add its handlers.
    pending: RefCell<Vec<Act>>,
    sent: Cell<f64>,
    received: Cell<f64>,
    refused: Cell<f64>,
    /// The same for video frames (camera and screen together).
    video_sent: Cell<f64>,
    video_received: Cell<f64>,
    video_refused: Cell<f64>,
}

impl VoiceInner {
    /// Hands the stay what the host said since the last run, and lets a new key seal.
    pub(super) fn step(self: &Rc<Self>, inputs: Vec<HostInput>) {
        let wall = now();
        let first = std::mem::take(&mut *self.pending.borrow_mut());
        self.act(first);
        for input in inputs {
            let acts = match self.stay.try_borrow_mut() {
                Ok(mut stay) => stay.on_host(input, wall),
                Err(_) => continue,
            };
            self.act(acts);
            if self.ended.get() {
                return;
            }
        }
        let acts = match self.stay.try_borrow_mut() {
            Ok(mut stay) => stay.on_time(wall),
            Err(_) => Vec::new(),
        };
        self.act(acts);
    }

    fn act(self: &Rc<Self>, acts: Vec<Act>) {
        for a in acts {
            if self.ended.get() {
                return;
            }
            match a {
                Act::Open {
                    session,
                    member,
                    offer,
                } => {
                    self.links.borrow_mut().insert(session.to_b64(), member);
                    if let Some(p) = self.peers.borrow().as_ref() {
                        drop(p.open(&session.to_b64(), offer));
                    }
                }
                Act::Close(session) => {
                    if let Some(p) = self.peers.borrow().as_ref() {
                        p.close(&session.to_b64());
                    }
                    self.links.borrow_mut().remove(&session.to_b64());
                }
                Act::Signal(session, signal) => {
                    let json = serde_json::to_string(&signal).unwrap_or_default();
                    if let Some(p) = self.peers.borrow().as_ref() {
                        drop(p.signal(&session.to_b64(), &json));
                    }
                }
                Act::Tell {
                    session,
                    member,
                    signal,
                } => self.relay_signal(session, member, &signal),
                Act::Keys(body) => {
                    let me = Rc::clone(self);
                    wasm_bindgen_futures::spawn_local(async move {
                        let Some(shared) = me.shared.upgrade() else {
                            return;
                        };
                        if shared.command(me.community, None, body).await.is_err() {
                            me.warn("the keys were not relayed");
                        }
                    });
                }
                Act::RequestKeys(to) => {
                    let me = Rc::clone(self);
                    wasm_bindgen_futures::spawn_local(async move {
                        let Some(shared) = me.shared.upgrade() else {
                            return;
                        };
                        let body = KeysRequest { to };
                        if shared.command(me.community, None, body).await.is_err() {
                            me.warn("a request for keys was not relayed");
                        }
                    });
                }
                Act::VideoEnded { session, kind, .. } => {
                    if let Some(p) = self.peers.borrow().as_ref() {
                        p.hide_video(&session.to_b64(), kind.name());
                    }
                }
                Act::StopVideo(kind) => {
                    if let Some(p) = self.peers.borrow().as_ref() {
                        let _ = p.set_video_track(kind.name(), &JsValue::NULL);
                    }
                }
                Act::Bitrate(bps) => {
                    if let Some(p) = self.peers.borrow().as_ref() {
                        p.set_bitrate(bps);
                    }
                }
                Act::Event(e) => self.emit_event(&e),
                Act::End(e) => {
                    self.finish();
                    self.emit_event(&e);
                }
            }
        }
    }

    /// The stay's own end: connections closed, no more frames sealed, no more host events.
    pub(super) fn finish(&self) {
        if self.ended.replace(true) {
            return;
        }
        if let Some(p) = self.peers.borrow_mut().take() {
            p.close_all();
        }
        if let Some(shared) = self.shared.upgrade() {
            shared.end_voice(self.community, self.session);
        }
    }

    /// Stops sending `kind` video and clears this stay's own flag, so no frame of it is sealed
    /// even before the host hears.
    fn stop_video(&self, kind: VideoKind) {
        if let Some(p) = self.peers.borrow().as_ref() {
            let _ = p.set_video_track(kind.name(), &JsValue::NULL);
        }
        if let Ok(mut stay) = self.stay.try_borrow_mut() {
            stay.set_video(kind, false);
        }
    }

    /// `voice.update` with the video flags; once the host took it, the stay seals by them.
    async fn announce(&self, video: Option<bool>, stream: Option<bool>) -> Result<(), JsValue> {
        let shared = self.shared.upgrade().ok_or_else(|| error(&Error::Closed))?;
        let body = Update {
            self_video: video,
            self_stream: stream,
            ..Update::default()
        };
        shared.command(self.community, None, body).await?;
        if let Ok(mut stay) = self.stay.try_borrow_mut() {
            for (kind, on) in [(VideoKind::Camera, video), (VideoKind::Screen, stream)] {
                if let Some(on) = on {
                    stay.set_video(kind, on);
                }
            }
        }
        Ok(())
    }

    fn warn(&self, text: &str) {
        self.emit("warning", &to_js(&json!({ "detail": text })));
    }

    fn emit_event(&self, e: &VoiceEvent) {
        let (name, arg) = match e {
            VoiceEvent::Joined(p) => ("joined", plain(&public(p.clone()))),
            VoiceEvent::Updated(p) => ("updated", plain(&public(p.clone()))),
            VoiceEvent::Left { member, reason } => (
                "left",
                to_js(&json!({ "member": member, "reason": reason })),
            ),
            VoiceEvent::Connected(m) => ("connected", to_js(&json!({ "member": m }))),
            // The browser's own: frames stay in its pipeline, and `video` comes from it.
            VoiceEvent::Audio { .. }
            | VoiceEvent::Video { .. }
            | VoiceEvent::VideoEnded { .. }
            | VoiceEvent::KeyframeWanted { .. } => {
                return;
            }
            VoiceEvent::Rekeyed(epoch) => ("rekeyed", to_js(&json!({ "epoch": epoch }))),
            VoiceEvent::BitrateChanged(bps) => ("bitrate", to_js(&json!({ "bitrate": bps }))),
            VoiceEvent::KeyChanged { member } => {
                ("keyChanged", to_js(&json!({ "member": member })))
            }
            VoiceEvent::Ended { reason, moved_to } => (
                "ended",
                to_js(&json!({ "reason": reason, "moved_to": moved_to })),
            ),
            VoiceEvent::Warning(w) => ("warning", to_js(&json!({ "detail": w }))),
        };
        self.emit(name, &arg);
    }

    fn emit(&self, name: &str, arg: &JsValue) {
        let list = self
            .handlers
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_default();
        for f in list {
            let _ = f.call1(&JsValue::NULL, arg);
        }
    }

    /// The transport's description or candidate for `session`, as this device may offer it.
    fn send_signal(self: &Rc<Self>, session: &str, json: &str) {
        let Ok(session) = serde_json::from_value::<VoiceSessionId>(session.into()) else {
            return;
        };
        let Ok(mut signal) = serde_json::from_str::<Signal>(json) else {
            return self.warn("the browser gave a signal that does not decode");
        };
        if let Signal::Offer { sdp, .. } | Signal::Answer { sdp, .. } = &mut signal {
            *sdp = policy::filter_browser_sdp(self.paths, sdp);
            if !self.paths.host && !policy::has_relay(sdp) {
                return self.warn("no relayed path to a participant; nothing was offered");
            }
        }
        let Some(to) = self.stay.try_borrow().ok().and_then(|s| s.member(&session)) else {
            return;
        };
        self.relay_signal(session, to, &signal);
    }

    /// Sends `signal` to `to`'s voice session through the host, sealed here and now: each
    /// route's counter must go out in the order it was taken.
    fn relay_signal(self: &Rc<Self>, session: VoiceSessionId, to: MemberId, signal: &Signal) {
        let sealed = match self.stay.try_borrow_mut() {
            Ok(mut stay) => stay.seal_signal(&session, signal),
            Err(_) => Err("a signal could not be sealed (the stay is busy)".to_owned()),
        };
        let data = match sealed {
            Ok(data) => data,
            Err(why) => return self.warn(&why),
        };
        let me = Rc::clone(self);
        wasm_bindgen_futures::spawn_local(async move {
            let Some(shared) = me.shared.upgrade() else {
                return;
            };
            let body = SignalBody {
                to,
                voice_session: session,
                data: Opaque(data),
            };
            if shared.command(me.community, None, body).await.is_err() {
                me.warn("a signal was not relayed");
            }
        });
    }

    fn seal(&self, session: &str, frame: &[u8]) -> Option<Vec<u8>> {
        if self.ended.get() {
            return None;
        }
        let session: VoiceSessionId = serde_json::from_value(session.into()).ok()?;
        let mut stay = self.stay.try_borrow_mut().ok()?;
        if !stay.sends_to(&session) {
            return None;
        }
        let sealed = stay.seal(frame)?;
        self.sent.set(self.sent.get() + 1.0);
        Some(sealed)
    }

    fn open(&self, session: &str, data: &[u8]) -> Option<Vec<u8>> {
        if self.ended.get() {
            return None;
        }
        let session: VoiceSessionId = serde_json::from_value(session.into()).ok()?;
        let mut stay = self.stay.try_borrow_mut().ok()?;
        // Not played (deafened here, or server-muted or without SPEAK there): dropped
        // before it is opened, uncounted.
        if !stay.plays(&session) {
            return None;
        }
        // A frame with no key for it starts the wait before the peer is asked again
        // (`voice.keys.request`), which the next run's `on_time` sends.
        match stay.open(&session, data, now()) {
            Some((_, frame)) => {
                self.received.set(self.received.get() + 1.0);
                Some(frame)
            }
            None => {
                self.refused.set(self.refused.get() + 1.0);
                None
            }
        }
    }

    /// A VP8 frame of this member's `kind` video, sealed for `session`'s peer.
    fn seal_video(&self, session: &str, kind: &str, frame: &[u8]) -> Option<Vec<u8>> {
        if self.ended.get() {
            return None;
        }
        let kind = VideoKind::from_name(kind)?;
        let session: VoiceSessionId = serde_json::from_value(session.into()).ok()?;
        let mut stay = self.stay.try_borrow_mut().ok()?;
        if !stay.sends_to(&session) {
            return None;
        }
        let sealed = stay.seal_video(kind, frame)?;
        self.video_sent.set(self.video_sent.get() + 1.0);
        Some(sealed)
    }

    /// A `kind` frame from `session`, opened; `None` for one not shown (its flag is off) or
    /// that does not open.
    fn open_video(&self, session: &str, kind: &str, data: &[u8]) -> Option<Vec<u8>> {
        if self.ended.get() {
            return None;
        }
        let kind = VideoKind::from_name(kind)?;
        let session: VoiceSessionId = serde_json::from_value(session.into()).ok()?;
        let mut stay = self.stay.try_borrow_mut().ok()?;
        // Not shown (its flag is off, or this stay is deafened): dropped unopened, uncounted.
        if !stay.shows(&session, kind) {
            return None;
        }
        match stay.open_video(&session, kind, data, now()) {
            Some((_, frame)) => {
                self.video_received.set(self.video_received.get() + 1.0);
                Some(frame)
            }
            None => {
                self.video_refused.set(self.video_refused.get() + 1.0);
                None
            }
        }
    }

    fn member_of(&self, session: &str) -> JsValue {
        let id: Option<VoiceSessionId> = serde_json::from_value(session.into()).ok();
        let member = id
            .and_then(|s| self.stay.try_borrow().ok()?.member(&s))
            .or_else(|| self.links.borrow().get(session).copied());
        member.map_or(JsValue::NULL, |m| m.to_b64().into())
    }
}

fn now() -> u64 {
    u64::try_from(wall_ms()).unwrap_or(0)
}

/// The transport's hooks, each holding the stay weakly.
fn hooks(inner: &Rc<VoiceInner>) -> (js_sys::Object, Vec<Box<dyn std::any::Any>>) {
    let obj = js_sys::Object::new();
    let mut keep: Vec<Box<dyn std::any::Any>> = Vec::new();
    let set = |name: &str, f: &JsValue| {
        let _ = js_sys::Reflect::set(&obj, &name.into(), f);
    };
    let w = Rc::downgrade(inner);
    let signal = Closure::<dyn FnMut(String, String)>::new(move |session: String, json: String| {
        if let Some(v) = w.upgrade() {
            v.send_signal(&session, &json);
        }
    });
    set("signal", signal.as_ref());
    keep.push(Box::new(signal));
    let w = Rc::downgrade(inner);
    let seal = Closure::<dyn FnMut(String, Vec<u8>) -> JsValue>::new(
        move |session: String, frame: Vec<u8>| {
            w.upgrade()
                .and_then(|v| v.seal(&session, &frame))
                .map_or(JsValue::UNDEFINED, |b| {
                    js_sys::Uint8Array::from(b.as_slice()).into()
                })
        },
    );
    set("seal", seal.as_ref());
    keep.push(Box::new(seal));
    let w = Rc::downgrade(inner);
    let open = Closure::<dyn FnMut(String, Vec<u8>) -> JsValue>::new(
        move |session: String, data: Vec<u8>| {
            w.upgrade()
                .and_then(|v| v.open(&session, &data))
                .map_or(JsValue::UNDEFINED, |b| {
                    js_sys::Uint8Array::from(b.as_slice()).into()
                })
        },
    );
    set("open", open.as_ref());
    keep.push(Box::new(open));
    let w = Rc::downgrade(inner);
    let seal_video = Closure::<dyn FnMut(String, String, Vec<u8>) -> JsValue>::new(
        move |session: String, kind: String, frame: Vec<u8>| {
            w.upgrade()
                .and_then(|v| v.seal_video(&session, &kind, &frame))
                .map_or(JsValue::UNDEFINED, |b| {
                    js_sys::Uint8Array::from(b.as_slice()).into()
                })
        },
    );
    set("sealVideo", seal_video.as_ref());
    keep.push(Box::new(seal_video));
    let w = Rc::downgrade(inner);
    let open_video = Closure::<dyn FnMut(String, String, Vec<u8>) -> JsValue>::new(
        move |session: String, kind: String, data: Vec<u8>| {
            w.upgrade()
                .and_then(|v| v.open_video(&session, &kind, &data))
                .map_or(JsValue::UNDEFINED, |b| {
                    js_sys::Uint8Array::from(b.as_slice()).into()
                })
        },
    );
    set("openVideo", open_video.as_ref());
    keep.push(Box::new(open_video));
    let w = Rc::downgrade(inner);
    let video = Closure::<dyn FnMut(String, String, JsValue)>::new(
        move |session: String, kind: String, stream: JsValue| {
            if let Some(v) = w.upgrade() {
                let arg = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&arg, &"member".into(), &v.member_of(&session));
                let _ = js_sys::Reflect::set(&arg, &"kind".into(), &kind.into());
                let _ = js_sys::Reflect::set(&arg, &"stream".into(), &stream);
                v.emit("video", &arg);
            }
        },
    );
    set("video", video.as_ref());
    keep.push(Box::new(video));
    let w = Rc::downgrade(inner);
    let connected = Closure::<dyn FnMut(String)>::new(move |session: String| {
        if let Some(v) = w.upgrade() {
            let member = v.member_of(&session);
            let arg = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&arg, &"member".into(), &member);
            v.emit("connected", &arg);
        }
    });
    set("connected", connected.as_ref());
    keep.push(Box::new(connected));
    let w = Rc::downgrade(inner);
    let track =
        Closure::<dyn FnMut(String, JsValue)>::new(move |session: String, stream: JsValue| {
            if let Some(v) = w.upgrade() {
                let arg = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&arg, &"member".into(), &v.member_of(&session));
                let _ = js_sys::Reflect::set(&arg, &"stream".into(), &stream);
                v.emit("track", &arg);
            }
        });
    set("track", track.as_ref());
    keep.push(Box::new(track));
    let w = Rc::downgrade(inner);
    let audio =
        Closure::<dyn FnMut(String, Vec<u8>)>::new(move |session: String, frame: Vec<u8>| {
            if let Some(v) = w.upgrade() {
                let arg = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&arg, &"member".into(), &v.member_of(&session));
                let frame = js_sys::Uint8Array::from(frame.as_slice());
                let _ = js_sys::Reflect::set(&arg, &"frame".into(), &frame);
                v.emit("audio", &arg);
            }
        });
    set("audio", audio.as_ref());
    keep.push(Box::new(audio));
    let w = Rc::downgrade(inner);
    let failed =
        Closure::<dyn FnMut(String, String)>::new(move |_session: String, text: String| {
            if let Some(v) = w.upgrade() {
                v.warn(&text);
            }
        });
    set("failed", failed.as_ref());
    keep.push(Box::new(failed));
    (obj, keep)
}

/// A voice stay in this tab: `client.joinVoice` makes one.
#[wasm_bindgen(js_name = RawVoice)]
pub struct WebVoice {
    inner: Rc<VoiceInner>,
}

#[wasm_bindgen(js_class = RawVoice)]
impl WebVoice {
    /// Calls `handler` for each `name` event (see `VoiceEventName`).
    pub fn on(
        &self,
        #[wasm_bindgen(unchecked_param_type = "VoiceEventName")] name: &str,
        handler: js_sys::Function,
    ) {
        let mut handlers = self.inner.handlers.borrow_mut();
        handlers.entry(name.to_owned()).or_default().push(handler);
    }

    /// Stops calling `handler` for `name`.
    pub fn off(
        &self,
        #[wasm_bindgen(unchecked_param_type = "VoiceEventName")] name: &str,
        handler: &js_sys::Function,
    ) {
        if let Some(list) = self.inner.handlers.borrow_mut().get_mut(name) {
            list.retain(|f| f != handler);
        }
    }

    /// The community.
    #[wasm_bindgen(getter)]
    pub fn community(&self) -> String {
        self.inner.community.to_b64()
    }

    /// The voice channel.
    #[wasm_bindgen(getter)]
    pub fn channel(&self) -> String {
        self.inner.channel.to_b64()
    }

    /// The channel's Opus bitrate in bits per second: a browser encodes its track at it, and
    /// Node.js and Bun encode what they give `sendAudio` at it. It follows each change (the
    /// `bitrate` event).
    #[wasm_bindgen(getter)]
    pub fn bitrate(&self) -> u32 {
        self.inner.stay.try_borrow().map_or(0, |s| s.bitrate())
    }

    /// Whether frames go out now: not muted by this member or a moderator, and allowed to
    /// speak.
    #[wasm_bindgen(getter, js_name = canSend)]
    pub fn can_send(&self) -> bool {
        self.inner.stay.try_borrow().is_ok_and(|s| s.can_send())
    }

    /// Audio frames sealed and sent, opened, and refused (that did not open), since the join;
    /// `videoSent`, `videoReceived` and `videoRefused` count camera and screen frames.
    pub fn stats(&self) -> JsValue {
        let s = &self.inner;
        to_js(&json!({
            "sent": s.sent.get(), "received": s.received.get(), "refused": s.refused.get(),
            "videoSent": s.video_sent.get(), "videoReceived": s.video_received.get(),
            "videoRefused": s.video_refused.get(),
        }))
    }

    /// Sends `track` (a microphone's or any `MediaStreamTrack` of audio), or nothing with
    /// `null`. Browsers only.
    ///
    /// # Errors
    /// In Node.js and Bun, which have no tracks (use `sendAudio`).
    #[wasm_bindgen(js_name = setTrack)]
    pub fn set_track(&self, track: JsValue) -> Result<(), JsValue> {
        match self.inner.peers.borrow().as_ref() {
            Some(p) => p.set_track(&track),
            None => Ok(()),
        }
    }

    /// Sends one Opus packet (48 kHz) to everyone in the channel, sealed for each; nothing goes
    /// while muted or before the keys are in place. Returns to how many peers it went. Node.js
    /// and Bun only: a browser sends a track.
    ///
    /// # Errors
    /// A packet that is not Opus, or in a browser.
    #[wasm_bindgen(js_name = sendAudio)]
    pub fn send_audio(&self, frame: &[u8]) -> Result<u32, JsValue> {
        let samples = crate::voice::ogg::packet_samples(frame)
            .ok_or_else(|| failure("voice", "not an Opus packet"))?;
        let peers = self.inner.peers.borrow();
        let Some(p) = peers.as_ref() else {
            return Ok(0);
        };
        let sent = p.send_frame(frame, samples)?;
        Ok(sent.as_f64().map_or(0, |n| n as u32))
    }

    /// Mutes or deafens this member (`null` leaves one as it is); the host tells everyone.
    #[wasm_bindgen(js_name = setSelf, unchecked_return_type = "Promise<void>")]
    pub fn set_self(&self, mute: Option<bool>, deaf: Option<bool>) -> js_sys::Promise {
        let inner = Rc::clone(&self.inner);
        wasm_bindgen_futures::future_to_promise(async move {
            let shared = inner
                .shared
                .upgrade()
                .ok_or_else(|| error(&Error::Closed))?;
            let body = Update {
                self_mute: mute,
                self_deaf: deaf,
                ..Update::default()
            };
            // Undeafened before the host hears it: peers rekey for this stay once it
            // announces the change, and keys that came while it was still deafened would be
            // dropped. (Refused, the host still lists it deafened, so no peer wraps it
            // anything.)
            if deaf == Some(false)
                && let Ok(mut stay) = inner.stay.try_borrow_mut()
            {
                stay.set_self(None, Some(false));
            }
            shared.command(inner.community, None, body).await?;
            if let Ok(mut stay) = inner.stay.try_borrow_mut() {
                stay.set_self(mute, deaf);
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Announces camera and screen-share flags (`null` leaves one as it is). A flag turned off
    /// also stops that video, if `setVideoTrack` sent one.
    #[wasm_bindgen(js_name = setVideo, unchecked_return_type = "Promise<void>")]
    pub fn set_video(&self, video: Option<bool>, stream: Option<bool>) -> js_sys::Promise {
        let inner = Rc::clone(&self.inner);
        wasm_bindgen_futures::future_to_promise(async move {
            for (kind, on) in [(VideoKind::Camera, video), (VideoKind::Screen, stream)] {
                if on == Some(false) {
                    inner.stop_video(kind);
                }
            }
            inner.announce(video, stream).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Sends `track` as this member's `kind` (`"camera"` or `"screen"`) video, sealed for each
    /// peer, or stops it with `null`. The flag (`self_video` or `self_stream`) is announced
    /// first, and nothing is sent if the host refuses it; stopping sends nothing more, then
    /// clears the flag. Browsers only.
    #[wasm_bindgen(js_name = setVideoTrack, unchecked_return_type = "Promise<void>")]
    pub fn set_video_track(
        &self,
        #[wasm_bindgen(unchecked_param_type = "\"camera\" | \"screen\"")] kind: &str,
        #[wasm_bindgen(unchecked_param_type = "MediaStreamTrack | null")] track: JsValue,
    ) -> js_sys::Promise {
        let inner = Rc::clone(&self.inner);
        let kind = VideoKind::from_name(kind);
        wasm_bindgen_futures::future_to_promise(async move {
            let kind = kind.ok_or_else(|| failure("voice", "kind is \"camera\" or \"screen\""))?;
            if inner.peers.borrow().is_none() {
                return Err(error(&Error::Closed));
            }
            let flag = |on| match kind {
                VideoKind::Camera => (Some(on), None),
                VideoKind::Screen => (None, Some(on)),
            };
            if track.is_null() || track.is_undefined() {
                inner.stop_video(kind);
                let (video, stream) = flag(false);
                inner.announce(video, stream).await?;
                return Ok(JsValue::UNDEFINED);
            }
            // Nothing is announced that this browser could not send.
            if let Some(why) = video_support() {
                return Err(failure("unsupported", why));
            }
            let on = inner.stay.try_borrow().is_ok_and(|s| s.video_on(kind));
            if !on {
                let (video, stream) = flag(true);
                inner.announce(video, stream).await?;
            }
            match inner.peers.borrow().as_ref() {
                Some(p) => p.set_video_track(kind.name(), &track)?,
                None => return Err(error(&Error::Closed)),
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Leaves the channel: connections close, and the host tells everyone.
    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn leave(&self) -> js_sys::Promise {
        let inner = Rc::clone(&self.inner);
        let ended = inner.ended.get();
        inner.finish();
        wasm_bindgen_futures::future_to_promise(async move {
            if ended {
                return Ok(JsValue::UNDEFINED);
            }
            let shared = inner
                .shared
                .upgrade()
                .ok_or_else(|| error(&Error::Closed))?;
            shared.command(inner.community, None, Leave {}).await?;
            Ok(JsValue::UNDEFINED)
        })
    }
}

/// The options `joinVoice` takes.
struct Options {
    allow_direct: bool,
    self_mute: bool,
    self_deaf: bool,
    track: JsValue,
    /// The most revealing `ice_policy` the user agreed to (`consent`: "relay", "all",
    /// "direct").
    consent: Option<IcePolicy>,
}

fn options(v: &JsValue) -> Options {
    let flag = |name: &str| {
        js_sys::Reflect::get(v, &name.into())
            .ok()
            .and_then(|f| f.as_bool())
            .unwrap_or(false)
    };
    Options {
        allow_direct: flag("allowDirect"),
        self_mute: flag("selfMute"),
        self_deaf: flag("selfDeaf"),
        track: js_sys::Reflect::get(v, &"track".into()).unwrap_or(JsValue::NULL),
        consent: js_sys::Reflect::get(v, &"consent".into())
            .ok()
            .and_then(|c| c.as_string())
            .and_then(|c| serde_json::from_value(serde_json::Value::String(c)).ok()),
    }
}

/// The RTCPeerConnection configuration for `paths`: the host's TURN servers when relaying,
/// and the relay alone unless a direct path is allowed.
fn rtc_config(paths: Paths, servers: &[IceServer]) -> JsValue {
    let servers: &[IceServer] = if paths.relay { servers } else { &[] };
    to_js(&json!({
        "iceServers": servers,
        "iceTransportPolicy": if paths.host { "all" } else { "relay" },
    }))
}

/// Joins `channel` (see `Client.joinVoice`).
pub(super) async fn join(
    shared: Rc<Shared>,
    community: CommunityId,
    channel: ChannelId,
    opts: JsValue,
) -> Result<JsValue, JsValue> {
    if let Some(why) = voice_support() {
        return Err(failure("unsupported", why));
    }
    let o = options(&opts);
    let me = (shared.cache.lock().ok())
        .and_then(|c| c.get(&community).map(|x| x.me))
        .ok_or_else(|| error(&Error::UnknownCommunity))?;
    let member_key = Store::new(shared.port.clone())
        .load_key(&community, "member.key")
        .map_err(|e| error(&e))?;
    let pins = Box::new(WebPins {
        shared: Rc::downgrade(&shared),
        community,
    });
    let keys = StayKeys::new(member_key, community, channel, me, now(), pins)
        .map_err(|e| failure("voice", format!("voice keys: {e}")))?;
    // The welcome named the host's policy: the user is asked before the host hears of the
    // join. Without one (voice is off there) the host refuses the join.
    let known = (shared.cache.lock().ok()).and_then(|c| c.get(&community)?.voice_policy);
    if let Some(policy) = known
        && !consent::consented(policy, o.consent)
    {
        return Err(error(&Error::VoiceConsent(policy)));
    }
    if !shared.claim_voice(community) {
        return Err(failure(
            "voice",
            "already in a voice channel of this community; leave it first",
        ));
    }
    let body = Join {
        channel_id: Some(channel),
        key_package: Opaque(keys.key_package()),
        self_mute: o.self_mute,
        self_deaf: o.self_deaf,
    };
    let joined: Joined = match shared.command(community, Some(channel), body).await {
        Ok(j) => j,
        Err(e) => {
            shared.unclaim_voice(community);
            return Err(e);
        }
    };
    let refuse_with = |e: JsValue| {
        let shared = Rc::clone(&shared);
        async move {
            shared.unclaim_voice(community);
            let _ = shared.command(community, None, Leave {}).await;
            Err::<JsValue, JsValue>(e)
        }
    };
    // The policy changed since the welcome: nothing has reached a relay or a peer yet.
    if !consent::consented(joined.ice_policy, o.consent) {
        return refuse_with(error(&Error::VoiceConsent(joined.ice_policy))).await;
    }
    let refuse = |text: String| refuse_with(failure("voice", text));
    let mut paths = match policy::decide(joined.ice_policy, o.allow_direct) {
        Ok(p) => p,
        Err(r) => return refuse(r.text().into()).await,
    };
    let mut notice = None;
    if paths.relay {
        let relayed = !joined.ice_servers.is_empty() && {
            let probe = probe_relay(&rtc_config(paths, &joined.ice_servers), RELAY_PROBE_MS);
            wasm_bindgen_futures::JsFuture::from(probe)
                .await
                .is_ok_and(|v| v.is_truthy())
        };
        if !relayed {
            let text = "the host's TURN relay gave no allocation (none listed, unreachable, or it \
                        refused the credentials)";
            if !paths.host {
                return refuse(text.into()).await;
            }
            paths = Paths::DIRECT;
            notice = Some(format!("{text}; using the direct path only"));
        }
    }
    let stay = Stay::new(me, &joined, keys, o.self_mute, o.self_deaf, false);
    let inner = Rc::new(VoiceInner {
        shared: Rc::downgrade(&shared),
        community,
        channel,
        session: joined.voice_session,
        paths,
        stay: RefCell::new(stay),
        peers: RefCell::new(None),
        hooks: RefCell::new(Vec::new()),
        handlers: RefCell::new(HashMap::new()),
        links: RefCell::new(HashMap::new()),
        ended: Cell::new(false),
        pending: RefCell::new(Vec::new()),
        sent: Cell::new(0.0),
        received: Cell::new(0.0),
        refused: Cell::new(0.0),
        video_sent: Cell::new(0.0),
        video_received: Cell::new(0.0),
        video_refused: Cell::new(0.0),
    });
    let (obj, keep) = hooks(&inner);
    let peers = Peers::new(&rtc_config(paths, &joined.ice_servers), &obj, &o.track);
    peers.set_bitrate(joined.bitrate);
    *inner.peers.borrow_mut() = Some(peers);
    *inner.hooks.borrow_mut() = keep;
    shared
        .voices
        .borrow_mut()
        .insert(community, Rc::clone(&inner));
    let mut acts: Vec<Act> = notice
        .map(|text| Act::Event(VoiceEvent::Warning(text)))
        .into_iter()
        .collect();
    acts.extend(inner.stay.borrow_mut().begin(&joined, now()));
    *inner.pending.borrow_mut() = acts;
    shared.wake();
    Ok(WebVoice { inner }.into())
}

/// Why this runtime cannot send or show end-to-end encrypted camera and screen video, or
/// `null` when it can (a browser with WebRTC Encoded Transform and VP8).
#[wasm_bindgen(js_name = videoSupport)]
#[must_use]
pub fn video_support_now() -> Option<String> {
    video_support()
}

/// The Opus packets of an Ogg Opus file (`.opus`, or `.ogg` with Opus), in order: what
/// `VoiceConnection.play` sends.
///
/// # Errors
/// Not Ogg Opus, a damaged page, or a packet over the size Opus allows.
#[wasm_bindgen(js_name = opusPackets, unchecked_return_type = "Uint8Array[]")]
pub fn opus_packets(file: &[u8]) -> Result<js_sys::Array, JsValue> {
    let mut reader = crate::voice::ogg::OggOpus::new(std::io::Cursor::new(file));
    let out = js_sys::Array::new();
    while let Some(packet) = reader
        .next_packet()
        .map_err(|e| failure("voice", format!("not a playable Ogg Opus file: {e}")))?
    {
        out.push(&js_sys::Uint8Array::from(packet.as_slice()));
    }
    Ok(out)
}

/// The samples (48 kHz) one Opus packet holds, from its first byte; 0 for one that is not
/// Opus.
#[wasm_bindgen(js_name = opusSamples)]
#[must_use]
pub fn opus_samples(packet: &[u8]) -> u32 {
    crate::voice::ogg::packet_samples(packet).unwrap_or(0)
}
