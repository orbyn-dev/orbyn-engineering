mod automations;
mod history;
mod reorder;

use orbyn_contracts::{RunState, ThreadUsage};
use rusqlite::params;
use serde_json::json;

use super::{Admission, CumulativeTokens};
use crate::testing::TempDir;
use crate::util::new_id;
use crate::{NewProject, NewThread, Store};

pub(super) fn open() -> (TempDir, Store, String) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    (dir, store, project.id)
}

pub(super) fn thread(store: &Store, project_id: &str, engine: &str, model: Option<&str>) -> String {
    store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: engine.to_owned(),
            engine: engine.to_owned(),
            model: model.map(str::to_owned),
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id
}

pub(super) fn record_running_at(
    store: &Store,
    thread_id: &str,
    started_at: &str,
    usage: &ThreadUsage,
) {
    let run = store
        .admit_run(Admission {
            thread_id,
            prompt: "hi",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    store.record_usage(&run.id, usage).unwrap();
    store
        .writer()
        .execute(
            "UPDATE runs SET started_at = ?2 WHERE id = ?1",
            params![run.id, started_at],
        )
        .unwrap();
}

pub(super) fn insert_run_at(
    store: &Store,
    thread_id: &str,
    engine: &str,
    engine_session: Option<&str>,
    ended_at: &str,
    usage: &ThreadUsage,
) {
    let id = new_id();
    let usage_json = serde_json::to_string(usage).unwrap();
    store
        .writer()
        .execute(
            "INSERT INTO runs (id, thread_id, engine, engine_session, state, owner_epoch, started_at, ended_at, usage)
             VALUES (?1, ?2, ?3, ?4, 'completed', 'epoch-a', ?5, ?5, ?6)",
            params![id, thread_id, engine, engine_session, ended_at, usage_json],
        )
        .unwrap();
}

#[test]
fn a_scheduled_message_and_a_thread_move_cannot_cross_projects() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let other = store
        .add_project(NewProject {
            path: "/elsewhere",
            name: "elsewhere",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&other.id, "tester").unwrap();

    let bound = store.thread(&tid).unwrap();
    let queued = store.enqueue_scheduled(&bound, "bound").unwrap();
    assert!(matches!(
        store.move_thread(&tid, &other),
        Err(crate::error::CoreError::Invalid(_))
    ));
    assert_eq!(store.thread(&tid).unwrap().project_id, project);
    store.remove_queued(&queued.id).unwrap();
    store.move_thread(&tid, &other).unwrap();
    assert!(matches!(
        store.enqueue_scheduled(&bound, "late"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(store.list_queue(&tid).unwrap().is_empty());
}

#[test]
fn a_stale_scheduled_edit_cannot_replace_a_retarget_or_recreate_a_deletion() {
    let (_dir, store, project) = open();
    let first = store
        .thread(&thread(&store, &project, "codex", None))
        .unwrap();
    let other = store
        .thread(&thread(&store, &project, "codex", None))
        .unwrap();
    let original: orbyn_contracts::ScheduledTask = serde_json::from_value(json!({
        "id": "bound", "project_id": project, "thread_id": first.id, "name": "Bound",
        "prompt": "go", "engine": "codex", "schedule": {"kind": "webhook"},
        "enabled": true, "created_at": crate::util::now(), "last_status": "never"
    }))
    .unwrap();
    store
        .save_task_with_target(&original, None, None, Some(&first))
        .unwrap();
    let mut renamed = original.clone();
    renamed.name = "Renamed".into();
    let stale_edit = || {
        assert!(matches!(
            store.save_task_checked(&renamed, None, None, Some(&first), Some(&original), None),
            Err(crate::error::CoreError::Stale(_))
        ));
    };
    let mut retargeted = original.clone();
    retargeted.thread_id = Some(other.id.clone());
    store
        .save_task_checked(&retargeted, None, None, Some(&other), Some(&original), None)
        .unwrap();
    stale_edit();
    assert_eq!(store.task("bound").unwrap(), retargeted);
    store.delete_task("bound").unwrap();
    stale_edit();
    assert!(store.tasks().unwrap().is_empty());
}

#[test]
fn a_scheduled_worktree_cannot_be_detached_by_moving_to_the_same_project() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let target = store.project(&project).unwrap();
    store.writer().execute(
        "UPDATE threads SET worktree_path = '/tree', worktree_branch = 'feature', worktree_base = 'main', cwd = '/tree' WHERE id = ?1",
        [&tid],
    ).unwrap();
    let task = serde_json::from_value(json!({
        "id": "bound", "project_id": project, "thread_id": tid, "name": "Bound",
        "prompt": "go", "engine": "codex", "schedule": {"kind": "webhook"},
        "enabled": true, "created_at": crate::util::now(), "last_status": "never"
    }))
    .unwrap();
    let bound = store.thread(&tid).unwrap();
    store
        .save_task_with_target(&task, None, None, Some(&bound))
        .unwrap();
    assert!(matches!(
        store.move_thread(&tid, &target),
        Err(crate::error::CoreError::Invalid(_))
    ));
    assert_eq!(
        store.thread(&tid).unwrap().worktree.unwrap().branch,
        "feature"
    );

    store.delete_task("bound").unwrap();
    assert!(store.move_thread(&tid, &target).unwrap().worktree.is_none());
    assert!(
        store
            .save_task_with_target(&task, None, None, Some(&bound))
            .is_err()
    );
    assert!(store.tasks().unwrap().is_empty());
    assert!(matches!(
        store.enqueue_scheduled(&bound, "late"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(store.list_queue(&tid).unwrap().is_empty());
}

#[test]
fn scheduled_checkout_occupancy_is_symmetric_across_cwd_and_worktree() {
    let (_dir, store, project) = open();
    let plain_id = thread(&store, &project, "codex", None);
    let tree_id = thread(&store, &project, "codex", None);
    let sibling_id = thread(&store, &project, "codex", None);
    store
        .writer()
        .execute(
            "UPDATE threads SET cwd = '/repo/wt' WHERE id = ?1",
            [&plain_id],
        )
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE threads SET worktree_path = '/repo/wt/', worktree_branch = 'feat', worktree_base = 'main', cwd = '/repo/wt/' WHERE id = ?1",
            [&tree_id],
        )
        .unwrap();

    let plain = store.thread(&plain_id).unwrap();
    let tree = store.thread(&tree_id).unwrap();
    let sibling = store.thread(&sibling_id).unwrap();

    // Busy worktree blocks a non-worktree thread sharing its checkout path.
    let tree_msg = store.enqueue_scheduled(&tree, "tree-work").unwrap();
    assert!(matches!(
        store.enqueue_scheduled(&plain, "plain-blocked"),
        Err(crate::error::CoreError::PolicyDenied(_))
    ));
    assert!(store.list_queue(&plain_id).unwrap().is_empty());
    // A thread on a different checkout (/repo) is unaffected.
    let sibling_msg = store.enqueue_scheduled(&sibling, "sibling-work").unwrap();
    store.remove_queued(&tree_msg.id).unwrap();

    // Busy non-worktree thread blocks a worktree thread on the same checkout.
    let plain_run = store
        .admit_run(Admission {
            thread_id: &plain_id,
            prompt: "running",
            actor: "tester",
        })
        .unwrap();
    assert!(matches!(
        store.enqueue_scheduled(&tree, "tree-blocked"),
        Err(crate::error::CoreError::PolicyDenied(_))
    ));
    assert!(store.list_queue(&tree_id).unwrap().is_empty());
    store
        .finish_run(&plain_run.id, RunState::Completed, None)
        .unwrap();

    // Two plain non-worktree threads in the main project folder can coexist.
    let other_repo_id = thread(&store, &project, "codex", None);
    let other_repo = store.thread(&other_repo_id).unwrap();
    store.enqueue_scheduled(&other_repo, "repo-ok").unwrap();
    store.remove_queued(&sibling_msg.id).unwrap();

    // Windows backslash/slash checkout paths normalize equivalently.
    let win_plain_id = thread(&store, &project, "codex", None);
    let win_tree_id = thread(&store, &project, "codex", None);
    store
        .writer()
        .execute(
            "UPDATE threads SET cwd = 'C:/repo/wt' WHERE id = ?1",
            [&win_plain_id],
        )
        .unwrap();
    store
        .writer()
        .execute(
            r"UPDATE threads SET worktree_path = 'C:\repo\wt\', worktree_branch = 'win', worktree_base = 'main', cwd = 'C:\repo\wt\' WHERE id = ?1",
            [&win_tree_id],
        )
        .unwrap();
    let win_plain = store.thread(&win_plain_id).unwrap();
    let win_tree = store.thread(&win_tree_id).unwrap();
    let win_msg = store.enqueue_scheduled(&win_tree, "win-tree").unwrap();
    assert!(matches!(
        store.enqueue_scheduled(&win_plain, "win-plain-blocked"),
        Err(crate::error::CoreError::PolicyDenied(_))
    ));
    store.remove_queued(&win_msg.id).unwrap();
}

#[test]
fn scheduled_enqueue_rejects_untrusted_project_atomically() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let bound = store.thread(&tid).unwrap();
    store.untrust_project_for_test(&project);
    assert!(matches!(
        store.enqueue_scheduled(&bound, "after-untrust"),
        Err(crate::error::CoreError::FolderUntrusted)
    ));
    assert!(store.list_queue(&tid).unwrap().is_empty());
}

#[test]
fn codex_cumulative_tokens_prefer_raw_total_when_usage_total_holds_last_fill() {
    let (_dir, store, project_id) = open();
    let codex_t = thread(&store, &project_id, "codex", Some("gpt-5"));
    let run = store
        .admit_run(Admission {
            thread_id: &codex_t,
            prompt: "hi",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    store.set_engine_session(&run.id, "sess-codex").unwrap();
    // `usage.total_tokens` holds `/last/totalTokens` (current context fill = 180),
    // while `/total/totalTokens` holds cumulative session total = 950.
    store
        .record_usage(
            &run.id,
            &ThreadUsage {
                total_tokens: Some(180),
                context_window: Some(200_000),
                raw: json!({
                    "total": {
                        "inputTokens": 700,
                        "cachedInputTokens": 200,
                        "outputTokens": 250,
                        "totalTokens": 950
                    },
                    "last": {
                        "inputTokens": 150,
                        "cachedInputTokens": 50,
                        "outputTokens": 30,
                        "totalTokens": 180
                    }
                }),
            },
        )
        .unwrap();
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();

    let cumulative = store.thread_cumulative_tokens(&codex_t).unwrap();
    assert_eq!(
        cumulative,
        CumulativeTokens {
            tokens_in: Some(700),
            tokens_out: Some(250),
            tokens_cached: Some(200),
            tokens_total: Some(950),
        }
    );
}

#[test]
fn set_thread_usage_and_record_run_usage_only_separate_context_and_billing() {
    let (_dir, store, project_id) = open();
    let tid = thread(&store, &project_id, "claude", Some("claude-sonnet-4"));
    let r1 = store
        .admit_run(Admission {
            thread_id: &tid,
            prompt: "hello",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&r1.id).unwrap();
    store.mark_running(&r1.id).unwrap();
    store
        .record_usage(
            &r1.id,
            &ThreadUsage {
                total_tokens: Some(1000),
                context_window: Some(200_000),
                raw: json!({ "input_tokens": 800, "output_tokens": 200 }),
            },
        )
        .unwrap();
    store.finish_run(&r1.id, RunState::Completed, None).unwrap();

    // Clear thread context usage without losing cumulative billing tokens.
    store.set_thread_usage(&tid, None).unwrap();
    assert_eq!(store.usage(&tid).unwrap(), None);
    assert_eq!(
        store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
        Some(1000)
    );

    // Set post-compaction thread context usage without altering cumulative billing tokens.
    let after = ThreadUsage {
        total_tokens: Some(120),
        context_window: Some(200_000),
        raw: json!({ "compacted": true, "afterTokens": 120 }),
    };
    store.set_thread_usage(&tid, Some(&after)).unwrap();
    assert_eq!(store.usage(&tid).unwrap(), Some(after.clone()));
    assert_eq!(
        store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
        Some(1000)
    );

    // Record run-only billing usage on a second run without touching threads.usage.
    let r2 = store
        .admit_run(Admission {
            thread_id: &tid,
            prompt: "/compact",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&r2.id).unwrap();
    store.mark_running(&r2.id).unwrap();
    store
        .record_run_usage_only(
            &r2.id,
            &ThreadUsage {
                total_tokens: Some(400),
                context_window: Some(200_000),
                raw: json!({ "input_tokens": 300, "output_tokens": 100 }),
            },
        )
        .unwrap();
    assert_eq!(store.usage(&tid).unwrap(), Some(after));
    assert_eq!(
        store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
        Some(1400)
    );
}

#[test]
fn has_compactable_history_checks_sessions_and_non_compact_runs() {
    let (_dir, store, project_id) = open();

    // 1. Empty thread has no compactable history.
    let empty = thread(&store, &project_id, "codex", None);
    assert!(!store.has_compactable_history(&empty).unwrap());

    // 2. Thread with only a /compact run has no compactable history.
    let compact_only = thread(&store, &project_id, "codex", None);
    let c_run = store
        .admit_run(Admission {
            thread_id: &compact_only,
            prompt: "/compact",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&c_run.id).unwrap();
    store.mark_running(&c_run.id).unwrap();
    store
        .finish_run(&c_run.id, RunState::Completed, None)
        .unwrap();
    assert!(!store.has_compactable_history(&compact_only).unwrap());

    // 3. Thread with a cancelled non-compact run has compactable history.
    let cancelled = thread(&store, &project_id, "codex", None);
    let k_run = store
        .admit_run(Admission {
            thread_id: &cancelled,
            prompt: "explain this",
            actor: "tester",
        })
        .unwrap();
    store
        .finish_run(&k_run.id, RunState::Cancelled, None)
        .unwrap();
    assert!(store.has_compactable_history(&cancelled).unwrap());

    // 4. Thread with engine_session set has compactable history even without runs.
    let resumed = thread(&store, &project_id, "codex", None);
    store
        .writer()
        .execute(
            "UPDATE threads SET engine_session = 'sess-imported' WHERE id = ?1",
            [&resumed],
        )
        .unwrap();
    assert!(store.has_compactable_history(&resumed).unwrap());
}

#[test]
fn queued_edit_survives_reopen_and_cannot_recreate_a_dispatched_message() {
    let (dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let selection = orbyn_contracts::ModelSelection::default();
    crate::tests::seed_attachment(&store, &tid, "file-a");
    let first = store
        .enqueue(&tid, "before", &["file-a".into()], &selection)
        .unwrap();
    let next = store.enqueue(&tid, "next", &[], &selection).unwrap();
    let saved = store.edit_queued(&first.id, "after").unwrap();
    assert_eq!(saved.id, first.id);
    assert_eq!(saved.attachment_ids, ["file-a"]);
    assert_eq!(saved.prompt, "after");
    drop(store);

    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-b").unwrap();
    let queue = store.list_queue(&tid).unwrap();
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0].id, first.id);
    assert_eq!(queue[1].id, next.id);
    let (_, sent) = store.admit_next(&tid, "system:queue").unwrap().unwrap();
    assert_eq!(sent.id, first.id);
    assert_eq!(sent.prompt, "after");
    assert_eq!(sent.attachment_ids, ["file-a"]);
    assert!(matches!(
        store.edit_queued(&first.id, "too late"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    let remaining = store.list_queue(&tid).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, next.id);
}

#[test]
fn queued_edit_rolls_back_if_the_saved_row_cannot_be_read() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let item = store
        .enqueue(&tid, "before", &[], &Default::default())
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE queued_messages SET attachment_ids = '{}' WHERE id = ?1",
            [&item.id],
        )
        .unwrap();
    assert!(store.edit_queued(&item.id, "after").is_err());
    let prompt: String = store
        .reader()
        .query_row(
            "SELECT prompt FROM queued_messages WHERE id = ?1",
            [&item.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(prompt, "before");
}

#[test]
fn queued_edit_expected_rejects_stale_prompt_without_mutating() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let item = store
        .enqueue(&tid, "first", &[], &Default::default())
        .unwrap();

    let saved = store
        .edit_queued_expected(&item.id, "second", Some("first"))
        .unwrap();
    assert_eq!(saved.prompt, "second");

    let stale = store.edit_queued_expected(&item.id, "clobber", Some("first"));
    assert!(matches!(stale, Err(crate::error::CoreError::Stale(_))));
    assert_eq!(store.queued(&item.id).unwrap().prompt, "second");

    let (_, _) = store.admit_next(&tid, "system:queue").unwrap().unwrap();
    let missing = store.edit_queued_expected(&item.id, "late", Some("second"));
    assert!(matches!(missing, Err(crate::error::CoreError::NotFound(_))));
}

#[test]
fn queued_remove_expected_preserves_edited_row_and_distinguishes_not_found() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let item = store
        .enqueue(&tid, "original", &[], &Default::default())
        .unwrap();
    store
        .edit_queued_expected(&item.id, "edited", Some("original"))
        .unwrap();

    let original_sha = crate::util::sha256_hex(b"original");
    let edited_sha = crate::util::sha256_hex(b"edited");
    let stale = store.remove_queued_expected_sha256(&item.id, Some(&original_sha));
    assert!(matches!(stale, Err(crate::error::CoreError::Stale(_))));
    assert_eq!(store.queued(&item.id).unwrap().prompt, "edited");

    store
        .remove_queued_expected_sha256(&item.id, Some(&edited_sha))
        .unwrap();
    let missing = store.remove_queued_expected_sha256(&item.id, Some(&edited_sha));
    assert!(matches!(missing, Err(crate::error::CoreError::NotFound(_))));
}
