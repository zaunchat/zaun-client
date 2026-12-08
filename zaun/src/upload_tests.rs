//! Upload bodies: relay-only by default, kept on request, hints checked before anything goes up.

use super::*;
use zaun_community_protocol::ids::AttachmentId;

fn file(description: &str) -> SenderFile {
    SenderFile {
        description: description.to_owned(),
        expires_at: Some(5_000),
    }
}

#[test]
fn an_upload_is_relay_only_unless_kept() {
    let body = declared("cat.png", (4, [1; 32]), "image/png", &UploadOptions::new()).unwrap();
    assert!(!body.keep && body.file.is_none());
    let relay = described(body, file("party: sender\n")).unwrap();
    let json = serde_json::to_value(&relay).unwrap();
    assert!(json.get("keep").is_none(), "false is left out");
    assert_eq!(json["file"]["description"], "party: sender\n");
    assert_eq!(json["file"]["expires_at"], 5_000);
    assert!(relay.validate().is_ok());

    let kept = declared(
        "cat.png",
        (4, [1; 32]),
        "image/png",
        &UploadOptions::new().keep(true),
    )
    .unwrap();
    let json = serde_json::to_value(&kept).unwrap();
    assert_eq!(json["keep"], true);
    assert!(json.get("file").is_none());
    assert!(kept.validate().is_ok());
}

#[test]
fn media_hints_travel_flattened_and_bad_ones_stop_the_upload_first() {
    let options = UploadOptions::new()
        .size(640, 480)
        .duration_ms(1_500)
        .preview(vec![7; 24]);
    let body = declared("a.mp4", (9, [2; 32]), "video/mp4", &options).unwrap();
    let json = serde_json::to_value(described(body, file("d")).unwrap()).unwrap();
    assert_eq!(
        (json["width"].as_u64(), json["height"].as_u64()),
        (Some(640), Some(480))
    );
    assert_eq!(json["duration_ms"], 1_500);
    assert_eq!(
        json["preview"],
        zaun_community_protocol::b64::encode(&[7; 24])
    );

    let wide = UploadOptions::new().size(16_385, 1);
    assert!(matches!(
        declared("a.png", (1, [0; 32]), "image/png", &wide),
        Err(Error::Protocol(e)) if e.contains("width")
    ));
    let big = UploadOptions::new().preview(vec![0; 65]);
    assert!(declared("a.png", (1, [0; 32]), "image/png", &big).is_err());
    assert!(declared("a.png", (1, [0; 32]), "not a type", &UploadOptions::new()).is_err());
}

#[test]
fn a_description_larger_than_the_host_takes_is_not_sent() {
    let body = declared("a.bin", (1, [0; 32]), "a/b", &UploadOptions::new()).unwrap();
    let long = "a".repeat(ATTACHMENT_DESCRIPTION_MAX + 1);
    assert!(matches!(
        described(body.clone(), file(&long)),
        Err(Error::Transfer(_))
    ));
    let fits = "a".repeat(ATTACHMENT_DESCRIPTION_MAX);
    assert!(described(body, file(&fits)).is_ok());
}

#[test]
fn simplex_seconds_become_protocol_milliseconds() {
    assert_eq!(expires_ms(Some(1_700_000_000)), Some(1_700_000_000_000));
    assert_eq!(expires_ms(None), None);
    assert_eq!(expires_ms(Some(-1)), None);
    assert_eq!(expires_ms(Some(i64::MAX)), Some(u64::MAX));
}

fn attachment(availability: Availability, expires_at: Option<u64>) -> Attachment {
    Attachment {
        attachment_id: AttachmentId::from_bytes([3; 16]),
        name: "a".into(),
        size: 1,
        mime: "a/b".into(),
        sha3_256: vec![0; 32],
        availability,
        expires_at,
        failure: None,
        media: MediaHints::default(),
    }
}

#[test]
fn a_relay_attachment_expires_at_its_time_and_a_kept_one_never() {
    let relay = attachment(Availability::Relay, Some(1_000));
    assert!(!is_expired(&relay, 999));
    assert!(is_expired(&relay, 1_000));
    assert!(is_expired(&attachment(Availability::Expired, None), 0));
    assert!(!is_expired(
        &attachment(Availability::Stored, None),
        u64::MAX
    ));
    assert!(!is_expired(
        &attachment(Availability::Relay, None),
        u64::MAX
    ));
}

#[test]
fn upload_progress_is_told_in_bytes_of_the_file_and_reaches_its_size_only_at_the_end() {
    let (total, size) = (262_144, 200_000);
    assert_eq!(sent_of(0, total, size), 0);
    assert_eq!(sent_of(total / 2, total, size), 100_000);
    assert_eq!(
        sent_of(total - 1, total, size),
        size - 1,
        "short until the end"
    );
    assert_eq!(sent_of(total, total, size), size);
    assert_eq!(sent_of(total * 2, total, size), size, "never past the file");
    assert_eq!(sent_of(5, 0, size), 0, "nothing to count against");
    let big = 1u64 << 30;
    assert_eq!(sent_of(big, big + 4096, big), big - 4096, "no overflow");
}
