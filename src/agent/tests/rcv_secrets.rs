//! A receive queue keeps its server and e2e secrets in memory (`records/queues.rs`), and a key set in place afterwards is never answered with the old key's secret.
use super::support::server;
use crate::agent::records::RcvQueue;
use crate::crypto::{Alg, KeyPair, Memo, dh};
use crate::encoding::Version;

#[test]
fn a_receive_queues_kept_secrets_follow_the_keys_they_came_from() {
    let key = || KeyPair::generate(Alg::X25519).unwrap().private;
    let mut rq = RcvQueue {
        server: server(),
        rcv_id: vec![1; 24],
        snd_id: vec![2; 24],
        auth: KeyPair::generate(Alg::Ed25519).unwrap().private,
        dh_priv: key(),
        server_dh: None,
        e2e_priv: key(),
        peer_e2e: None,
        client_version: Version(4),
        server_secret: Memo::default(),
        e2e_secret: Memo::default(),
    };
    let (a, b) = (
        KeyPair::generate(Alg::X25519).unwrap(),
        KeyPair::generate(Alg::X25519).unwrap(),
    );
    rq.server_dh = Some(a.public.clone());
    assert_eq!(
        rq.server_secret().unwrap().as_bytes(),
        dh(&a.public, &rq.dh_priv).unwrap().as_bytes()
    );
    assert_eq!(
        rq.server_secret().unwrap().as_bytes(),
        dh(&a.public, &rq.dh_priv).unwrap().as_bytes()
    );
    rq.server_dh = Some(b.public.clone());
    assert_eq!(
        rq.server_secret().unwrap().as_bytes(),
        dh(&b.public, &rq.dh_priv).unwrap().as_bytes()
    );

    assert_eq!(
        rq.e2e_secret(&a.public).unwrap().as_bytes(),
        dh(&a.public, &rq.e2e_priv).unwrap().as_bytes()
    );
    assert_eq!(
        rq.e2e_secret(&b.public).unwrap().as_bytes(),
        dh(&b.public, &rq.e2e_priv).unwrap().as_bytes()
    );
    // A copy made after the first use keeps what was worked out.
    let copy = rq.clone();
    assert_eq!(
        copy.e2e_secret(&a.public).unwrap().as_bytes(),
        dh(&a.public, &rq.e2e_priv).unwrap().as_bytes()
    );
}
