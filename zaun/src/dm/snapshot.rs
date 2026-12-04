//! `sync.snapshot` channel pages may hold DM channels, whose kind the pinned protocol crate
//! cannot decode: they are taken out before the page is decoded.

use serde_json::Value;
use zaun_community_protocol::command::sync::SnapshotPage;

use super::DmChannel;

/// The page without its DM channels, and those DMs; `None` when the body is not a page.
pub(crate) fn split(raw: &str) -> Option<(SnapshotPage, Vec<DmChannel>)> {
    let mut page: Value = serde_json::from_str(raw).ok()?;
    let items = page.get_mut("items")?.as_array_mut()?;
    let mut dms = Vec::new();
    items.retain(|item| {
        if !DmChannel::is_dm_object(item) {
            return true;
        }
        if let Ok(dm) = serde_json::from_value(item.clone()) {
            dms.push(dm);
        }
        false
    });
    Some((serde_json::from_value(page).ok()?, dms))
}
