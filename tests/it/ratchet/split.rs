//! The ratchet stored in two rows (format 2): what every message changes apart from the associated data and KEM keys, which only a ratchet step changes.
use super::support::{Pair, handshake, recv, send};
use simplex_client::encoding::Encode;
use simplex_client::ratchet::Ratchet;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

fn reload_split(rc: &Ratchet) -> Ratchet {
    let (hot, cold) = (rc.to_stored_hot().unwrap(), rc.to_stored_cold().unwrap());
    Ratchet::from_stored(&hot, Some(&cold)).unwrap()
}

#[test]
fn a_ratchet_stored_in_two_rows_mid_conversation_continues_identically() {
    let Pair {
        mut alice, mut bob, ..
    } = handshake(true, true);
    assert_eq!(recv(&mut alice, &send(&mut bob, "1")), "1");
    let held = send(&mut bob, "held");
    assert_eq!(recv(&mut bob, &send(&mut alice, "2")), "2");
    assert_eq!(recv(&mut alice, &send(&mut bob, "3")), "3");
    assert!(alice.skipped_len() > 0);
    let (mut a2, mut b2) = (reload_split(&alice), reload_split(&bob));
    assert_eq!(a2.to_bytes().unwrap(), alice.to_bytes().unwrap());
    assert_eq!(recv(&mut a2, &held), "held");
    assert_eq!(recv(&mut b2, &send(&mut a2, "4")), "4");
    assert_eq!(recv(&mut a2, &send(&mut b2, "5")), "5");
}

#[test]
fn the_kem_row_changes_only_with_a_ratchet_step_and_the_hot_row_stays_small() {
    let Pair {
        mut alice, mut bob, ..
    } = handshake(true, true);
    assert_eq!(recv(&mut alice, &send(&mut bob, "1")), "1");
    let before = alice.clone();
    let wire = send(&mut alice, "2");
    assert!(alice.same_cold(&before), "a message on the same chain");
    assert_ne!(
        alice.to_stored_hot().unwrap(),
        before.to_stored_hot().unwrap()
    );
    // Under one 512-byte bucket of the sealed store, where the whole ratchet takes 8 KiB.
    assert!(alice.to_stored_hot().unwrap().len() < 480);
    assert!(alice.to_stored_cold().unwrap().len() > 4000);
    assert_eq!(recv(&mut bob, &wire), "2");
    let before = alice.clone();
    assert_eq!(recv(&mut alice, &send(&mut bob, "3")), "3");
    assert!(
        !alice.same_cold(&before),
        "a ratchet step makes new KEM keys"
    );
}

#[test]
fn a_one_row_ratchet_still_loads_and_a_hot_row_needs_its_kem_row() {
    let Pair { alice, .. } = handshake(true, true);
    let one = alice.to_stored().unwrap();
    assert!(Ratchet::is_one_row(&one));
    assert_eq!(Ratchet::from_stored(&one, None).unwrap(), alice);
    let hot = alice.to_stored_hot().unwrap();
    assert!(!Ratchet::is_one_row(&hot));
    assert!(Ratchet::from_stored(&hot, None).is_err());
    let mut cold = alice.to_stored_cold().unwrap().to_vec();
    cold[0] = 9;
    assert!(Ratchet::from_stored(&hot, Some(&cold)).is_err());
}

#[test]
fn both_rows_fit_the_buffers_set_aside_so_no_copy_of_the_keys_is_left_behind() {
    let Pair {
        mut alice, mut bob, ..
    } = handshake(true, true);
    for i in 0..3 {
        assert_eq!(recv(&mut alice, &send(&mut bob, "b")), "b");
        assert_eq!(recv(&mut bob, &send(&mut alice, "a")), "a");
        let far: Vec<_> = (0..100 * i).map(|_| send(&mut bob, "x")).collect();
        if let Some(last) = far.last() {
            assert_eq!(recv(&mut alice, last), "x");
        }
        for rc in [&alice, &bob] {
            let (hot, cold) = (rc.to_stored_hot().unwrap(), rc.to_stored_cold().unwrap());
            assert_eq!(
                hot.capacity(),
                rc.stored_capacity() - 8192 + 512,
                "hot grown, so copied"
            );
            assert_eq!(cold.capacity(), 8192, "cold grown, so copied");
        }
    }
    assert!(alice.skipped_len() > 100);
}
