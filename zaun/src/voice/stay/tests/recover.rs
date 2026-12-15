//! A lost `voice.keys` is asked for again and answered, within bounds; key changes within a
//! second are coalesced (specification §8.12).

use super::*;

/// `w` asks for keys, as the host relays it.
fn request(w: &Who) -> VoiceKeysRequest {
    VoiceKeysRequest {
        from: w.id,
        voice_session: w.session,
    }
}

/// The members asked for their keys.
fn requested(acts: &[Act]) -> Vec<MemberId> {
    acts.iter()
        .filter_map(|a| match a {
            Act::RequestKeys(m) => Some(*m),
            _ => None,
        })
        .collect()
}

fn sent(acts: &[Act]) -> usize {
    acts.iter().filter(|a| matches!(a, Act::Keys(_))).count()
}

#[test]
fn a_lost_voice_keys_is_recovered_through_a_request() {
    let ((a, ka), (b, kb)) = (who(1), who(2));
    // a joins with b there; its epoch for b is lost on the way.
    let (mut sa, a_acts) = join(&a, ka, &[&b], 0);
    let (mut sb, _) = join(&b, kb, &[], 0);
    sb.on_host(HostInput::Joined(participant(&a)), 0);
    sb.on_time(ACTIVATE_WITHIN_MS);
    let lost = keys_in(&a_acts).unwrap().clone();
    // b never says it has it, so it seals after the wait, and b cannot open a's frames.
    sa.on_time(ACTIVATE_WITHIN_MS);
    assert!(sa.sends_to(&b.session));
    let t0 = 5_000;
    let frame = sa.seal(b"lost").unwrap();
    assert!(sb.open(&a.session, &frame, t0).is_none());

    // b asks only after two seconds without a key, then at most once per five seconds.
    assert_eq!(sb.next_deadline(), Some(t0 + KEY_MISSING_MS));
    assert!(requested(&sb.on_time(t0 + KEY_MISSING_MS - 1)).is_empty());
    assert_eq!(requested(&sb.on_time(t0 + KEY_MISSING_MS)), vec![a.id]);
    assert!(requested(&sb.on_time(t0 + KEY_MISSING_MS + 1_000)).is_empty());
    let again = t0 + KEY_MISSING_MS + REQUEST_EVERY_MS;
    assert_eq!(sb.next_deadline(), Some(again));

    // a sends its sealing epoch again, b's entry alone, as it first sent it.
    let answer = sa.on_host(HostInput::KeysRequest(request(&b)), 7_100);
    let body = keys_in(&answer).expect("an answer");
    assert_eq!(body, &lost);
    let got = sb.on_host(deliver(body, &a, &b), 7_200);
    assert!(!warned(&got), "{got:?}");
    // Installed: nothing more is asked, even if a stays quiet.
    assert_eq!(sb.next_deadline(), None, "nothing is missing any more");
    assert!(requested(&sb.on_time(60_000)).is_empty());
    let frame = sa.seal(b"found").unwrap();
    assert_eq!(sb.open(&a.session, &frame, 60_100).unwrap().1, b"found");
    // The original, arriving late after all, is dropped without a word.
    let late = sb.on_host(deliver(&lost, &a, &b), 7_400);
    assert!(!warned(&late), "{late:?}");
}

#[test]
fn requests_are_answered_twice_per_epoch_and_only_to_a_listening_recipient() {
    let ((a, ka), (b, kb), (c, _)) = (who(1), who(2), who(3));
    let (mut sa, first) = join(&a, ka, &[&b], 0);
    let (mut sb, _) = join(&b, kb, &[&a], 0);
    let got = sb.on_host(deliver(keys_in(&first).unwrap(), &a, &b), 10);
    sa.on_host(told(&mut sb, &got, &b, &a), 20);
    let ask = |w: &Who| HostInput::KeysRequest(request(w));
    assert_eq!(sent(&sa.on_host(ask(&b), 100)), 1);
    assert_eq!(sent(&sa.on_host(ask(&b), 200)), 1);
    assert_eq!(sent(&sa.on_host(ask(&b), 300)), 0, "two answers per epoch");

    // A member that is not a peer, or one naming another's stay, gets nothing.
    assert_eq!(sent(&sa.on_host(ask(&c), 400)), 0);
    let mut forged = request(&b);
    forged.from = c.id;
    assert_eq!(sent(&sa.on_host(HostInput::KeysRequest(forged), 400)), 0);

    // c joins after the sealing epoch was made: it was not wrapped to c, so nothing is
    // resent; the next epoch is on its way to it.
    sa.on_host(HostInput::Joined(participant(&c)), 1_500);
    assert_eq!(sent(&sa.on_host(ask(&c), 1_600)), 0);

    // A deafened peer is resent nothing.
    let (_, b, mut sa, _) = keyed_pair();
    sa.on_host(updated(&b, |p| p.self_deaf = true), 50);
    assert_eq!(sent(&sa.on_host(ask(&b), 100)), 0);
}

#[test]
fn a_deaf_stay_never_asks_for_keys() {
    let ((a, ka), (b, kb)) = (who(1), who(2));
    let (mut sa, _) = join(&a, ka, &[&b], 0);
    let mut participants = vec![participant(&a), participant(&b)];
    participants[1].self_deaf = true;
    let joined = Joined {
        channel_id: CH,
        voice_session: b.session,
        participants,
        ice_servers: Vec::new(),
        ice_policy: IcePolicy::Relay,
        mesh_max: 8,
        bitrate: 64_000,
    };
    let mut sb = Stay::new(b.id, &joined, kb, false, true, false);
    sb.begin(&joined, 0);
    sa.on_time(ACTIVATE_WITHIN_MS);
    let frame = sa.seal(b"unheard").unwrap();
    assert!(sb.open(&a.session, &frame, 5_000).is_none());
    assert!(requested(&sb.on_time(60_000)).is_empty());
    assert_eq!(sb.next_deadline(), None);
}

#[test]
fn key_changes_within_a_second_go_into_one_epoch() {
    let ((a, ka), (b, kb), (c, _), (d, _)) = (who(1), who(2), who(3), who(4));
    let (mut sa, first) = join(&a, ka, &[&b], 0);
    let (mut sb, _) = join(&b, kb, &[&a], 0);
    let got = sb.on_host(deliver(keys_in(&first).unwrap(), &a, &b), 10);
    sa.on_host(told(&mut sb, &got, &b, &a), 20);

    // c and d join within the second after a's first epoch: nothing is sent until it is over,
    // and then one epoch goes to everyone.
    assert_eq!(
        sent(&sa.on_host(HostInput::Joined(participant(&c)), 300)),
        0
    );
    assert_eq!(
        sent(&sa.on_host(HostInput::Joined(participant(&d)), 600)),
        0
    );
    assert_eq!(sa.next_deadline(), Some(COALESCE_MS));
    assert_eq!(sent(&sa.on_time(COALESCE_MS - 1)), 0);
    let acts = sa.on_time(COALESCE_MS);
    assert_eq!(sent(&acts), 1);
    let to: BTreeSet<MemberId> = keys_in(&acts).unwrap().keys.iter().map(|k| k.to).collect();
    assert_eq!(to, [b.id, c.id, d.id].into_iter().collect());

    // d leaves while that epoch is pending: it went to d, so the epoch without d replaces it
    // at once, within the second.
    let left_acts = sa.on_host(left(&d), COALESCE_MS + 100);
    assert!(!sa.sends_to(&d.session));
    let to: BTreeSet<MemberId> = keys_in(&left_acts)
        .expect("forced at once")
        .keys
        .iter()
        .map(|k| k.to)
        .collect();
    assert_eq!(to, [b.id, c.id].into_iter().collect());
}

#[test]
fn a_leave_with_nothing_pending_waits_for_the_second_but_still_forces() {
    let ((a, ka), (b, kb), (c, kc)) = (who(1), who(2), who(3));
    let (mut sa, first) = join(&a, ka, &[&b, &c], 0);
    let first = keys_in(&first).unwrap().clone();
    let (mut sb, _) = join(&b, kb, &[&a, &c], 0);
    let (mut sc, _) = join(&c, kc, &[&a, &b], 0);
    for (s, w) in [(&mut sb, &b), (&mut sc, &c)] {
        let got = s.on_host(deliver(&first, &a, w), 10);
        sa.on_host(told(s, &got, w, &a), 20);
    }
    assert!(sa.sends_to(&c.session));
    // c leaves 0.5 s after the epoch went out: it hears nothing more at once, and the epoch
    // without it goes out when the second is over.
    let acts = sa.on_host(left(&c), 500);
    assert_eq!(sent(&acts), 0);
    assert!(!sa.sends_to(&c.session));
    assert_eq!(sa.next_deadline(), Some(COALESCE_MS));
    let acts = sa.on_time(COALESCE_MS);
    let next = keys_in(&acts).expect("the epoch without c");
    assert_eq!(next.keys.iter().map(|k| k.to).collect::<Vec<_>>(), [b.id]);
    let got = sb.on_host(deliver(next, &a, &b), 1_100);
    sa.on_host(told(&mut sb, &got, &b, &a), 1_200);
    let frame = sa.seal(b"to b").unwrap();
    assert_eq!(opens(&mut sb, &a, &frame).unwrap(), b"to b");
    assert!(
        opens(&mut sc, &a, &frame).is_none(),
        "the leaver opens nothing"
    );
}

#[test]
fn a_joiner_that_leaves_within_the_second_never_sees_its_epoch_seal() {
    let ((a, ka), (b, kb), (c, kc)) = (who(1), who(2), who(3));
    let (mut sa, first) = join(&a, ka, &[&b], 0);
    let (mut sb, _) = join(&b, kb, &[&a], 0);
    let got = sb.on_host(deliver(keys_in(&first).unwrap(), &a, &b), 10);
    sa.on_host(told(&mut sb, &got, &b, &a), 20);
    // c joins, installs a's next epoch, and leaves 0.3 s later, before it seals; b had it.
    let (mut sc, _) = join(&c, kc, &[&a, &b], 1_100);
    let joined = sa.on_host(HostInput::Joined(participant(&c)), 1_100);
    let next = keys_in(&joined).unwrap();
    let got = sb.on_host(deliver(next, &a, &b), 1_200);
    sa.on_host(told(&mut sb, &got, &b, &a), 1_300);
    sc.on_host(deliver(next, &a, &c), 1_200);
    let forced = sa.on_host(left(&c), 1_400);
    let forced = keys_in(&forced).expect("forced at once over the pending epoch");
    let frame = sa.seal(b"after c left").unwrap();
    assert!(
        opens(&mut sc, &a, &frame).is_none(),
        "the leaver opens nothing"
    );
    let got = sb.on_host(deliver(forced, &a, &b), 1_500);
    sa.on_host(told(&mut sb, &got, &b, &a), 1_600);
    let frame = sa.seal(b"to b").unwrap();
    assert_eq!(opens(&mut sb, &a, &frame).unwrap(), b"to b");
    assert!(opens(&mut sc, &a, &frame).is_none());
}
