//! Editing and removing a queued bot item: only items still waiting in the FIFO queue are
//! touched; active, paused and other-session work is never changed, and the persisted queue row
//! follows every edit or removal.

use std::sync::Arc;

use orbyn_contracts::BotSessionState;
use orbyn_store::Store;
use orbyn_util::error::CoreError;

use super::super::BotDrainScheduler;
use super::item;

fn busy(error: CoreError) -> bool {
    matches!(error, CoreError::CrewTaskBusy(_))
}

#[test]
fn edit_and_remove_only_touch_items_still_waiting_in_the_queue() {
    let sched = BotDrainScheduler::new();
    for task in ["t-1", "t-2"] {
        sched
            .enqueue(item(task, "th-1", "proj-1", "builder", true, vec![], None))
            .unwrap();
    }
    sched
        .enqueue(item(
            "r-1",
            "th-1",
            "proj-1",
            "reviewer",
            false,
            vec![],
            None,
        ))
        .unwrap();
    sched
        .enqueue(item("o-1", "th-2", "proj-1", "builder", true, vec![], None))
        .unwrap();

    assert_eq!(
        sched
            .peek_queued_item("th-1", "builder", "t-1")
            .unwrap()
            .prompt,
        "do t-1"
    );
    assert!(sched.peek_queued_item("th-1", "builder", "r-1").is_none());

    // Editing the second queued item leaves the FIFO order, the first item and other sessions alone.
    let snap = sched
        .edit_queued_prompt("th-1", "builder", "t-2", "edited t-2")
        .unwrap();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].state, BotSessionState::Queued);
    assert_eq!(snap[0].queued_task_ids, vec!["t-1", "t-2"]);
    let queued = sched.queued_items("th-1", "builder");
    assert_eq!(queued[0].prompt, "do t-1");
    assert_eq!(queued[1].prompt, "edited t-2");
    assert_eq!(
        sched
            .peek_queued_item("th-1", "reviewer", "r-1")
            .unwrap()
            .prompt,
        "do r-1"
    );
    assert_eq!(
        sched
            .peek_queued_item("th-2", "builder", "o-1")
            .unwrap()
            .prompt,
        "do o-1"
    );

    // Another session or an unknown task is refused, and nothing changes.
    assert!(matches!(
        sched.edit_queued_prompt("th-1", "reviewer", "t-2", "wrong bot"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        sched.edit_queued_prompt("th-2", "builder", "t-2", "wrong thread"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        sched.edit_queued_prompt("th-1", "builder", "missing", "nope"),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(
        sched
            .peek_queued_item("th-1", "builder", "t-2")
            .unwrap()
            .prompt,
        "edited t-2"
    );

    // Once the first item is active, editing or removing it is refused; the queued item stays editable.
    sched.try_acquire("th-1", "builder", 4).unwrap();
    sched.grant_execution("th-1", "builder").unwrap();
    assert!(sched.peek_queued_item("th-1", "builder", "t-1").is_none());
    assert!(busy(
        sched
            .edit_queued_prompt("th-1", "builder", "t-1", "too late")
            .unwrap_err()
    ));
    assert!(busy(
        sched
            .remove_queued_item("th-1", "builder", "t-1")
            .unwrap_err()
    ));
    assert_eq!(
        sched.peek_active_item("th-1", "builder").unwrap().task_id,
        "t-1"
    );
    assert_eq!(
        sched.peek_active_item("th-1", "builder").unwrap().prompt,
        "do t-1",
        "a refused edit never rewrites the active prompt"
    );
    sched
        .edit_queued_prompt("th-1", "builder", "t-2", "edited again")
        .unwrap();
    let snap = sched.remove_queued_item("th-1", "builder", "t-2").unwrap();
    assert_eq!(snap[0].state, BotSessionState::Executing);
    assert_eq!(snap[0].queue_depth, 0);
    assert!(sched.queued_items("th-1", "builder").is_empty());
    assert!(matches!(
        sched.remove_queued_item("th-1", "builder", "t-2"),
        Err(CoreError::NotFound(_))
    ));
    // Another session's queue and the active item are untouched.
    assert_eq!(
        sched
            .peek_queued_item("th-2", "builder", "o-1")
            .unwrap()
            .prompt,
        "do o-1"
    );
    assert_eq!(
        sched.peek_active_item("th-1", "builder").unwrap().task_id,
        "t-1"
    );

    // A paused session's active item is refused; its queued follow-up can be edited and removed,
    // and the session stays Paused with the same active item.
    sched
        .enqueue(item(
            "p-1",
            "th-3",
            "proj-1",
            "builder",
            false,
            vec![],
            None,
        ))
        .unwrap();
    sched
        .enqueue(item(
            "p-2",
            "th-3",
            "proj-1",
            "builder",
            false,
            vec![],
            None,
        ))
        .unwrap();
    sched.try_acquire("th-3", "builder", 4).unwrap();
    sched.grant_execution("th-3", "builder").unwrap();
    sched.pause("th-3", "builder").unwrap();
    let snap = sched
        .edit_queued_prompt("th-3", "builder", "p-2", "paused edit")
        .unwrap();
    assert_eq!(snap[0].state, BotSessionState::Paused);
    assert_eq!(snap[0].active_task_id.as_deref(), Some("p-1"));
    assert_eq!(snap[0].queued_task_ids, vec!["p-2"]);
    assert!(busy(
        sched
            .edit_queued_prompt("th-3", "builder", "p-1", "active paused")
            .unwrap_err()
    ));
    assert!(busy(
        sched
            .remove_queued_item("th-3", "builder", "p-1")
            .unwrap_err()
    ));
    let snap = sched.remove_queued_item("th-3", "builder", "p-2").unwrap();
    assert_eq!(snap[0].state, BotSessionState::Paused);
    assert_eq!(snap[0].active_task_id.as_deref(), Some("p-1"));
    assert!(snap[0].queued_task_ids.is_empty());
}

#[test]
fn store_backed_edit_and_remove_rewrite_the_persisted_queue_row() {
    let dir = orbyn_util::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e1").unwrap());
    let sched = BotDrainScheduler::with_store(store.clone()).unwrap();
    sched
        .enqueue(item("t-1", "th-1", "proj-1", "builder", true, vec![], None))
        .unwrap();
    sched
        .enqueue(item("t-2", "th-1", "proj-1", "builder", true, vec![], None))
        .unwrap();

    sched
        .edit_queued_prompt("th-1", "builder", "t-1", "persisted edit")
        .unwrap();
    let persisted = store.list_crew_bot_queue_items().unwrap();
    assert_eq!(persisted.len(), 2);
    assert_eq!(persisted[0].task_id, "t-1");
    assert_eq!(persisted[0].prompt, "persisted edit");
    assert_eq!(persisted[1].prompt, "do t-2");

    sched.remove_queued_item("th-1", "builder", "t-2").unwrap();
    let persisted = store.list_crew_bot_queue_items().unwrap();
    assert_eq!(
        persisted
            .iter()
            .map(|i| i.task_id.as_str())
            .collect::<Vec<_>>(),
        vec!["t-1"]
    );

    // A row that vanished from the store (a partial removal/crash) cannot be edited and is
    // reported as no longer waiting, never as already started.
    store.remove_crew_bot_queue_item("t-1").unwrap();
    assert!(matches!(
        sched
            .edit_queued_prompt("th-1", "builder", "t-1", "lost row")
            .unwrap_err(),
        CoreError::NotFound(_)
    ));
    assert_eq!(
        sched
            .peek_queued_item("th-1", "builder", "t-1")
            .unwrap()
            .prompt,
        "persisted edit",
        "a refused edit leaves the queued prompt unchanged"
    );

    // Removing the last queued item persists the removal; a fresh scheduler rehydrates nothing.
    let snap = sched.remove_queued_item("th-1", "builder", "t-1").unwrap();
    assert_eq!(snap[0].state, BotSessionState::Dormant);
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
    let restored = BotDrainScheduler::with_store(store).unwrap();
    assert!(restored.queued_projects().is_empty());
    assert!(restored.snapshot("th-1", "builder").is_none());
}
