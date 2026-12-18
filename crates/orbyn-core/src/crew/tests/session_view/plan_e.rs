//! Plan E read-model integration: latest valid `skill.inventory` on the selected thread and the
//! bounded `SessionContext.attempts` history with its completeness marker.

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

use super::super::replay::{arc, lighthouse};
use super::super::support::harness::{Turn, World};

fn append(w: &World, thread: &str, name: &str, value: Value) {
    w.core
        .store
        .append_thread_event(
            thread,
            &AgUiEvent::Custom {
                name: name.into(),
                value,
            },
        )
        .unwrap();
}

fn skill_change(added: &[&str], removed: &[&str], changed: &[&str], complete: bool) -> Value {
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

fn injection(attempt: &str, engine: &str, brief: &str, inventory: &str, added: usize) -> Value {
    json!({
        "schema": 1,
        "attempt": attempt,
        "engine": engine,
        "sources": [
            { "kind": "instruction", "name": "AGENTS.md", "origin": "repo", "version": "agents", "bytes": 10, "evidence": "included_by_orbyn" },
            { "kind": "brief", "name": "attempt_brief", "origin": "person", "version": brief, "bytes": 10, "evidence": "included_by_orbyn" },
            { "kind": "skills", "name": "selected_skills", "origin": "skills_inventory", "version": inventory, "count": 2, "evidence": "selected" }
        ],
        "instructions": {
            "state": "complete",
            "complete": true,
            "added": (0..added).map(|n| format!("added-{n}")).collect::<Vec<_>>(),
            "changed": ["changed-0"],
            "removed": [],
            "omitted": ["docs/skip.md"]
        },
        "context_sent": true,
        "after_compaction": false,
        "restore": { "required_restored": ["instructions", "worker_plan"] }
    })
}

#[tokio::test]
async fn skill_inventory_surfaces_the_latest_valid_change_on_the_selected_thread() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let fresh = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert!(
        fresh.skill_inventory.is_none(),
        "no event means no read model"
    );

    append(
        &w,
        &w.lead,
        "skill.inventory",
        skill_change(
            &["library:new-skill"],
            &["device:old-skill"],
            &["library:orbyn-workflow"],
            true,
        ),
    );
    // A malformed latest event is ignored; the earlier valid one still reads.
    append(
        &w,
        &w.lead,
        "skill.inventory",
        json!({"added": ["library:broken"], "inventory_complete": "yes"}),
    );
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let inventory = view
        .skill_inventory
        .expect("the latest valid inventory change");
    assert!(!inventory.at.is_empty());
    assert_eq!(inventory.added, vec!["library:new-skill".to_owned()]);
    assert_eq!(inventory.removed, vec!["device:old-skill".to_owned()]);
    assert_eq!(inventory.changed, vec!["library:orbyn-workflow".to_owned()]);
    assert!(inventory.inventory_complete);
    assert_eq!(inventory.added_omitted, 0);
    assert!(inventory.note.contains("Identities only"));
    assert!(!inventory.note.contains("incomplete"));

    // A newer valid incomplete change replaces it and says the scan was incomplete.
    append(
        &w,
        &w.lead,
        "skill.inventory",
        skill_change(&[], &[], &["library:changed"], false),
    );
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let inventory = view.skill_inventory.unwrap();
    assert!(inventory.added.is_empty() && inventory.removed.is_empty());
    assert_eq!(inventory.changed, vec!["library:changed".to_owned()]);
    assert!(!inventory.inventory_complete);
    assert!(inventory.note.contains("The inventory scan was incomplete"));
}

#[tokio::test]
async fn session_context_attempts_are_bounded_oldest_first_with_counts_and_history_complete() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    for index in 0..6 {
        append(
            &w,
            &w.lead,
            "context.injection",
            injection(
                &format!("run-{index}"),
                &format!("alpha-{index}"),
                &format!("brief-{index}"),
                &format!("inv-{index}"),
                index,
            ),
        );
    }
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let context = view.context.expect("the latest injection");
    assert_eq!(context.attempt_id.as_deref(), Some("run-5"));
    assert_eq!(context.engine.as_deref(), Some("alpha-5"));
    assert!(
        context.history_complete,
        "the small tail reaches the first event"
    );
    assert_eq!(
        context.attempts_omitted, 1,
        "the oldest of six is outside the five shown"
    );
    let ids: Vec<&str> = context
        .attempts
        .iter()
        .map(|attempt| attempt.attempt_id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, vec!["run-1", "run-2", "run-3", "run-4", "run-5"]);
    let oldest = &context.attempts[0];
    assert_eq!(oldest.engine.as_deref(), Some("alpha-1"));
    assert_eq!(oldest.added_count, 1);
    assert_eq!(oldest.changed_count, 1);
    assert_eq!(oldest.removed_count, 0);
    assert_eq!(oldest.source_count, 3);
    assert_eq!(oldest.brief_digest.as_deref(), Some("brief-1"));
    assert_eq!(oldest.inventory_digest.as_deref(), Some("inv-1"));
    assert_eq!(oldest.omitted, vec!["docs/skip.md".to_owned()]);
    assert_eq!(
        oldest.required_restored,
        vec!["instructions".to_owned(), "worker_plan".to_owned()]
    );
    let newest = context.attempts.last().unwrap();
    assert_eq!(newest.attempt_id.as_deref(), Some("run-5"));
    assert_eq!(newest.brief_digest.as_deref(), Some("brief-5"));
    assert_eq!(newest.added_count, 5);
}
