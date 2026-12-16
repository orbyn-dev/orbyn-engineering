//! The persisted bot FIFO row follows a prompt edit only while it is still queued.

use orbyn_contracts::{BotQueueItem, DelegationOrigin};

use super::*;

fn queued(task_id: &str, prompt: &str) -> BotQueueItem {
    BotQueueItem {
        task_id: task_id.to_owned(),
        thread_id: "th-1".to_owned(),
        project_id: "proj-1".to_owned(),
        bot_id: "builder".to_owned(),
        prompt: prompt.to_owned(),
        cursor: 0,
        owned_paths: Vec::new(),
        worktree_path: None,
        is_writer: false,
        depth: 0,
        origin: DelegationOrigin::Human,
        batch_run_id: None,
        provider: None,
        model: None,
        effort: None,
        enqueued_at: "2026-12-08T00:00:00Z".to_owned(),
    }
}

#[test]
fn update_rewrites_only_an_existing_queued_row() {
    let (_dir, store) = open();
    let first = queued("t-1", "do t-1");
    store.enqueue_crew_bot_queue_item(&first).unwrap();
    let mut edited = first.clone();
    edited.prompt = "edited prompt".to_owned();
    assert!(store.update_crew_bot_queue_item(&edited).unwrap());
    let listed = store.list_crew_bot_queue_items().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].prompt, "edited prompt");
    assert_eq!(listed[0].enqueued_at, first.enqueued_at);

    // Once the row is gone (started or removed), the update reports it rather than inserting.
    store.remove_crew_bot_queue_item("t-1").unwrap();
    let mut lost = edited.clone();
    lost.prompt = "too late".to_owned();
    assert!(!store.update_crew_bot_queue_item(&lost).unwrap());
    assert!(store.list_crew_bot_queue_items().unwrap().is_empty());
}
