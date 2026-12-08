//! Camera and screen frames: sealed under the stay's keys with their kind and clear byte,
//! opened only while the sender says it sends that video, and never held back by audio's rules
//! (specification §8.12, "Video and screen share").

use super::*;

// A VP8 key frame and a delta frame, as an encoder gives them (the tag's P bit first).
const KEY_FRAME: &[u8] = &[
    0x50, 0x42, 0x00, 0x9d, 0x01, 0x2a, 0x80, 0x02, 0x68, 0x01, 7, 7,
];
const DELTA_FRAME: &[u8] = &[0xd1, 0x09, 0x00, 5, 5, 5];

fn opened(stay: &mut Stay, from: &Who, kind: VideoKind, wire: &[u8]) -> Option<Vec<u8>> {
    stay.open_video(&from.session, kind, wire, 0)
        .map(|(_, f)| f)
}

/// a and b keyed, b's camera and screen flags on as `a` hears them.
fn sharing() -> (Who, Who, Stay, Stay) {
    let (a, b, mut sa, mut sb) = keyed_pair();
    sa.on_host(
        updated(&b, |p| {
            p.self_video = true;
            p.self_stream = true;
        }),
        30,
    );
    sb.set_video(VideoKind::Camera, true);
    sb.set_video(VideoKind::Screen, true);
    (a, b, sa, sb)
}

#[test]
fn a_video_frame_opens_whole_with_only_its_key_frame_bit_in_the_clear() {
    let (_, b, mut sa, mut sb) = sharing();
    let wire = sb.seal_video(VideoKind::Camera, KEY_FRAME).unwrap();
    assert_eq!(wire[0], 0x00, "key frame");
    // Nothing of the VP8 header past the first bit: not its start code, not its dimensions.
    assert!(!wire.windows(3).any(|w| w == [0x9d, 0x01, 0x2a]));
    assert_eq!(
        opened(&mut sa, &b, VideoKind::Camera, &wire).unwrap(),
        KEY_FRAME
    );
    let wire = sb.seal_video(VideoKind::Screen, DELTA_FRAME).unwrap();
    assert_eq!(wire[0], 0x01, "delta frame");
    assert_eq!(
        opened(&mut sa, &b, VideoKind::Screen, &wire).unwrap(),
        DELTA_FRAME
    );
    assert_eq!(
        sb.seal_video(VideoKind::Camera, &[]),
        None,
        "empty frames are not sent"
    );
}

#[test]
fn a_frame_opens_only_as_the_kind_it_was_sealed_as_and_with_its_own_clear_byte() {
    let (_, b, mut sa, mut sb) = sharing();
    let camera = sb.seal_video(VideoKind::Camera, KEY_FRAME).unwrap();
    assert!(opened(&mut sa, &b, VideoKind::Screen, &camera).is_none());
    // Sealed as audio it is not video, and video is not audio.
    let audio = sb.seal(DELTA_FRAME).unwrap();
    assert!(
        opened(
            &mut sa,
            &b,
            VideoKind::Camera,
            &[&[1u8][..], &audio].concat()
        )
        .is_none()
    );
    let video = sb.seal_video(VideoKind::Camera, DELTA_FRAME).unwrap();
    assert!(sa.open(&b.session, &video[1..], 0).is_none());
    // A relay that flips the clear byte (a delta frame passed off as a key frame) is caught.
    let mut flipped = sb.seal_video(VideoKind::Camera, DELTA_FRAME).unwrap();
    flipped[0] = 0x00;
    assert!(opened(&mut sa, &b, VideoKind::Camera, &flipped).is_none());
    // An unsealed VP8 frame is not taken.
    assert!(opened(&mut sa, &b, VideoKind::Camera, DELTA_FRAME).is_none());
}

#[test]
fn video_is_sealed_only_while_its_own_flag_is_on_and_mute_does_not_stop_it() {
    let (_, b, mut sa, mut sb) = sharing();
    sb.set_self(Some(true), None);
    assert!(sb.seal(b"audio").is_none(), "muted");
    let wire = sb
        .seal_video(VideoKind::Camera, KEY_FRAME)
        .expect("video while muted");
    assert_eq!(
        opened(&mut sa, &b, VideoKind::Camera, &wire).unwrap(),
        KEY_FRAME
    );
    sb.set_video(VideoKind::Camera, false);
    assert!(sb.seal_video(VideoKind::Camera, KEY_FRAME).is_none());
    assert!(sb.seal_video(VideoKind::Screen, KEY_FRAME).is_some());
}

#[test]
fn a_peers_video_opens_only_while_its_flag_is_on_whatever_its_audio_may_do() {
    let (a, b, mut sa, mut sb) = sharing();
    // Server-muted or without SPEAK: its audio is not played, its video still shows.
    sa.on_host(
        updated(&b, |p| {
            p.self_video = true;
            p.server_mute = true;
            p.can_speak = false;
        }),
        40,
    );
    assert!(!sa.plays(&b.session));
    let wire = sb.seal_video(VideoKind::Camera, KEY_FRAME).unwrap();
    assert!(opened(&mut sa, &b, VideoKind::Camera, &wire).is_some());
    // Its screen flag went off with that update: the frames are dropped unopened, and the
    // screen share is said to have ended once.
    let screen = sb.seal_video(VideoKind::Screen, KEY_FRAME).unwrap();
    assert!(opened(&mut sa, &b, VideoKind::Screen, &screen).is_none());
    let acts = sa.on_host(updated(&b, |_| {}), 50);
    let ended: Vec<VideoKind> = acts
        .iter()
        .filter_map(|x| match x {
            Act::VideoEnded { member, kind, .. } if *member == b.id => Some(*kind),
            _ => None,
        })
        .collect();
    assert_eq!(ended, vec![VideoKind::Camera]);
    assert!(opened(&mut sa, &b, VideoKind::Camera, &wire).is_none());
    let _ = a;
}

#[test]
fn the_host_clearing_this_members_flag_stops_its_video_and_its_own_word_sets_it() {
    let (a, _, mut sa, _) = keyed_pair();
    let acts = sa.on_host(updated(&a, |p| p.self_video = true), 30);
    assert!(!acts.iter().any(|x| matches!(x, Act::StopVideo(_))));
    assert!(sa.video_on(VideoKind::Camera) && !sa.video_on(VideoKind::Screen));
    // Lost STREAM: the host turns the flag off and says so.
    let acts = sa.on_host(updated(&a, |_| {}), 40);
    assert!(
        acts.iter()
            .any(|x| matches!(x, Act::StopVideo(VideoKind::Camera)))
    );
    assert!(sa.seal_video(VideoKind::Camera, KEY_FRAME).is_none());
}

#[test]
fn a_deafened_stay_opens_no_video_and_a_missing_video_key_is_asked_for() {
    let (_, b, mut sa, mut sb) = sharing();
    let wire = sb.seal_video(VideoKind::Camera, KEY_FRAME).unwrap();
    sa.set_self(None, Some(true));
    assert!(!sa.shows(&b.session, VideoKind::Camera));
    assert!(opened(&mut sa, &b, VideoKind::Camera, &wire).is_none());
    sa.set_self(None, Some(false));
    // b's next epoch never reached a: its video frames do not open, and a asks b for keys
    // once they have not for a while, as for audio (here b is also server-muted, so audio
    // alone would never have asked).
    sa.on_host(
        updated(&b, |p| {
            p.self_video = true;
            p.self_stream = true;
            p.server_mute = true;
        }),
        50,
    );
    let (_, body) = sb.keys.rekey(100).unwrap();
    assert!(body.is_some());
    assert!(sb.keys.activate());
    let unknown = sb.seal_video(VideoKind::Camera, DELTA_FRAME).unwrap();
    assert!(
        sa.open_video(&b.session, VideoKind::Camera, &unknown, 1_000)
            .is_none()
    );
    let acts = sa.on_time(1_000 + KEY_MISSING_MS);
    assert!(
        acts.iter()
            .any(|x| matches!(x, Act::RequestKeys(m) if *m == b.id))
    );
}
