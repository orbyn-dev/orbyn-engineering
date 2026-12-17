//! Latest valid `skill.inventory` change for the selected (Chief) thread.
//!
//! The producer (`tools/skills.rs::note_inventory_change`) writes `origin:name` identities, omitted
//! counts and completeness only. This read keeps that metadata, re-caps each list at 20, redacts
//! and validates identities, and never reads or reports a skill body, description or path.

use orbyn_contracts::{AgUiEvent, SessionSkillInventory, ThreadEvent};
use serde_json::Value;

use crate::crew::{find_secret, redact};

pub(super) const EVENT: &str = "skill.inventory";
/// Identities shown per list; the rest are counted in the matching omitted field.
const MAX_IDENTITIES: usize = 20;
/// Longest identity kept; names are bounded metadata.
const MAX_IDENTITY_CHARS: usize = 160;

const NOTE_BASE: &str = "Latest recorded skill inventory change on this thread. Identities only; no skill body, description or path is included. Omitted counts mean more identities changed than are listed.";
const NOTE_INCOMPLETE: &str =
    " The inventory scan was incomplete, so an absent skill may be missing rather than removed.";

fn note(complete: bool) -> String {
    if complete {
        NOTE_BASE.to_owned()
    } else {
        format!("{NOTE_BASE}{NOTE_INCOMPLETE}")
    }
}

/// A safe `origin:name` identity: trimmed, redacted, control-free, bounded and never a secret.
fn clean_identity(raw: &str) -> Option<String> {
    let cleaned: String = redact(raw)
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_IDENTITY_CHARS)
        .collect();
    let identity = cleaned.trim();
    if identity.is_empty() || find_secret(&serde_json::json!(identity)).is_some() {
        return None;
    }
    let (origin, name) = identity.split_once(':')?;
    if origin.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    Some(identity.to_owned())
}

fn identities(value: &Value, key: &str) -> Option<Vec<String>> {
    let list = value.get(key)?.as_array()?;
    let mut identities = Vec::new();
    for item in list {
        let raw = item.as_str()?;
        if let Some(identity) = clean_identity(raw) {
            identities.push(identity);
        }
    }
    Some(identities)
}

fn omitted(value: &Value, key: &str) -> Option<u32> {
    match value.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(number) => number
            .as_u64()
            .map(|omitted| u32::try_from(omitted).unwrap_or(u32::MAX)),
    }
}

fn capped(list: Vec<String>, payload_omitted: u32) -> (Vec<String>, u32) {
    let hidden = u32::try_from(list.len().saturating_sub(MAX_IDENTITIES)).unwrap_or(u32::MAX);
    (
        list.into_iter().take(MAX_IDENTITIES).collect(),
        payload_omitted.saturating_add(hidden),
    )
}

/// The latest valid `skill.inventory` event in `events` (selected thread only). A malformed event
/// is ignored, so the previous valid one still reads; empty lists with a completeness change are
/// a valid record. Returns `None` when no valid event exists.
pub(super) fn latest_skill_inventory(events: &[ThreadEvent]) -> Option<SessionSkillInventory> {
    for row in events.iter().rev() {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != EVENT || !value.is_object() {
            continue;
        }
        let Some(added) = identities(value, "added") else {
            continue;
        };
        let Some(removed) = identities(value, "removed") else {
            continue;
        };
        let Some(changed) = identities(value, "changed") else {
            continue;
        };
        let Some(added_omitted) = omitted(value, "added_omitted") else {
            continue;
        };
        let Some(removed_omitted) = omitted(value, "removed_omitted") else {
            continue;
        };
        let Some(changed_omitted) = omitted(value, "changed_omitted") else {
            continue;
        };
        let Some(inventory_complete) = value.get("inventory_complete").and_then(Value::as_bool)
        else {
            continue;
        };
        let (added, added_omitted) = capped(added, added_omitted);
        let (removed, removed_omitted) = capped(removed, removed_omitted);
        let (changed, changed_omitted) = capped(changed, changed_omitted);
        return Some(SessionSkillInventory {
            at: row.ts.clone(),
            added,
            removed,
            changed,
            added_omitted,
            removed_omitted,
            changed_omitted,
            inventory_complete,
            note: note(inventory_complete),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::AgUiEvent;
    use serde_json::json;

    fn event(seq: i64, ts: &str, value: Value) -> ThreadEvent {
        ThreadEvent {
            seq,
            thread_id: "lead".into(),
            run_id: None,
            ts: ts.into(),
            event: AgUiEvent::Custom {
                name: EVENT.into(),
                value,
            },
        }
    }

    fn change(added: &[&str], removed: &[&str], changed: &[&str], complete: bool) -> Value {
        json!({
            "added": added,
            "removed": removed,
            "changed": changed,
            "added_omitted": 0,
            "removed_omitted": 0,
            "changed_omitted": 0,
            "inventory_complete": complete,
        })
    }

    #[test]
    fn latest_valid_change_is_metadata_only_and_notes_completeness() {
        let events = [
            event(
                1,
                "2026-12-17T08:00:00Z",
                change(&["library:old"], &[], &[], true),
            ),
            event(
                2,
                "2026-12-17T09:00:00Z",
                change(
                    &["library:new"],
                    &["device:gone"],
                    &["library:orbyn-workflow"],
                    false,
                ),
            ),
        ];
        let inventory = latest_skill_inventory(&events).expect("a valid latest change");
        assert_eq!(inventory.at, "2026-12-17T09:00:00Z");
        assert_eq!(inventory.added, vec!["library:new".to_owned()]);
        assert_eq!(inventory.removed, vec!["device:gone".to_owned()]);
        assert_eq!(inventory.changed, vec!["library:orbyn-workflow".to_owned()]);
        assert!(inventory.added_omitted == 0 && inventory.removed_omitted == 0);
        assert!(!inventory.inventory_complete);
        assert!(
            inventory
                .note
                .contains("Latest recorded skill inventory change")
        );
        assert!(inventory.note.contains("The inventory scan was incomplete"));
    }

    #[test]
    fn malformed_events_are_ignored_and_older_valid_ones_still_read() {
        let events = [
            event(
                1,
                "2026-12-17T08:00:00Z",
                change(&["library:kept"], &[], &[], true),
            ),
            event(
                2,
                "2026-12-17T09:00:00Z",
                json!({"added": ["library:bad"], "inventory_complete": "yes"}),
            ),
            event(
                3,
                "2026-12-17T09:05:00Z",
                json!({"added": "not-an-array", "removed": [], "changed": [], "inventory_complete": true}),
            ),
            event(
                4,
                "2026-12-17T09:10:00Z",
                json!({"added": [5], "removed": [], "changed": [], "inventory_complete": true}),
            ),
            event(
                5,
                "2026-12-17T09:15:00Z",
                json!({"added": [], "removed": [], "changed": [], "inventory_complete": true, "added_omitted": "2"}),
            ),
        ];
        let inventory =
            latest_skill_inventory(&events).expect("falls back to the valid earlier event");
        assert_eq!(inventory.at, "2026-12-17T08:00:00Z");
        assert_eq!(inventory.added, vec!["library:kept".to_owned()]);
        assert!(latest_skill_inventory(&[]).is_none());
        assert!(latest_skill_inventory(&events[1..]).is_none());
    }

    #[test]
    fn empty_valid_change_and_caps_and_omitted_counts_are_honest() {
        // Completeness-only change: valid, empty lists, incomplete note.
        let empty = latest_skill_inventory(&[event(
            1,
            "2026-12-17T08:00:00Z",
            change(&[], &[], &[], false),
        )])
        .expect("an empty valid change");
        assert!(empty.added.is_empty() && empty.removed.is_empty() && empty.changed.is_empty());
        assert!(!empty.inventory_complete);
        assert!(empty.note.contains("inventory scan was incomplete"));

        // Producer omitted 2, payload carried 25: show 20 and count 2 + 5 omitted.
        let many: Vec<String> = (0..25)
            .map(|index| format!("library:skill-{index}"))
            .collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut value = change(&refs, &[], &[], true);
        value["added_omitted"] = json!(2);
        let capped = latest_skill_inventory(&[event(1, "2026-12-17T08:00:00Z", value)]).unwrap();
        assert_eq!(capped.added.len(), MAX_IDENTITIES);
        assert_eq!(capped.added_omitted, 7);
        assert_eq!(capped.added[0], "library:skill-0");
        assert_eq!(capped.added[19], "library:skill-19");
        assert_eq!(capped.removed_omitted, 0);
    }

    #[test]
    fn identities_are_bounded_redacted_and_bodies_are_never_read() {
        let secret = format!("ghp_{}", "q".repeat(36));
        let long = format!("library:{}", "x".repeat(400));
        let value = json!({
            "added": [long, format!("library:{secret}"), "not-an-identity", ""],
            "removed": [],
            "changed": [],
            "added_omitted": 0,
            "removed_omitted": 0,
            "changed_omitted": 0,
            "inventory_complete": true,
            "body": "BODY_CANARY_never_copy",
            "description": "DESCRIPTION_CANARY_never_copy",
            "path": "/private/CANARY_never_copy",
        });
        let inventory = latest_skill_inventory(&[event(1, "2026-12-17T08:00:00Z", value)]).unwrap();
        assert_eq!(inventory.added.len(), 2);
        assert!(inventory.added[0].chars().count() <= MAX_IDENTITY_CHARS);
        assert!(!inventory.added[1].contains("ghp_"));
        let text = serde_json::to_string(&inventory).unwrap();
        assert!(!text.contains("BODY_CANARY"));
        assert!(!text.contains("DESCRIPTION_CANARY"));
        assert!(!text.contains("/private/"));
        assert!(!text.contains("ghp_"));
    }
}
