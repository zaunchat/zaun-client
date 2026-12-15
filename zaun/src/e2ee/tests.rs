#![allow(clippy::unwrap_used, clippy::expect_used)]

use zaun_community_protocol::command::e2ee::{Due, Roster};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::mls::SealedBody;
use zaun_community_protocol::crypto::mls::ds::HostGroup;
use zaun_community_protocol::ids::{ChannelId, MemberId};

use super::{E2eeError, Groups};

fn member(n: u8) -> Groups {
    Groups::load(
        MemberId::from_bytes([n; 16]),
        SecretKey::generate().unwrap(),
        None,
    )
}

fn id(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

const CH: ChannelId = ChannelId::from_bytes([7; 16]);

fn roster(host: &HostGroup, add: Vec<Due>, remove: Vec<MemberId>) -> Roster {
    Roster {
        channel_id: CH,
        has_group: true,
        epoch: host.epoch(),
        members: host.members().into_iter().map(|m| m.member).collect(),
        add,
        remove,
    }
}

/// Runs a member's commit through the host like the engine does; returns the new epoch.
fn host_commit(host: &mut HostGroup, c: &zaun_community_protocol::command::e2ee::Commit) -> u64 {
    let staged = host.stage(&c.commit.0).unwrap();
    host.merge(staged, &c.group_info.0).unwrap();
    host.epoch()
}

#[test]
fn members_create_add_seal_open_and_remove() {
    let alice = member(1);
    let bob_key = SecretKey::generate().unwrap();
    let bob = Groups::load(id(2), bob_key.clone(), None);
    let carol = member(3);
    let create = alice.create(CH).unwrap();
    let mut host = HostGroup::create(CH, &create.group_info.0, &create.tree.0).unwrap();
    assert_eq!(alice.epoch(CH), Some(0));

    let (bob_kps, bob_lr) = bob.key_packages(2, true).unwrap();
    assert!(bob_lr.is_some());
    let (carol_kps, _) = carol.key_packages(1, false).unwrap();
    let add = vec![
        Due {
            member_id: id(2),
            key_package: bob_kps[0].clone(),
        },
        Due {
            member_id: id(3),
            key_package: carol_kps[0].clone(),
        },
    ];
    let commit = alice.commit(&roster(&host, add, vec![])).unwrap().unwrap();
    let epoch = host_commit(&mut host, &commit);
    alice.committed(CH, epoch);
    assert_eq!(alice.epoch(CH), Some(1));
    let tree = host.tree().unwrap();
    let welcome = commit.welcome.unwrap();
    bob.join(&welcome.0, &tree).unwrap();
    carol.join(&welcome.0, &tree).unwrap();
    assert_eq!(bob.members(CH).len(), 3);

    // Sealed by Alice, opened by Bob and Carol, with the author from the MLS sender.
    let sealed = alice.seal(CH, &SealedBody::text("hi")).unwrap();
    let (author, body) = bob.open(CH, &sealed.0).unwrap();
    assert_eq!((author, body.content.as_str()), (id(1), "hi"));
    assert_eq!(carol.open(CH, &sealed.0).unwrap().1.content, "hi");
    // A message opens once: its key is gone afterwards (forward secrecy).
    assert!(bob.open(CH, &sealed.0).is_err());

    // The state survives a save and a load.
    let bob = Groups::load(id(2), bob_key, bob.to_bytes().as_deref());
    assert_eq!(bob.epoch(CH), Some(1));

    // Bob removes Carol; Alice applies the commit; Carol, applying it, leaves.
    let removal = bob
        .commit(&roster(&host, vec![], vec![id(3)]))
        .unwrap()
        .unwrap();
    let epoch = host_commit(&mut host, &removal);
    bob.committed(CH, epoch);
    let applied = alice.apply(CH, epoch, id(2), &removal.commit.0).unwrap();
    assert_eq!(applied.removed, vec![id(3)]);
    let gone = carol.apply(CH, epoch, id(2), &removal.commit.0).unwrap();
    assert!(gone.left);
    assert!(!carol.has(CH));
    // Bob's own commit, seen again on the channel stream, changes nothing.
    assert_eq!(
        bob.apply(CH, epoch, id(2), &removal.commit.0)
            .unwrap()
            .removed,
        vec![]
    );

    let after = alice.seal(CH, &SealedBody::text("after")).unwrap();
    assert_eq!(bob.open(CH, &after.0).unwrap().1.content, "after");
    assert_eq!(carol.open(CH, &after.0).unwrap_err(), E2eeError::NotForUs);
}

#[test]
fn a_roster_from_another_epoch_or_naming_the_wrong_member_is_not_committed() {
    let alice = member(1);
    let bob = member(2);
    let create = alice.create(CH).unwrap();
    let host = HostGroup::create(CH, &create.group_info.0, &create.tree.0).unwrap();
    let (kps, _) = bob.key_packages(1, false).unwrap();
    let mut r = roster(
        &host,
        vec![Due {
            member_id: id(2),
            key_package: kps[0].clone(),
        }],
        vec![],
    );
    r.epoch = 5;
    assert!(alice.commit(&r).unwrap().is_none());
    r.epoch = 0;
    r.add[0].member_id = id(9);
    assert!(alice.commit(&r).is_err());
}
