//! Refuses edits that a lock, an unreadable admin file or a read-only shared fallback forbids.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Snapshot, refused};
use crate::error::Result;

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
