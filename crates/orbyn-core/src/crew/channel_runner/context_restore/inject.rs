//! context.injection authentication and restore metadata for applied selected context.

use serde_json::{Value, json};

use super::{EVENT, event_items, item_string};
use crate::store::Store;
use crate::util::sha256_hex;

/// Extract the exact `<crew_restored_context ...>...</crew_restored_context>` block from context.
pub(super) fn restored_block(context: &str) -> Option<&str> {
    let start = context.rfind("<crew_restored_context trust=\"data\"")?;
    let tail = &context[start..];
    let close = "</crew_restored_context>";
    let end = tail.find(close)? + close.len();
    Some(&tail[..end])
}

/// Apply the pending selection block to this run's context (before F5's plan block). Returns true
/// when this run carries a K9 selection (pending or freshly made unavailable).
/// The authenticated selected-context record in `context.injection`. Only an applied
/// `crew.context_restore` event whose `block_digest` matches the exact block in run context
/// authenticates it; a spoofed block creates no record, source rows or restore facts.
pub(crate) fn injected_context_restore(
    store: &crate::store::Store,
    worker: &str,
    context: &str,
) -> Option<Value> {
    let block = restored_block(context)?;
    let digest = sha256_hex(block.as_bytes());
    let (_, event) = store
        .latest_custom_event(Some(worker), EVENT, None)
        .ok()
        .flatten()?;
    if event.get("state").and_then(Value::as_str) != Some("applied")
        || event.get("block_digest").and_then(Value::as_str) != Some(digest.as_str())
    {
        return None;
    }
    let selected: Vec<Value> = event_items(&event)
        .into_iter()
        .filter(|item| item_string(item, "kind").as_deref() != Some("plan_snapshot"))
        .map(|item| {
            json!({
                "kind": item_string(&item, "kind"),
                "ref": item_string(&item, "ref"),
                "source_digest": item_string(&item, "source_digest"),
                "bytes": item.get("bytes").cloned().unwrap_or(json!(0)),
                "label": item_string(&item, "label"),
            })
        })
        .collect();
    if selected.is_empty() {
        return None;
    }
    Some(json!({
        "selection_id": event.get("selection_id").cloned().unwrap_or(Value::Null),
        "episode": event.get("episode").cloned().unwrap_or(Value::Null),
        "block_bytes": block.len(),
        "items": selected,
    }))
}

/// Add K9 restore facts and per-item sources to an existing `context.injection` record.
pub(crate) fn push_context_restore_sources(sources: &mut Vec<Value>, record: &Value) {
    let Some(items) = record.get("items").and_then(Value::as_array) else {
        return;
    };
    for item in items {
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("recorded_context");
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .filter(|label| !label.trim().is_empty())
            .unwrap_or(kind);
        sources.push(json!({
            "kind": "restored_item",
            "name": label,
            "origin": "orbyn",
            "version": item.get("source_digest").cloned().unwrap_or(Value::Null),
            "bytes": item.get("bytes").cloned().unwrap_or(Value::Null),
            "evidence": "included_by_orbyn",
            "included": true,
            "note": "selected recorded context; included by Orbyn, provider confirmation unknown",
        }));
    }
}

pub(crate) fn merge_restore(restore: &mut Value, record: &Value) {
    let items: Vec<Value> = record
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    json!({
                        "kind": item.get("kind").cloned().unwrap_or(Value::Null),
                        "ref": item.get("ref").cloned().unwrap_or(Value::Null),
                        "source_digest": item.get("source_digest").cloned().unwrap_or(Value::Null),
                        "bytes": item.get("bytes").cloned().unwrap_or(json!(0)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(required) = restore
        .get_mut("required_restored")
        .and_then(Value::as_array_mut)
    {
        required.push(json!("recorded_context"));
    }
    restore["selected_restored"] = json!(items);
}
