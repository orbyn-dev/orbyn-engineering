use super::*;
use orbyn_contracts::{ScheduledTask, Thread};
use rusqlite::{Connection, params};

fn schedule(core: &Core, thread: &Thread, id: Option<&str>) -> Result<ScheduledTask> {
    let request = serde_json::from_value(serde_json::json!({
        "id": id, "project_id": thread.project_id, "thread_id": thread.id,
        "name": "daily", "engine": "claude", "prompt": "check the checkout",
        "schedule": { "kind": "interval", "every_minutes": 5 }
    }))
    .unwrap();
    core.save_task(request, "test")
}

// Simulate a binding changed independently of the scheduler. The replacement
// is itself valid, so checking Git against only the current thread would pass.
fn rebind(db: &Connection, id: &str, target: &Thread) {
    let tree = target.worktree.as_ref();
    let rows = db
        .execute(
            "UPDATE threads SET cwd = ?2, worktree_path = ?3, worktree_branch = ?4,
         worktree_base = ?5 WHERE id = ?1",
            params![
                id,
                target.cwd,
                tree.map(|w| &w.path),
                tree.map(|w| &w.branch),
                tree.map(|w| &w.base)
            ],
        )
        .unwrap();
    assert_eq!(rows, 1);
}

async fn stale(core: &Core, task: &ScheduledTask, thread: &Thread) {
    assert!(matches!(
        core.run_task(&task.id).await,
        Err(CoreError::Stale(_))
    ));
    assert!(core.store.list_queue(&thread.id).unwrap().is_empty());
    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history[0].outcome, "refused");
    assert!(history[0].thread_id.is_none());
}

#[tokio::test]
async fn scheduled_checkout_pins_the_saved_binding_across_restart_and_edit() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let first = thread_in(&core, &project, Some("first")).await;
    let second = thread_in(&core, &project, Some("second")).await;
    let plain = thread_in(&core, &project, None).await;
    let task = schedule(&core, &first, None).unwrap();
    let config = core.config.clone();
    drop(core);
    let db = Connection::open(config.data_dir.join("orbyn.sqlite3")).unwrap();
    rebind(&db, &first.id, &second);
    let core = Core::open(config).unwrap();
    // Keep any regression from dispatching a provider, and verify this run survives.
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &first.id,
            prompt: "busy",
            actor: "test",
        })
        .unwrap();
    core.set_task_enabled(&task.id, false).unwrap();
    core.set_task_enabled(&task.id, true).unwrap();
    assert!(matches!(
        schedule(&core, &first, Some(&task.id)),
        Err(CoreError::Stale(_))
    ));
    stale(&core, &task, &first).await;
    rebind(&db, &first.id, &plain);
    stale(&core, &task, &first).await;

    // Explicitly choosing a different thread replaces the pin, even when
    // that thread currently has no worktree.
    let edited = schedule(&core, &plain, Some(&task.id)).unwrap();
    assert_eq!(edited.id, task.id);
    rebind(&db, &plain.id, &second);
    core.store
        .admit_run(Admission {
            thread_id: &plain.id,
            prompt: "busy",
            actor: "test",
        })
        .unwrap();
    stale(&core, &edited, &plain).await;
    assert_eq!(
        core.store.thread(&first.id).unwrap().active_run.unwrap().id,
        run.id
    );
}

#[tokio::test]
async fn scheduled_checkout_legacy_target_follows_the_thread_only_until_edited() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let first = thread_in(&core, &project, Some("first")).await;
    let second = thread_in(&core, &project, Some("second")).await;
    let task = schedule(&core, &first, None).unwrap();
    // Reopen a pre-155 database containing an existing schedule.
    let config = core.config.clone();
    drop(core);
    let db = Connection::open(config.data_dir.join("orbyn.sqlite3")).unwrap();
    db.execute_batch(
        "ALTER TABLE scheduled_tasks DROP COLUMN target_checkout;
         DELETE FROM schema_migrations WHERE version = 155;",
    )
    .unwrap();
    let core = Core::open(config).unwrap();
    core.set_task_enabled(&task.id, false).unwrap();
    core.set_task_enabled(&task.id, true).unwrap();
    rebind(&db, &first.id, &second);
    core.store
        .admit_run(Admission {
            thread_id: &first.id,
            prompt: "busy",
            actor: "test",
        })
        .unwrap();
    assert_eq!(core.run_task(&task.id).await.unwrap(), first.id);
    let queue = core.store.list_queue(&first.id).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].prompt, task.prompt);
    core.store.remove_queued(&queue[0].id).unwrap();
    let edited = schedule(&core, &first, Some(&task.id)).unwrap();
    rebind(&db, &first.id, &first);
    stale(&core, &edited, &first).await;
}
