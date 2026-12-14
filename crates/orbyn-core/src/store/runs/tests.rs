use orbyn_contracts::{RunState, ThreadUsage};
use rusqlite::params;
use serde_json::json;

use super::{Admission, CumulativeTokens};
use crate::store::{NewProject, NewThread, Store};
use crate::testing::TempDir;
use crate::util::new_id;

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
