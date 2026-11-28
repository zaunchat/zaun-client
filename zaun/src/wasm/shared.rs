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
    /// The answer, once the driver sent it; `None` while it has not.
    pub(super) poll: Box<dyn FnMut() -> Option<Result<JsValue, Error>>>,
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
        (timeout_ms, join_timeout_ms): (i64, i64),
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
            Ok(r) => Some(r.and_then(&done)),
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            Err(crossbeam_channel::TryRecvError::Disconnected) => Some(Err(Error::Closed)),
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
            if exited {
                self.stop();
            }
            if restored && let Some((resolve, client)) = self.started.borrow_mut().take() {
                let _ = resolve.call1(&JsValue::NULL, &client);
            }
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

    fn settle(&self) {
        let now = wall_ms();
        let mut done = Vec::new();
        {
            let mut waiting = self.waiting.borrow_mut();
            let mut i = 0;
            while i < waiting.len() {
                let w = &mut waiting[i];
                let result = (w.poll)()
                    .or_else(|| (w.deadline <= now).then_some(Err(Error::Timeout(w.what))));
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
                Err(e) => w.reject.call1(&JsValue::NULL, &error(&e)),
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
            || !self.waiting.borrow().is_empty();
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

fn web_error(message: &str, e: &JsValue) {
    console_error2(message, e);
}
