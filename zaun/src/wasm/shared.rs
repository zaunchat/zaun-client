//! What the client object, its timer and the SimpleX layer share, and the one loop that runs
//! the driver: SimpleX input and calls in, then frames out, answers settled and events told.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

use crossbeam_channel::Receiver;
use simplex_client::engine::Clock;
use wasm_bindgen::JsValue;

use super::convert::{error, failure, to_js};
use super::timer::Timer;
use crate::driver::{Driver, Request};
use crate::error::Error;
use crate::event::Event;
use crate::wire::Wire;

/// How long the timer waits when nothing is connected or waiting.
const IDLE_MS: u64 = 1_000;

/// What the SimpleX layer and the calls hand the driver.
pub(super) enum Input {
    /// The SimpleX client is ready and its chat list loaded: saved communities resume.
    Restore,
    Wire(Wire),
}

/// A promise waiting for the driver's answer.
pub(super) struct Waiting {
    /// The answer (or the JS error), once it is here; `None` while it is not.
    pub(super) poll: Box<dyn FnMut() -> Option<Result<JsValue, JsValue>>>,
    pub(super) resolve: js_sys::Function,
    pub(super) reject: js_sys::Function,
    /// Wall ms after which it fails with `timeout`.
    pub(super) deadline: i64,
    pub(super) what: &'static str,
}

/// One per client. The timer and the SimpleX layer hold it weakly.
pub(super) struct Shared {
    pub(super) sx: simplex_client::wasm::Client,
    /// The driver's port: the same client, and the requests it queued for it.
    pub(super) port: crate::sx::Sx,
    /// Closed: no driver call is taken any more. Read without borrowing the driver, so a
    /// handler running inside a SimpleX run can ask.
    closed: Cell<bool>,
    /// `None` once closed.
    pub(super) driver: RefCell<Option<Driver>>,
    pub(super) cache: crate::driver::Shared,
    pub(super) events: Receiver<Event>,
    /// Eviction: emptied by every run, which each input starts.
    pub(super) inbox: RefCell<VecDeque<Input>>,
    /// Eviction: emptied by every run, which each call starts.
    pub(super) requests: RefCell<VecDeque<Request>>,
    /// Eviction: each leaves with its answer, at its deadline, or when the client closes.
    pub(super) waiting: RefCell<Vec<Waiting>>,
    /// Bounded by the program's own `on` calls; `off` removes one, a `once` goes when called.
    pub(super) handlers: RefCell<HashMap<String, Vec<(js_sys::Function, bool)>>>,
    pub(super) timer: RefCell<Option<Timer>>,
    /// `start`'s promise and the client it resolves with, until the saved communities are
    /// restored.
    pub(super) started: RefCell<Option<(js_sys::Function, JsValue)>>,
    pub(super) timeout_ms: i64,
    pub(super) join_timeout_ms: i64,
    /// How long an attachment's upload or download may take.
    pub(super) transfer_timeout_ms: i64,
    /// Every community's pinned member keys, shared with the driver, which writes them.
    pub(super) pins: crate::pins::Book,
    /// The host's voice events for each voice stay, filled by the driver.
    pub(super) routes: crate::voice::Routes,
    /// Encrypted channels' state, shared with the driver: what this member read, for history.
    pub(super) e2ee: crate::e2ee::Shared,
    /// The voice stays, by community.
    pub(super) voices: RefCell<
        std::collections::BTreeMap<
            zaun_community_protocol::ids::CommunityId,
            std::rc::Rc<super::voice::VoiceInner>,
        >,
    >,
    /// The XFTP servers this client's uploads go to, from its relays.
    pub(super) upload_servers: Vec<simplex_client::xftp::XftpServer>,
    /// Custom emoji and sticker images by hash, bounded ([`crate::expressions::ImageCache`]).
    pub(super) images: RefCell<crate::expressions::ImageCache>,
    /// Uploads whose progress JS asked for. Eviction: each leaves once the driver let go of
    /// its upload, and all when the client closes.
    pub(super) uploads: RefCell<Vec<super::upload_progress::Watch>>,
    /// The saved communities were restored; the engine's `Ready` comes once per start.
    restored: Cell<bool>,
    busy: Cell<bool>,
    again: Cell<bool>,
}

pub(super) fn wall_ms() -> i64 {
    simplex_client::wasm::JsClock.wall_ms()
}

impl Shared {
    pub(super) fn new(
        port: crate::sx::Sx,
        driver: Driver,
        cache: crate::driver::Shared,
        events: Receiver<Event>,
        (timeout_ms, join_timeout_ms, transfer_timeout_ms): (i64, i64, i64),
        upload_servers: Vec<simplex_client::xftp::XftpServer>,
        (pins, routes, e2ee): (crate::pins::Book, crate::voice::Routes, crate::e2ee::Shared),
    ) -> Self {
        Self {
            sx: port.0.handle(),
            port,
            closed: Cell::new(false),
            driver: RefCell::new(Some(driver)),
            cache,
            events,
            inbox: RefCell::new(VecDeque::new()),
            requests: RefCell::new(VecDeque::new()),
            waiting: RefCell::new(Vec::new()),
            handlers: RefCell::new(HashMap::new()),
            timer: RefCell::new(None),
            started: RefCell::new(None),
            timeout_ms,
            join_timeout_ms,
            transfer_timeout_ms,
            upload_servers,
            images: RefCell::default(),
            uploads: RefCell::default(),
            pins,
            routes,
            e2ee,
            voices: RefCell::new(std::collections::BTreeMap::new()),
            restored: Cell::new(false),
            busy: Cell::new(false),
            again: Cell::new(false),
        }
    }

    pub(super) fn post(&self, input: Input) {
        self.inbox.borrow_mut().push_back(input);
        self.run();
    }

    /// Hands the driver `request` and settles a promise with its answer, converted by `done`.
    pub(super) fn ask<T: 'static>(
        &self,
        make: impl FnOnce(crossbeam_channel::Sender<crate::Result<T>>) -> Request,
        done: impl Fn(T) -> crate::Result<JsValue> + 'static,
        wait_ms: i64,
        what: &'static str,
    ) -> js_sys::Promise {
        if self.closed.get() {
            return js_sys::Promise::reject(&error(&Error::Closed));
        }
        let (tx, rx) = crossbeam_channel::bounded::<crate::Result<T>>(1);
        let mut parts = None;
        let promise = js_sys::Promise::new(&mut |resolve, reject| parts = Some((resolve, reject)));
        let Some((resolve, reject)) = parts else {
            return promise;
        };
        let poll = Box::new(move || match rx.try_recv() {
            Ok(r) => Some(r.and_then(&done).map_err(|e| error(&e))),
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            Err(crossbeam_channel::TryRecvError::Disconnected) => Some(Err(error(&Error::Closed))),
        });
        self.waiting.borrow_mut().push(Waiting {
            poll,
            resolve,
            reject,
            deadline: wall_ms().saturating_add(wait_ms),
            what,
        });
        self.requests.borrow_mut().push_back(make(tx));
        self.run();
        promise
    }

    /// A promise settled by `poll` on a later run (each input, or the timer while it waits),
    /// rejected with `timeout` after `wait_ms`.
    pub(super) fn watch(
        &self,
        poll: Box<dyn FnMut() -> Option<Result<JsValue, JsValue>>>,
        wait_ms: i64,
        what: &'static str,
    ) -> js_sys::Promise {
        if self.closed.get() {
            return js_sys::Promise::reject(&error(&Error::Closed));
        }
        let mut parts = None;
        let promise = js_sys::Promise::new(&mut |resolve, reject| parts = Some((resolve, reject)));
        let Some((resolve, reject)) = parts else {
            return promise;
        };
        self.waiting.borrow_mut().push(Waiting {
            poll,
            resolve,
            reject,
            deadline: wall_ms().saturating_add(wait_ms),
            what,
        });
        self.run();
        promise
    }

    /// Hands the driver `request` with no answer awaited.
    pub(super) fn tell_driver(&self, request: Request) {
        if !self.closed.get() {
            self.requests.borrow_mut().push_back(request);
            self.run();
        }
    }

    /// [`ask`](Self::ask) awaited from Rust, for calls of several steps: the driver's answer
    /// itself, or what JS would get as the rejection.
    pub(super) async fn answer<T: 'static>(
        &self,
        make: impl FnOnce(crossbeam_channel::Sender<crate::Result<T>>) -> Request,
        wait_ms: i64,
        what: &'static str,
    ) -> Result<T, JsValue> {
        let slot: std::rc::Rc<RefCell<Option<T>>> = std::rc::Rc::default();
        let keep = std::rc::Rc::clone(&slot);
        let done = move |v: T| {
            *keep.borrow_mut() = Some(v);
            Ok(JsValue::UNDEFINED)
        };
        wasm_bindgen_futures::JsFuture::from(self.ask(make, done, wait_ms, what)).await?;
        let got = slot.borrow_mut().take();
        got.ok_or_else(|| error(&Error::Closed))
    }

    /// A typed command awaited from Rust: its decoded response, or the refusal.
    pub(super) async fn command<B>(
        &self,
        community: zaun_community_protocol::ids::CommunityId,
        channel: Option<zaun_community_protocol::ids::ChannelId>,
        body: B,
    ) -> Result<B::Response, JsValue>
    where
        B: zaun_community_protocol::command::Body + Send + 'static,
        B::Response: serde::de::DeserializeOwned + 'static,
    {
        self.command_within(community, channel, body, self.timeout_ms)
            .await
    }

    /// [`command`](Self::command), waiting at most `wait_ms`.
    pub(super) async fn command_within<B>(
        &self,
        community: zaun_community_protocol::ids::CommunityId,
        channel: Option<zaun_community_protocol::ids::ChannelId>,
        body: B,
        wait_ms: i64,
    ) -> Result<B::Response, JsValue>
    where
        B: zaun_community_protocol::command::Body + Send + 'static,
        B::Response: serde::de::DeserializeOwned + 'static,
    {
        let send: crate::driver::SendFn = Box::new(
            move |s: &mut zaun_community_protocol::client::Session, now: u64| {
                s.send(&body, Some(community), channel, now)
            },
        );
        let r: zaun_community_protocol::client::Response = self
            .answer(
                |reply| Request::Command {
                    community,
                    kind: B::NAME,
                    channel,
                    send,
                    reply,
                },
                wait_ms,
                B::NAME,
            )
            .await?;
        r.decode::<B>()
            .map_err(|e| error(&crate::error::refused(B::NAME, e)))
    }

    /// Runs every waiting input to completion, then settles answers and tells JS, then again
    /// while handlers gave it more; then sets the timer. No borrow is held while JS runs.
    pub(super) fn run(&self) {
        if self.busy.replace(true) {
            self.again.set(true);
            return;
        }
        loop {
            self.again.set(false);
            let inbox = std::mem::take(&mut *self.inbox.borrow_mut());
            let requests = std::mem::take(&mut *self.requests.borrow_mut());
            let mut exited = false;
            let mut restored = false;
            if let Some(d) = self.driver.borrow_mut().as_mut() {
                for input in inbox {
                    match input {
                        Input::Restore if !self.restored.replace(true) => {
                            d.restore();
                            restored = true;
                        }
                        Input::Restore => {}
                        Input::Wire(Wire::Exited) => exited = true,
                        Input::Wire(w) => d.on_wire(w),
                    }
                }
                for r in requests {
                    d.on_request(r);
                }
                d.tick();
                d.flush();
            }
            self.send_out();
            self.step_voices();
            if exited {
                self.stop();
            }
            if restored && let Some((resolve, client)) = self.started.borrow_mut().take() {
                let _ = resolve.call1(&JsValue::NULL, &client);
            }
            self.tell_progress();
            self.settle();
            self.tell();
            if !self.again.get() {
                break;
            }
        }
        self.busy.set(false);
        self.arm();
    }

    /// Hands SimpleX what the driver queued, in order, with the driver released: a send may
    /// run JS handlers right away, and they may call this client.
    fn send_out(&self) {
        loop {
            let next = self.port.1.borrow_mut().pop_front();
            let Some(r) = next else { return };
            if self.sx.send(r).is_err() {
                self.port.1.borrow_mut().clear();
                return;
            }
        }
    }

    /// Each voice stay hears what the host said for it.
    fn step_voices(&self) {
        let voices: Vec<_> = self.voices.borrow().values().cloned().collect();
        for v in voices {
            let inputs: Vec<_> = (self.routes.lock().ok())
                .and_then(|mut m| m.get_mut(&v.community).map(std::mem::take))
                .map(Vec::from)
                .unwrap_or_default();
            v.step(inputs);
        }
    }

    /// Takes `community`'s voice route; `false` when a stay already has it.
    pub(super) fn claim_voice(&self, community: zaun_community_protocol::ids::CommunityId) -> bool {
        let Ok(mut map) = self.routes.lock() else {
            return false;
        };
        if map.contains_key(&community) {
            return false;
        }
        map.insert(community, VecDeque::new());
        true
    }

    pub(super) fn unclaim_voice(&self, community: zaun_community_protocol::ids::CommunityId) {
        if let Ok(mut map) = self.routes.lock() {
            map.remove(&community);
        }
    }

    /// A stay is over: its route and its place go.
    pub(super) fn end_voice(
        &self,
        community: zaun_community_protocol::ids::CommunityId,
        _session: zaun_community_protocol::ids::VoiceSessionId,
    ) {
        self.unclaim_voice(community);
        if let Ok(mut voices) = self.voices.try_borrow_mut() {
            voices.remove(&community);
        }
    }

    /// Ends every voice stay now (connections closed, nothing more sealed) and names their
    /// communities, which still have to be told (`voice.leave`).
    pub(super) fn end_all_voices(&self) -> Vec<zaun_community_protocol::ids::CommunityId> {
        let voices = std::mem::take(&mut *self.voices.borrow_mut());
        for v in voices.values() {
            v.finish();
        }
        voices.into_keys().collect()
    }

    /// A run on the next turn of the timer.
    pub(super) fn wake(&self) {
        if let Some(timer) = self.timer.borrow().as_ref() {
            timer.arm(0);
        }
    }

    fn settle(&self) {
        let now = wall_ms();
        let mut done = Vec::new();
        {
            let mut waiting = self.waiting.borrow_mut();
            let mut i = 0;
            while i < waiting.len() {
                let w = &mut waiting[i];
                let result = (w.poll)()
                    .or_else(|| (w.deadline <= now).then(|| Err(error(&Error::Timeout(w.what)))));
                match result {
                    Some(r) => done.push((waiting.swap_remove(i), r)),
                    None => i += 1,
                }
            }
        }
        for (w, r) in done {
            // A promise's own functions do not throw.
            let _ = match r {
                Ok(v) => w.resolve.call1(&JsValue::NULL, &v),
                Err(e) => w.reject.call1(&JsValue::NULL, &e),
            };
        }
    }

    fn tell(&self) {
        while let Ok(e) = self.events.try_recv() {
            let (name, arg) = super::convert::event(&e);
            self.emit(name, &to_js(&arg));
        }
    }

    /// Calls each `name` handler with `arg`; one that throws is reported and the rest still run.
    pub(super) fn emit(&self, name: &str, arg: &JsValue) {
        let list: Vec<js_sys::Function> = {
            let mut handlers = self.handlers.borrow_mut();
            let Some(list) = handlers.get_mut(name) else {
                return;
            };
            let all = list.iter().map(|(f, _)| f.clone()).collect();
            list.retain(|(_, once)| !once);
            all
        };
        for f in list {
            if let Err(e) = f.call1(&JsValue::NULL, arg) {
                web_error(&format!("zaun-client: a \"{name}\" handler threw"), &e);
            }
        }
    }

    fn arm(&self) {
        let active = self.driver.borrow().as_ref().is_some_and(Driver::active)
            || !self.waiting.borrow().is_empty()
            || !self.voices.borrow().is_empty();
        let ms = if active {
            u64::try_from(crate::driver::TICK.as_millis()).unwrap_or(100)
        } else {
            IDLE_MS
        };
        if self.driver.borrow().is_some()
            && let Some(timer) = self.timer.borrow().as_ref()
        {
            timer.arm(ms);
        }
    }

    /// Saves, ends every session, and fails every waiting call with `closed`.
    pub(super) fn stop(&self) {
        if self.closed.replace(true) {
            return;
        }
        // Voice first: no frame may go out once the client is closed.
        self.end_all_voices();
        let driver = self.driver.borrow_mut().take();
        if let Some(mut d) = driver {
            d.save_all(true);
        }
        self.send_out();
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.stop();
        }
        self.inbox.borrow_mut().clear();
        self.requests.borrow_mut().clear();
        self.started.borrow_mut().take();
        self.uploads.borrow_mut().clear();
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        for w in waiting {
            let _ = w
                .reject
                .call1(&JsValue::NULL, &failure("closed", "the client is closed"));
        }
    }
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error2(message: &str, e: &JsValue);
}

pub(super) fn web_error(message: &str, e: &JsValue) {
    console_error2(message, e);
}
