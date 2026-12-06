//! The host's friends: each a client of its own that joins the host's invitation, then closes, so only the host runs while it sends.

use std::path::Path;
use std::time::Duration;

use simplex_client::{Client, Event};

use crate::pump::Pump;

const WAIT: Duration = Duration::from_secs(120);

fn peer(root: &Path, relay: &str, i: usize, link: &str) -> Client {
    let c = Client::builder(root.join(format!("p{i}")))
        .name(format!("p{i}"))
        .key("key")
        .relay(relay)
        .log(std::io::sink())
        .start()
        .expect("start a peer");
    c.connect(link).expect("join the invitation");
    loop {
        match c.next_event(WAIT).expect("the peer's friend") {
            Event::FriendAdd(_) => return c,
            _ => continue,
        }
    }
}

/// Connects `n` friends to `host`, `wave` at a time, and returns their ids on the host. A
/// wave over the engine's `MAX_INVITATIONS` (16) loses its oldest invitations.
pub fn connect_all(
    host: &Client,
    pump: &Pump,
    relay: &str,
    root: &Path,
    n: usize,
    wave: usize,
) -> Vec<i64> {
    let mut done = 0;
    while done < n {
        let k = wave.min(n - done);
        let links: Vec<String> = (0..k)
            .map(|_| host.create_invite().expect("an invitation"))
            .collect();
        let peers: Vec<Client> = std::thread::scope(|s| {
            let joins: Vec<_> = links
                .iter()
                .enumerate()
                .map(|(j, link)| s.spawn(move || peer(root, relay, done + j, link)))
                .collect();
            joins
                .into_iter()
                .map(|j| j.join().expect("a peer"))
                .collect()
        });
        done += k;
        pump.wait_friends(done, WAIT);
        std::thread::scope(|s| {
            for p in peers {
                s.spawn(move || p.close());
            }
        });
        eprintln!("connected {done}/{n}");
    }
    pump.friends()
}
