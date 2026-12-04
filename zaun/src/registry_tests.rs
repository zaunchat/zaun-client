//! Registry checks for apps: the pinned key is chosen by the catalog's claim and the
//! signature decides; history and packages are checked as the registry's verifier does.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::Value;
use zaun_community_protocol::b64;
use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::signed::{BotPackage, write_unsigned_package};
use zaun_registry::keys::{KeyKind, PublicKeyFile, SecretKeyFile};
use zaun_registry::signing::{sign_catalog, sign_package};

use crate::registry::{inspect_package, key_id, verify_catalog, verify_history};

const DAY: u64 = 86_400;
const NOW: u64 = 100 * DAY;
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry");

fn registry() -> (SecretKeyFile, String) {
    let (secret, public) = SecretKeyFile::generate(KeyKind::Registry).unwrap();
    (secret, b64::encode(public.key.as_bytes()))
}

fn catalog(id: &str, serial: u64) -> Vec<u8> {
    format!(
        r#"{{"spec":1,"registry":{{"id":"{id}","name":"R","profile":"community",
        "catalog_url":"https://r.example/catalog.json","artifact_hosts":["github.com"],
        "redirect_hosts":["objects.githubusercontent.com"]}},
        "serial":{serial},"issued_at":{NOW},"expires":{e},"bots":[],"publishers":[],
        "advisories":[],"collections":[],"revoked_keys":[]}}"#,
        e = NOW + 30 * DAY
    )
    .into_bytes()
}

fn codes(v: &impl serde::Serialize) -> Vec<String> {
    let v = serde_json::to_value(v).unwrap();
    let errors = v["errors"].as_array().unwrap();
    errors
        .iter()
        .map(|e| e["code"].as_str().unwrap().to_owned())
        .collect()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURES}/{name}")).unwrap()
}

fn dev_key(name: &str) -> String {
    let text = String::from_utf8(fixture(name)).unwrap();
    b64::encode(PublicKeyFile::from_text(&text).unwrap().key.as_bytes())
}

#[test]
fn catalog_verifies_under_the_pinned_key_it_names_among_several() {
    let (a, a_key) = registry();
    let (b, b_key) = registry();
    let bytes = catalog(&b.id().to_string(), NOW);
    let sig = sign_catalog(&b, &bytes).unwrap();
    let check = verify_catalog(&bytes, &sig, &[a_key, b_key], NOW, None);
    assert!(check.report.ok && check.report.installable, "{check:?}");
    assert_eq!(check.report.registry_id, Some(b.id().to_string()));
    assert_ne!(check.report.registry_id, Some(a.id().to_string()));
    // The report's fields sit at the top level, next to the verified catalog.
    let v = serde_json::to_value(&check).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["catalog"]["serial"], NOW);
    assert_eq!(v["seen"]["serial"], NOW);
}

#[test]
fn catalog_of_a_registry_not_pinned_is_refused_without_a_catalog() {
    let (a, a_key) = registry();
    let (_, b_key) = registry();
    let (c, _) = registry();
    let bytes = catalog(&c.id().to_string(), NOW);
    let sig = sign_catalog(&c, &bytes).unwrap();
    let check = verify_catalog(&bytes, &sig, &[a_key.clone(), b_key], NOW, None);
    assert_eq!(codes(&check), ["E-CATALOG-REGISTRY"]);
    assert!(!check.report.ok && check.catalog.is_none());
    // One pinned key: its own check says what failed.
    let check = verify_catalog(&bytes, &sig, std::slice::from_ref(&a_key), NOW, None);
    assert_eq!(codes(&check), ["E-CATALOG-SIGNATURE"]);
    // A catalog that claims the pinned registry but is signed by another key.
    let forged = catalog(&a.id().to_string(), NOW);
    let sig = sign_catalog(&c, &forged).unwrap();
    let check = verify_catalog(&forged, &sig, &[a_key], NOW, None);
    assert_eq!(codes(&check), ["E-CATALOG-SIGNATURE"]);
}

#[test]
fn catalog_rollback_expiry_and_bad_inputs_are_reports() {
    let (r, key) = registry();
    let keys = [key];
    let new = catalog(&r.id().to_string(), NOW + 2);
    let new_sig = sign_catalog(&r, &new).unwrap();
    let seen = serde_json::to_string(&verify_catalog(&new, &new_sig, &keys, NOW, None).report.seen)
        .unwrap();
    let old = catalog(&r.id().to_string(), NOW + 1);
    let old_sig = sign_catalog(&r, &old).unwrap();
    let check = verify_catalog(&old, &old_sig, &keys, NOW, Some(&seen));
    assert_eq!(codes(&check), ["E-CATALOG-SERIAL"]);
    assert_eq!(
        codes(&verify_catalog(&new, &new_sig, &keys, NOW, Some("{"))),
        ["E-CATALOG-SERIAL"]
    );

    // Expired: authentic, shown with its advisories, never installed from.
    let late = verify_catalog(&new, &new_sig, &keys, NOW + 31 * DAY, None);
    assert!(late.report.ok && late.report.expired && !late.report.installable);
    assert!(late.catalog.is_some());
    assert_eq!(codes(&late), ["E-CATALOG-EXPIRED"]);

    assert_eq!(
        codes(&verify_catalog(&new, &new_sig, &["nope".into()], NOW, None)),
        ["E-KEY-FILE"]
    );
    assert_eq!(
        codes(&verify_catalog(&new, &new_sig, &[], NOW, None)),
        ["E-CATALOG-REGISTRY"]
    );
    let tampered = [&new[..new.len() - 1], b" }"].concat();
    let check = verify_catalog(&tampered, &new_sig, &keys, NOW, None);
    assert_eq!(codes(&check), ["E-CATALOG-SIGNATURE"]);
    assert_eq!(
        codes(&verify_catalog(b"\xff", "", &keys, NOW, None)),
        ["E-CATALOG-SIGNATURE"]
    );
}

#[test]
fn history_is_trusted_only_through_the_verified_catalog() {
    let (cat, sig) = (fixture("catalog.json"), fixture("catalog.json.sig"));
    let sig = String::from_utf8(sig).unwrap();
    let issued: Value = serde_json::from_slice(&cat).unwrap();
    let now = issued["issued_at"].as_u64().unwrap() + 60;
    let keys = [
        dev_key("dev-community-registry.pub"),
        dev_key("dev-official-registry.pub"),
    ];
    let app = "org.zaun.examples.music";
    let history = fixture(&format!("history/{app}.json"));
    let check = verify_history(&cat, &sig, &keys, now, app, &history);
    assert!(check.report.ok, "{check:?}");
    assert_eq!(check.report.versions, ["0.1.0"]);
    let release = &check.history.unwrap().releases[0];
    assert_eq!(release.version.to_string(), "0.1.0");

    let mut changed = history.clone();
    changed[10] ^= 1;
    let check = verify_history(&cat, &sig, &keys, now, app, &changed);
    assert_eq!(codes(&check), ["E-HISTORY-HASH"]);
    assert!(check.history.is_none());
    let check = verify_history(&cat, &sig, &keys, now, "org.example.other", &history);
    assert_eq!(codes(&check), ["E-CATALOG-INVALID"]);
    let check = verify_history(&cat, &sig, &keys[..1], now, app, &history);
    assert_eq!(codes(&check), ["E-CATALOG-SIGNATURE"]);
}

#[test]
fn package_inspection_shows_claims_only_once_signed() {
    let manifest = br#"{"app_id":"io.github.alice.ping","version":"1.2.0","name":"Ping"}"#;
    let component = b"\0asm\x0d\0\x01\0".to_vec();
    let header = BotPackage {
        app_id: "io.github.alice.ping".into(),
        version: "1.2.0".into(),
        publisher_key: None,
        world: "zaun:bot/bot@0.2.0".into(),
        manifest_sha3: content_hash(manifest),
        component_sha3: content_hash(&component),
        created_at: 1,
    };
    let unsigned = write_unsigned_package(&header, manifest, &component).unwrap();
    let (publisher, _) = SecretKeyFile::generate(KeyKind::Publisher).unwrap();
    let signed = sign_package(&unsigned, &publisher, 7).unwrap();
    let v = serde_json::to_value(inspect_package(&signed.bytes)).unwrap();
    assert_eq!(
        (v["signed_ok"].clone(), v["valid"].clone()),
        (true.into(), true.into()),
        "{v}"
    );
    assert_eq!(v["app_id"], "io.github.alice.ping");
    assert_eq!(v["sha3"], signed.sha3.to_string());

    let v = serde_json::to_value(inspect_package(&unsigned)).unwrap();
    assert_eq!(
        (v["signed_ok"].clone(), v["app_id"].clone()),
        (false.into(), Value::Null)
    );
    assert_eq!(v["claimed"]["app_id"], "io.github.alice.ping");
    assert_eq!(codes(&inspect_package(b"not a package")), ["E-PACKAGE"]);
}

#[test]
fn key_id_is_the_registry_id_a_bot_card_names() {
    let (r, key) = registry();
    assert_eq!(key_id(&key).id, Some(r.id().to_string()));
    let dev = String::from_utf8(fixture("dev-official-registry.pub")).unwrap();
    let file = PublicKeyFile::from_text(&dev).unwrap();
    let report = key_id(&dev_key("dev-official-registry.pub"));
    assert_eq!(report.id, Some(file.id.to_string()));
    assert_eq!(codes(&key_id("nope")), ["E-KEY-FILE"]);
}
