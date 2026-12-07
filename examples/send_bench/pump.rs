//! Reads the host's events on a thread of its own and counts what the benchmark waits for.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use simplex_client::types::model::{Delivery, SendStatus};
use simplex_client::{Client, Event};

#[derive(Default)]
struct Counts {
    sent: AtomicUsize,
    failed: AtomicUsize,
    /// Texts and data messages from friends.
    got: AtomicUsize,
    /// The host's texts a friend's receipt says arrived.
    delivered: AtomicUsize,
    /// Eviction: none; one entry per friend the benchmark makes.
    friends: Mutex<Vec<i64>>,
}

#[derive(Clone)]
pub struct Pump(Arc<Counts>);

impl Pump {
    pub fn spawn(host: &Client) -> Self {
        let counts = Arc::new(Counts::default());
        let c = Arc::clone(&counts);
        let events = host.events();
        std::thread::spawn(move || {
            for e in events {
                match e {
                    Event::FriendAdd(f) => c.friends.lock().expect("lock").push(f.id()),
                    Event::Message(m) if !m.mine() => _ = c.got.fetch_add(1, Ordering::Relaxed),
                    Event::Data { .. } => _ = c.got.fetch_add(1, Ordering::Relaxed),
                    Event::MessageUpdate(m) if m.info().delivery == Delivery::Delivered => {
                        _ = c.delivered.fetch_add(1, Ordering::Relaxed);
                    }
                    Event::SendStatus { status, .. } => match status {
                        SendStatus::Sent => _ = c.sent.fetch_add(1, Ordering::Relaxed),
                        SendStatus::Failed { .. } | SendStatus::Refused { .. } => {
                            _ = c.failed.fetch_add(1, Ordering::Relaxed);
                        }
                        SendStatus::Queued { .. } => {}
                    },
                    _ => {}
                }
            }
        });
        Self(counts)
    }

    pub fn sent(&self) -> usize {
        self.0.sent.load(Ordering::Relaxed)
    }

    pub fn failed(&self) -> usize {
        self.0.failed.load(Ordering::Relaxed)
    }

    pub fn got(&self) -> usize {
        self.0.got.load(Ordering::Relaxed)
    }

    pub fn delivered(&self) -> usize {
        self.0.delivered.load(Ordering::Relaxed)
    }

    pub fn wait_got(&self, goal: usize, limit: Duration) {
        wait(limit, "messages", || self.got() >= goal);
    }

    pub fn wait_delivered(&self, goal: usize, limit: Duration) {
        wait(limit, "receipts", || self.delivered() >= goal);
    }

    pub fn friends(&self) -> Vec<i64> {
        self.0.friends.lock().expect("lock").clone()
    }

    pub fn wait_sent(&self, goal: usize, limit: Duration) {
        wait(limit, "sends", || self.sent() + self.failed() >= goal);
    }

    pub fn wait_friends(&self, goal: usize, limit: Duration) {
        wait(limit, "friends", || {
            self.0.friends.lock().expect("lock").len() >= goal
        });
    }
}

fn wait(limit: Duration, what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}
