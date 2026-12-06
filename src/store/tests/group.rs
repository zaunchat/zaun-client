//! Groups: many writes in one transaction, each still all or nothing.
use super::{Bed, both};
use crate::store::{Op, StoreError};

fn a_group_keeps_its_writes_but_not_one_that_failed(mut d: Bed) {
    let mut s = d.store("k");
    s.begin_group().unwrap();
    s.put("ns", b"a", b"1").unwrap();
    let failed = s.apply(vec![
        Op::Put {
            ns: "ns",
            key: b"b".to_vec(),
            value: b"2".to_vec(),
        },
        Op::Put {
            ns: "bad\0ns",
            key: b"k".to_vec(),
            value: b"v".to_vec(),
        },
    ]);
    assert!(matches!(failed, Err(StoreError::Invalid(_))));
    s.put("ns", b"c", b"3").unwrap();
    assert_eq!(s.get("ns", b"a").unwrap().as_deref(), Some(&b"1"[..]));
    s.end_group().unwrap();
    d.close(s);
    let mut s = d.store("k");
    assert_eq!(s.get("ns", b"a").unwrap().as_deref(), Some(&b"1"[..]));
    assert_eq!(s.get("ns", b"b").unwrap(), None);
    assert_eq!(s.get("ns", b"c").unwrap().as_deref(), Some(&b"3"[..]));
}

both!(a_group_keeps_its_writes_but_not_one_that_failed);

#[cfg(feature = "native")]
#[test]
fn a_group_never_ended_keeps_nothing_on_sqlite() {
    let mut d = Bed::new(super::Kind::Sqlite);
    let mut s = d.store("k");
    s.put("ns", b"before", b"1").unwrap();
    s.begin_group().unwrap();
    s.put("ns", b"inside", b"2").unwrap();
    d.close(s);
    let mut s = d.store("k");
    assert_eq!(s.get("ns", b"before").unwrap().as_deref(), Some(&b"1"[..]));
    assert_eq!(s.get("ns", b"inside").unwrap(), None);
}
