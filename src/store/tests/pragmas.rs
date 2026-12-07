//! The SQLite connection keeps the settings the store has always run with.
use super::Dir;
use crate::store::sql::Db;

#[test]
fn a_new_store_runs_in_wal_with_normal_sync_secure_delete_and_a_busy_timeout() {
    let d = Dir::new();
    let db = Db::open(&d.db()).unwrap();
    let text = |p: &str| -> String { db.conn.pragma_query_value(None, p, |r| r.get(0)).unwrap() };
    let int = |p: &str| -> i64 { db.conn.pragma_query_value(None, p, |r| r.get(0)).unwrap() };
    assert_eq!(text("journal_mode"), "wal");
    assert_eq!(
        int("synchronous"),
        1,
        "NORMAL: the engine syncs the log itself"
    );
    assert_eq!(int("secure_delete"), 1);
    assert_eq!(int("foreign_keys"), 1);
    assert_eq!(int("busy_timeout"), 5000);
    assert_eq!(int("user_version"), 1, "every migration ran");
}

#[test]
fn a_reopened_store_keeps_normal_sync_so_the_engine_syncs_the_log_itself() {
    let d = Dir::new();
    drop(Db::open(&d.db()).unwrap());
    let db = Db::open(&d.db()).unwrap();
    let sync: i64 = db
        .conn
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(sync, 1, "NORMAL");
}
