//! Inventory-change notice values, kept out of the skills service file.

use serde_json::{Value, json};

/// Names listed in one inventory-change notice before it is summarised by a count.
const MAX_INVENTORY_CHANGE_NAMES: usize = 50;

fn capped_names(names: Vec<String>) -> (Vec<String>, usize) {
    let omitted = names.len().saturating_sub(MAX_INVENTORY_CHANGE_NAMES);
    (
        names.into_iter().take(MAX_INVENTORY_CHANGE_NAMES).collect(),
        omitted,
    )
}

pub(super) fn inventory_change_value(
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
    complete: bool,
) -> Value {
    let (added, added_omitted) = capped_names(added);
    let (removed, removed_omitted) = capped_names(removed);
    let (changed, changed_omitted) = capped_names(changed);
    json!({
        "added": added,
        "removed": removed,
        "changed": changed,
        "added_omitted": added_omitted,
        "removed_omitted": removed_omitted,
        "changed_omitted": changed_omitted,
        "inventory_complete": complete,
    })
}
