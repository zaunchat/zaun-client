//! The SQLite log is copied into the database file by a thread of its own, joined when the store closes.
#![allow(clippy::disallowed_methods, reason = "the test waits on real time")]
use std::time::{Duration, Instant};

use super::Dir;
use crate::store::Store;

fn checkpoint_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("comm")).ok())
        .filter(|name| name.trim() == "store-ckpt")
        .count()
}

#[test]
fn a_long_log_is_checkpointed_by_a_thread_of_its_own() {
    let d = Dir::new();
    let mut s = Store::open(&d.db(), "k").unwrap();
    // Other tests' stores may have theirs too; this one has at least its own.
    assert!(checkpoint_threads() >= 1);
    let empty = std::fs::metadata(d.db()).unwrap().len();
    // Over SQLite's 1000-page threshold.
    for i in 0..700_u32 {
        s.put("agent", &i.to_be_bytes(), &[7; 6000]).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(10);
    while std::fs::metadata(d.db()).unwrap().len() <= empty {
        assert!(Instant::now() < end, "the log was never checkpointed");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Closing joins the thread; a thread still waiting for requests would hang here.
    drop(s);
}
