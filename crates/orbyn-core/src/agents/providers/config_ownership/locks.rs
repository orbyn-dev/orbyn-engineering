//! Refuses edits that a lock, an unreadable admin file or a read-only shared fallback forbids.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Snapshot, refused};
use crate::error::{CoreError, Result};

/// Refuses an edit to a managed Codex permission key whose existing value is structured (for
/// example a granular approval policy): Orbyn preserves that value but cannot rewrite it safely.
pub(super) fn check_structured(
    snapshot: &Snapshot,
    edits: &BTreeMap<String, Option<String>>,
) -> Result<()> {
    if let Some(key) = edits
        .keys()
        .find(|key| snapshot.structured.contains_key(*key))
    {
        return Err(refused(
            409,
            "config_structured_value",
            format!(
                "The Codex profile sets `{key}` to a structured value Orbyn cannot edit. Edit it in the provider's own configuration."
            ),
            json!({ "key": key }),
        ));
    }
    Ok(())
}

pub(super) fn check_locks(
    snapshot: &Snapshot,
    edits: &BTreeMap<String, Option<String>>,
) -> Result<()> {
    if edits.is_empty() {
        return Ok(());
    }
    if snapshot.locks_unknown {
        let source = snapshot
            .lock_source
            .as_deref()
            .unwrap_or("Admin policy settings");
        let mut message = snapshot.read_only_reason.clone().unwrap_or_else(|| {
            format!(
                "{source} exist but could not be read, so Orbyn cannot tell whether they lock these values."
            )
        });
        if !message.ends_with('.') {
            message.push('.');
        }
        message.push_str(" Nothing was changed.");
        return Err(refused(409, "config_locks_unknown", message, Value::Null));
    }
    if let Some(reason) = &snapshot.read_only_reason {
        let mut message = reason.clone();
        if !message.ends_with('.') {
            message.push('.');
        }
        message.push_str(" Nothing was changed.");
        return Err(refused(409, "config_read_only", message, Value::Null));
    }
    if let Some(key) = edits.keys().find(|key| snapshot.locks.contains_key(*key)) {
        let source = snapshot
            .lock_source
            .as_deref()
            .unwrap_or("A managed policy");
        return Err(refused(
            409,
            "config_locked",
            format!("{source} lock `{key}`. Orbyn cannot change it here."),
            json!({ "key": key, "locked_by": source }),
        ));
    }
    Ok(())
}

/// Refuses any MCP edit when locks are unknown, the profile is a read-only fallback, or a
/// readable local admin layer owns MCP policy (admins own MCP/permission policy).
pub(super) fn check_mcp(snapshot: &Snapshot) -> Result<()> {
    let probe = BTreeMap::from([("mcp_servers".to_owned(), None)]);
    check_locks(snapshot, &probe)?;
    if snapshot.mcp_locked {
        let source = snapshot
            .lock_source
            .as_deref()
            .unwrap_or("Codex admin requirements");
        return Err(refused(
            409,
            "config_locked",
            format!("{source} lock `mcp_servers`. Orbyn cannot change it here."),
            json!({ "key": "mcp_servers", "locked_by": source }),
        ));
    }
    Ok(())
}

/// An existing `mcp_servers` shape Orbyn cannot edit safely is preserved untouched and refused.
pub(super) fn mcp_structured() -> CoreError {
    refused(
        409,
        "config_mcp_structured",
        "The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration."
            .to_owned(),
        json!({ "key": "mcp_servers" }),
    )
}
