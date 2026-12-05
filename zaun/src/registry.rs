//! Bot registries for apps: a signed catalog, a history file and a `.zbot` package, checked as
//! the registry's own browser verifier (`zaun-registry-wasm`) checks them.
//!
//! An app pins one key per registry it trusts. [`verify_catalog`] picks the pinned key whose
//! id the catalog names (a hint only; the signature decides) and gives the registry's report,
//! plus the verified catalog itself so the app reads package URLs, digests and permissions
//! from what was verified. Failures are reports, never panics or errors.

use serde::{Deserialize, Serialize};
use zaun_registry::keys::public_key_from_b64;
use zaun_registry::spec::limits::CATALOG_BYTES_MAX;
use zaun_registry::spec::{Catalog, History, RegistryKey, read};
use zaun_registry::{Diagnostic, ErrorCode};

pub use zaun_registry_wasm::{
    CatalogReport, ErrorReport, HistoryReport, Identity, Inspection, SeenInput,
};

/// [`verify_catalog`]'s answer: the registry's report and, when `ok`, the verified catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogCheck {
    /// The registry's report: `ok`, `installable`, `registry_id`, `seen`, `errors`, …
    #[serde(flatten)]
    pub report: CatalogReport,
    /// The verified catalog, present only when `ok`.
    pub catalog: Option<Catalog>,
}

/// [`verify_history`]'s answer: the registry's report and, when `ok`, the verified history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryCheck {
    /// The registry's report: `ok`, `versions`, `errors`.
    #[serde(flatten)]
    pub report: HistoryReport,
    /// The verified history file, present only when `ok`.
    pub history: Option<History>,
}

/// [`key_id`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyIdReport {
    /// Whether the text is a public key.
    pub ok: bool,
    /// The key's id (a registry id for a registry key), base64url.
    pub id: Option<String>,
    /// Why it is not a key.
    pub errors: Vec<ErrorReport>,
}

/// Verifies `catalog.json` bytes and the text of `catalog.json.sig` against the key of
/// `pinned` (base64url public keys) that the catalog names, at Unix time `now` (seconds),
/// after `seen` (the `seen` an earlier success returned for that registry, as JSON).
#[must_use]
pub fn verify_catalog(
    bytes: &[u8],
    sig: &str,
    pinned: &[String],
    now: u64,
    seen: Option<&str>,
) -> CatalogCheck {
    let seen = match SeenInput::parse(seen) {
        Ok(s) => s,
        Err(d) => return CatalogCheck::failed(d),
    };
    let key = match pick(bytes, pinned) {
        Ok(k) => k,
        Err(d) => return CatalogCheck::failed(d),
    };
    let report = zaun_registry_wasm::verify(bytes, sig, key, now, seen.as_ref());
    let catalog = report
        .ok
        .then(|| read::<Catalog>("catalog.json", bytes).ok())
        .flatten();
    CatalogCheck { report, catalog }
}

/// Verifies the catalog as [`verify_catalog`] does (no stored serial), then
/// `history/<app_id>.json` against the hash the verified catalog lists for it.
#[must_use]
pub fn verify_history(
    catalog: &[u8],
    sig: &str,
    pinned: &[String],
    now: u64,
    app_id: &str,
    bytes: &[u8],
) -> HistoryCheck {
    let report = match pick(catalog, pinned) {
        Ok(key) => zaun_registry_wasm::history(catalog, sig, key, now, app_id, bytes),
        Err(d) => return HistoryCheck::failed(d),
    };
    let file = format!("history/{app_id}.json");
    let history = report
        .ok
        .then(|| read::<History>(&file, bytes).ok())
        .flatten();
    HistoryCheck { report, history }
}

/// What a `.zbot` file says, whether its signature verifies and whether it passes the
/// registry's package checks.
#[must_use]
pub fn inspect_package(bytes: &[u8]) -> Inspection {
    zaun_registry_wasm::inspect(bytes)
}

/// The id of a base64url public key: what a bot card's `source.registry_id` is compared with.
#[must_use]
pub fn key_id(key: &str) -> KeyIdReport {
    match public_key_from_b64(key) {
        Ok(k) => KeyIdReport {
            ok: true,
            id: Some(RegistryKey(k).id().to_string()),
            errors: Vec::new(),
        },
        Err(d) => KeyIdReport {
            ok: false,
            id: None,
            errors: vec![d.into()],
        },
    }
}

impl CatalogCheck {
    /// The answer of one failure.
    #[must_use]
    pub fn failed(d: Diagnostic) -> Self {
        Self {
            report: CatalogReport::failed(d),
            catalog: None,
        }
    }
}

impl HistoryCheck {
    /// The answer of one failure.
    #[must_use]
    pub fn failed(d: Diagnostic) -> Self {
        Self {
            report: HistoryReport {
                ok: false,
                versions: Vec::new(),
                errors: vec![d.into()],
            },
            history: None,
        }
    }
}

/// The catalog's own claim of its registry id, read only to choose a key.
#[derive(Deserialize)]
struct Claim {
    registry: ClaimedRegistry,
}

#[derive(Deserialize)]
struct ClaimedRegistry {
    id: String,
}

/// The pinned key to verify with: the one whose id the catalog names. With one key pinned,
/// that key, so its report says exactly what failed. A catalog that cannot be read is left to
/// the first key's checks to report.
fn pick<'a>(bytes: &[u8], pinned: &'a [String]) -> Result<&'a str, Diagnostic> {
    let mut ids = Vec::with_capacity(pinned.len());
    for (i, key) in pinned.iter().enumerate() {
        let k = public_key_from_b64(key).map_err(|d| {
            Diagnostic::error(d.code, format!("pinned key {i}: {}", d.message))
                .with_hint("Pin the `key` from the registry's registry.toml.")
        })?;
        ids.push((RegistryKey(k).id().to_string(), key.as_str()));
    }
    let Some(&(_, first)) = ids.first() else {
        return Err(
            Diagnostic::error(ErrorCode::CatalogRegistry, "no registry key is pinned")
                .with_hint("Pin the `key` from the registry's registry.toml."),
        );
    };
    let claim = (bytes.len() <= CATALOG_BYTES_MAX)
        .then(|| serde_json::from_slice::<Claim>(bytes).ok())
        .flatten();
    let Some(claim) = claim else { return Ok(first) };
    if let Some(&(_, key)) = ids.iter().find(|(id, _)| *id == claim.registry.id) {
        return Ok(key);
    }
    if ids.len() == 1 {
        return Ok(first);
    }
    let message = format!(
        "the catalog names registry {}, which none of the pinned keys is",
        claim.registry.id
    );
    Err(Diagnostic::error(ErrorCode::CatalogRegistry, message)
        .with_hint("Pin that registry's key, from its registry.toml, after checking its id."))
}
