//! The host's handle on the peers' process: this binary again as `BENCH_ROLE=peers`, so the peers' CPU is not counted as the host's.

use std::io::{BufRead, BufReader, Lines, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use simplex_client::Client;

use crate::pump::Pump;

const WAIT: Duration = Duration::from_secs(120);

pub struct Peers {
    child: Child,
    stdin: ChildStdin,
    out: Lines<BufReader<ChildStdout>>,
}

impl Peers {
    pub fn spawn(root: &Path) -> Self {
        let exe = std::env::current_exe().expect("this binary");
        let mut child = Command::new(exe)
            .env("BENCH_ROLE", "peers")
            .env("BENCH_PEERS_DIR", root.join("peers"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the peers' process");
        let stdin = child.stdin.take().expect("its stdin");
        let out = BufReader::new(child.stdout.take().expect("its stdout")).lines();
        Self { child, stdin, out }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Writes one line and reads the answer.
    fn ask(&mut self, line: &str) -> String {
        writeln!(self.stdin, "{line}").expect("the peers' stdin");
        self.out
            .next()
            .expect("an answer from the peers")
            .expect("a line")
    }

    /// Connects `n` peers to `host`, `wave` at a time (the engine keeps 16 invitations).
    pub fn connect_all(&mut self, host: &Client, pump: &Pump, n: usize, wave: usize) -> Vec<i64> {
        let mut done = 0;
        while done < n {
            let k = wave.min(n - done);
            let links: Vec<String> = (0..k)
                .map(|_| host.create_invite().expect("an invitation"))
                .collect();
            self.ask(&format!("join {}", links.join(" ")));
            done += k;
            pump.wait_friends(done, WAIT);
            eprintln!("connected {done}/{n}");
        }
        pump.friends()
    }

    /// Every peer queues `m` messages to the host: texts, or data when `data`.
    pub fn send(&mut self, m: usize, data: bool) {
        self.ask(&format!("send {m} {}", if data { "data" } else { "text" }));
    }

    /// Each peer answers every text from the host with one of its own.
    pub fn echo(&mut self, on: bool) {
        self.ask(&format!("echo {}", if on { "on" } else { "off" }));
    }

    /// How many texts and data messages from the host the peers got.
    pub fn got(&mut self) -> usize {
        let a = self.ask("count");
        a.strip_prefix("got ")
            .and_then(|n| n.parse().ok())
            .expect("a count")
    }

    /// Waits until the peers got `goal`.
    pub fn wait_got(&mut self, goal: usize, limit: Duration) {
        let end = std::time::Instant::now() + limit;
        while self.got() < goal {
            assert!(
                std::time::Instant::now() < end,
                "timed out waiting for the peers"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn quit(mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.child.wait();
    }
}
