//! Root recovery in the driver: a key that is not the committed recovery key is refused
//! before anything is staged, and a rotation whose answer was lost is kept from its staged keys
//! once the host shows it.

use crossbeam_channel::bounded;
use zaun_community_protocol::client::ExpectedHost;
use zaun_community_protocol::client::owner::{self, DescriptorContent, Genesis, HostInfo};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::signed::{ValidPair, validate_pair};

use super::connect::session;
use super::removed_tests::{HOST, driver, offline_client};
use super::state::Link;
use crate::owner::{EXPORTED, RECOVERY, ROOT, STAGED_RECOVERY, STAGED_ROOT};
use crate::store::Store;

const FRIEND: i64 = 7;

fn genesis(root: &SecretKey, recovery: &SecretKey) -> Genesis {
    let host = HostInfo::new(
        SecretKey::generate().unwrap().public_key(),
        vec!["simplex:/contact#/?v=2-7&smp=host".into()],
    );
    let member = SecretKey::generate().unwrap().public_key();
    let content = DescriptorContent::new("Recovered");
    owner::genesis(root, &recovery.public_key(), &member, content, &host, 1).unwrap()
}

/// An owner's connection to its community, whose verified pair is `pair`.
fn owner_link(d: &mut super::run::Driver, pair: ValidPair) {
    let mut link = Link::new(FRIEND, session(ExpectedHost::Id(HOST), |_| {}), None);
    link.community = Some(pair.descriptor().object().community_id);
    link.pair = Some(Box::new(pair));
    d.links.insert(FRIEND, link);
}

#[test]
fn a_key_that_is_not_the_committed_recovery_key_is_refused_and_nothing_is_staged() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    let (root, recovery) = (
        SecretKey::generate().unwrap(),
        SecretKey::generate().unwrap(),
    );
    let g = genesis(&root, &recovery);
    let c = g.community_id();
    let (desc, deleg) = (g.descriptor.to_json(), g.delegation.to_json());
    owner_link(
        &mut d,
        validate_pair(&c, &desc, &deleg, &[], None, 2).unwrap(),
    );

    let (tx, rx) = bounded(1);
    d.recover_root(c, root, tx);
    let refused = rx.try_recv().unwrap().unwrap_err();
    assert!(refused.to_string().contains("recovery key"), "{refused}");
    let s = Store::new(&store);
    assert!(!s.has_key(&c, STAGED_ROOT) && !s.has_key(&c, STAGED_RECOVERY));
    client.close();
}

#[test]
fn a_rotation_the_host_shows_after_its_answer_was_lost_is_kept_from_its_staged_keys() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    let (root, recovery) = (
        SecretKey::generate().unwrap(),
        SecretKey::generate().unwrap(),
    );
    let g = genesis(&root, &recovery);
    let c = g.community_id();
    let s = Store::new(&store);
    s.create_key(&c, ROOT, &root).unwrap();
    s.create_key(&c, RECOVERY, &recovery).unwrap();
    s.put_private(&c, EXPORTED, b"5").unwrap();

    // The rotation went out and the host took it; its answer never came back.
    let rotated = owner::rotate_root(g.descriptor.object(), &recovery, 3).unwrap();
    let next = owner::rotated_revision(g.descriptor.object(), &rotated, 3);
    let delegation = owner::resign_delegation(&recovery, g.delegation.object()).unwrap();
    let (signed, _) = owner::publish_body(next, &recovery, Some(&delegation), None).unwrap();
    s.put_private(&c, STAGED_ROOT, recovery.expose_secret())
        .unwrap();
    s.put_private(&c, STAGED_RECOVERY, rotated.recovery.expose_secret())
        .unwrap();
    // The next welcome shows that descriptor.
    let chain = [rotated.link.clone()];
    let shown = validate_pair(
        &c,
        &signed.to_json(),
        &delegation.to_json(),
        &chain,
        None,
        4,
    );
    owner_link(&mut d, shown.unwrap());

    let (tx, rx) = bounded(1);
    d.recover_root(c, SecretKey::generate().unwrap(), tx);
    assert_eq!(
        rx.try_recv().unwrap().unwrap(),
        2,
        "the revision the host shows"
    );
    let root_now = s.load_key(&c, ROOT).unwrap();
    assert_eq!(
        root_now.public_key(),
        recovery.public_key(),
        "the old recovery key is root"
    );
    let fresh = s.load_key(&c, RECOVERY).unwrap();
    assert_eq!(fresh.public_key(), rotated.recovery.public_key());
    assert!(!s.has_key(&c, STAGED_ROOT) && !s.has_key(&c, STAGED_RECOVERY));
    assert!(
        s.get_private(&c, EXPORTED).is_none(),
        "the new key was never exported"
    );
    client.close();
}

#[test]
fn a_retry_before_the_host_settled_a_rotation_keeps_its_staged_next_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &store);
    let (root, recovery) = (
        SecretKey::generate().unwrap(),
        SecretKey::generate().unwrap(),
    );
    let g = genesis(&root, &recovery);
    let c = g.community_id();
    let (desc, deleg) = (g.descriptor.to_json(), g.delegation.to_json());
    owner_link(
        &mut d,
        validate_pair(&c, &desc, &deleg, &[], None, 2).unwrap(),
    );
    let s = Store::new(&store);

    // The first try stages its keys (its publish cannot go out here: no welcome yet).
    let (tx, rx) = bounded(1);
    d.recover_root(c, SecretKey::from_bytes(recovery.expose_secret()), tx);
    assert!(rx.try_recv().unwrap().is_err());
    let next = s.load_key(&c, STAGED_RECOVERY).unwrap().public_key();

    // The host may have taken it: a retry rotates to the same next key, never a new one.
    let (tx, rx) = bounded(1);
    d.recover_root(c, recovery, tx);
    assert!(rx.try_recv().unwrap().is_err());
    assert_eq!(s.load_key(&c, STAGED_RECOVERY).unwrap().public_key(), next);
    client.close();
}
