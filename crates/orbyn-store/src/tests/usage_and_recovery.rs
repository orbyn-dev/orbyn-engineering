//! Run usage tracking, cumulative token aggregation, and open tool recovery tests.

use orbyn_contracts::{AgUiEvent, RunState};
use serde_json::json;

use super::{fixture, running, thread_in};
use crate::error::CoreError;
use crate::migrations;
use crate::testing::TempDir;
use crate::*;

#[test]
fn migration_105_adds_runs_usage_and_keeps_terminal_usage_immutable() {
    let dir = TempDir::new();
    let path = dir.path().join("before-105.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version < 105)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p1', 'p', '/p', 1, 1, 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('t1', 'p1', 't', 'claude', '/p', 'now', 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at) VALUES ('r1', 't1', 'claude', 'completed', 'e', 'now', 'now')",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch-b").unwrap();
    let err = store
        .writer()
        .execute("UPDATE runs SET usage = '{}' WHERE id = 'r1'", [])
        .unwrap_err();
    assert!(
        err.to_string().contains("terminal run is final"),
        "expected terminal trigger error, got {err}"
    );
    // `runs.engine_session` move on terminal runs (migration 103) remains allowed.
    store
        .writer()
        .execute(
            "UPDATE runs SET engine_session = 'moved' WHERE id = 'r1'",
            [],
        )
        .unwrap();
}

fn thread_with_engine(store: &Store, project: &str, engine: &str) -> String {
    store
        .create_thread(NewThread {
            project_id: project.to_owned(),
            title: engine.to_owned(),
            engine: engine.to_owned(),
            model: None,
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

#[test]
fn thread_cumulative_tokens_aggregates_per_engine_without_double_counting_codex() {
    use orbyn_contracts::ThreadUsage;

    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;

    // 1. Thread with no recorded usage returns None/None/None (never 0).
    let empty_t = thread_with_engine(&f.store, &project, "claude");
    let _empty_run = running(&f.store, &empty_t);
    assert_eq!(
        f.store.thread_cumulative_tokens(&empty_t).unwrap(),
        CumulativeTokens::default()
    );

    // 2. Claude multi-run sum (includes cache_read_input_tokens and cache_creation_input_tokens).
    let claude_t = thread_with_engine(&f.store, &project, "claude");
    let c_r1 = running(&f.store, &claude_t);
    f.store
        .record_usage(
            &c_r1,
            &ThreadUsage {
                total_tokens: Some(180),
                context_window: None,
                raw: json!({
                    "input_tokens": 100,
                    "cache_read_input_tokens": 40,
                    "cache_creation_input_tokens": 10,
                    "output_tokens": 30
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&c_r1, RunState::Completed, None)
        .unwrap();
    let c_r2 = running(&f.store, &claude_t);
    f.store
        .record_usage(
            &c_r2,
            &ThreadUsage {
                total_tokens: Some(70),
                context_window: None,
                raw: json!({ "input_tokens": 50, "output_tokens": 20 }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&c_r2, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&claude_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(50),
            tokens_cached: Some(50),
            tokens_total: Some(250),
        }
    );

    // 3. Codex: same engine_session keeps only latest rowid (anti-double-count), distinct sessions sum.
    let codex_t = thread_with_engine(&f.store, &project, "codex");
    let x_r1 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r1, "sess-1").unwrap();
    f.store
        .record_usage(
            &x_r1,
            &ThreadUsage {
                total_tokens: Some(120),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 },
                    "last": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r1, RunState::Completed, None)
        .unwrap();

    // Second turn in the SAME session `sess-1`: cumulative total grew to 300, must NOT add 120 + 300.
    let x_r2 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r2, "sess-1").unwrap();
    f.store
        .record_usage(
            &x_r2,
            &ThreadUsage {
                total_tokens: Some(300),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 250, "cachedInputTokens": 80, "outputTokens": 50, "totalTokens": 300 },
                    "last": { "inputTokens": 150, "cachedInputTokens": 40, "outputTokens": 30, "totalTokens": 180 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r2, RunState::Completed, None)
        .unwrap();

    // Third turn in a DIFFERENT session `sess-2`: adds to `sess-1`'s latest reading.
    let x_r3 = running(&f.store, &codex_t);
    f.store.set_engine_session(&x_r3, "sess-2").unwrap();
    f.store
        .record_usage(
            &x_r3,
            &ThreadUsage {
                total_tokens: Some(90),
                context_window: Some(1000),
                raw: json!({
                    "total": { "inputTokens": 70, "cachedInputTokens": 10, "outputTokens": 20, "totalTokens": 90 }
                }),
            },
        )
        .unwrap();
    f.store
        .finish_run(&x_r3, RunState::Completed, None)
        .unwrap();

    assert_eq!(
        f.store.thread_cumulative_tokens(&codex_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(320),
            tokens_out: Some(70),
            tokens_cached: Some(90),
            tokens_total: Some(390),
        }
    );

    // 4. Codex sessionless with `/last` sums per turn; sessionless without `/last` keeps latest single reading.
    let codex_no_sess_last = thread_with_engine(&f.store, &project, "codex");
    for (in_t, out_t, tot) in [(10, 5, 15), (20, 10, 30)] {
        let r = running(&f.store, &codex_no_sess_last);
        f.store
            .record_usage(
                &r,
                &ThreadUsage {
                    total_tokens: Some(100 + tot),
                    context_window: None,
                    raw: json!({
                        "total": { "inputTokens": 100, "outputTokens": out_t, "totalTokens": 100 + tot },
                        "last": { "inputTokens": in_t, "outputTokens": out_t, "totalTokens": tot }
                    }),
                },
            )
            .unwrap();
        f.store.finish_run(&r, RunState::Completed, None).unwrap();
    }
    assert_eq!(
        f.store
            .thread_cumulative_tokens(&codex_no_sess_last)
            .unwrap(),
        CumulativeTokens {
            tokens_in: Some(30),
            tokens_out: Some(15),
            tokens_cached: None,
            tokens_total: Some(45),
        }
    );

    let codex_no_sess_total_only = thread_with_engine(&f.store, &project, "codex");
    for (in_t, out_t, tot) in [(10, 5, 15), (40, 15, 55)] {
        let r = running(&f.store, &codex_no_sess_total_only);
        f.store
            .record_usage(
                &r,
                &ThreadUsage {
                    total_tokens: Some(tot),
                    context_window: None,
                    raw: json!({
                        "total": { "inputTokens": in_t, "outputTokens": out_t, "totalTokens": tot }
                    }),
                },
            )
            .unwrap();
        f.store.finish_run(&r, RunState::Completed, None).unwrap();
    }
    assert_eq!(
        f.store
            .thread_cumulative_tokens(&codex_no_sess_total_only)
            .unwrap(),
        CumulativeTokens {
            tokens_in: Some(40),
            tokens_out: Some(15),
            tokens_cached: None,
            tokens_total: Some(55),
        }
    );

    // 5. Cursor/Pi/Muse camelCase + total-only fallback + unknown/ACP empty usage.
    let cursor_t = thread_with_engine(&f.store, &project, "cursor");
    let cu1 = running(&f.store, &cursor_t);
    f.store
        .record_usage(
            &cu1,
            &ThreadUsage {
                total_tokens: Some(220),
                context_window: None,
                raw: json!({
                    "inputTokens": 200,
                    "outputTokens": 20,
                    "cacheReadTokens": 180,
                    "cacheWriteTokens": 0
                }),
            },
        )
        .unwrap();
    f.store.finish_run(&cu1, RunState::Completed, None).unwrap();
    let cu2 = running(&f.store, &cursor_t);
    f.store
        .record_usage(
            &cu2,
            &ThreadUsage {
                total_tokens: Some(50),
                context_window: None,
                raw: json!({ "tokens": 50 }),
            },
        )
        .unwrap();
    f.store.finish_run(&cu2, RunState::Completed, None).unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&cursor_t).unwrap(),
        CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(20),
            tokens_cached: Some(180),
            tokens_total: Some(270),
        }
    );

    let total_only_t = thread_with_engine(&f.store, &project, "pi");
    let to1 = running(&f.store, &total_only_t);
    f.store
        .record_usage(
            &to1,
            &ThreadUsage {
                total_tokens: Some(88),
                context_window: None,
                raw: json!({ "tokens": 88 }),
            },
        )
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&total_only_t).unwrap(),
        CumulativeTokens {
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            tokens_total: Some(88),
        }
    );

    let acp_t = thread_with_engine(&f.store, &project, "acp-unknown");
    let acp1 = running(&f.store, &acp_t);
    f.store
        .record_usage(
            &acp1,
            &ThreadUsage {
                total_tokens: None,
                context_window: None,
                raw: json!({}),
            },
        )
        .unwrap();
    assert_eq!(
        f.store.thread_cumulative_tokens(&acp_t).unwrap(),
        CumulativeTokens::default()
    );

    // 6. Batch lookup matches individual lookups and omits/defaults empty threads.
    let batch = f
        .store
        .threads_cumulative_tokens(&[
            empty_t.clone(),
            claude_t.clone(),
            codex_t.clone(),
            cursor_t.clone(),
            total_only_t.clone(),
        ])
        .unwrap();
    assert_eq!(
        batch.get(&empty_t).copied().unwrap_or_default(),
        CumulativeTokens::default()
    );
    assert_eq!(
        batch.get(&claude_t),
        Some(&CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(50),
            tokens_cached: Some(50),
            tokens_total: Some(250),
        })
    );
    assert_eq!(
        batch.get(&codex_t),
        Some(&CumulativeTokens {
            tokens_in: Some(320),
            tokens_out: Some(70),
            tokens_cached: Some(90),
            tokens_total: Some(390),
        })
    );
    assert_eq!(
        batch.get(&cursor_t),
        Some(&CumulativeTokens {
            tokens_in: Some(200),
            tokens_out: Some(20),
            tokens_cached: Some(180),
            tokens_total: Some(270),
        })
    );
    assert_eq!(
        batch.get(&total_only_t),
        Some(&CumulativeTokens {
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            tokens_total: Some(88),
        })
    );
}

#[test]
fn last_session_model_resets_at_session_restarted_boundary() {
    let f = fixture();
    f.store
        .note_thread_event(&f.thread, "engine.selection", json!({ "model": "gpt-5" }))
        .unwrap();
    assert_eq!(
        f.store.last_session_model(&f.thread).unwrap(),
        Some(Some("gpt-5".to_owned()))
    );
    f.store
        .note_thread_event(&f.thread, "engine.session_restarted", json!({}))
        .unwrap();
    assert_eq!(f.store.last_session_model(&f.thread).unwrap(), None);
}

#[test]
fn terminal_run_cannot_be_mutated_by_late_event_or_second_close() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Cancelled, None).unwrap();
    let count_after_cancel = f.store.events_after(&f.thread, 0, 100).unwrap().len();

    assert!(matches!(
        f.store.append_run_event(
            &run,
            &AgUiEvent::Custom {
                name: "steer.state".into(),
                value: json!({ "message_id": "m1", "state": "delivered" }),
            },
        ),
        Err(CoreError::RunClosed)
    ));
    assert!(matches!(
        f.store.finish_run(&run, RunState::Completed, None),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(f.store.run(&run).unwrap().state, RunState::Cancelled);
    assert_eq!(
        f.store.events_after(&f.thread, 0, 100).unwrap().len(),
        count_after_cancel
    );
}

#[test]
fn recovery_marks_open_mutating_tool_call_uncertain_and_allows_read_only() {
    let f = fixture();
    let project_id = f.store.thread(&f.thread).unwrap().project_id;
    let mutating_run = running(&f.store, &f.thread);
    f.store
        .append_run_event(
            &mutating_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-bash".into(),
                tool_call_name: "Bash".into(),
            },
        )
        .unwrap();

    // A mutating tool whose args finished streaming (`ToolCallEnd`) before crash, with no `ToolCallResult` yet.
    let ended_no_result_thread = thread_in(&f.store, &project_id);
    let ended_no_result_run = running(&f.store, &ended_no_result_thread);
    f.store
        .append_run_event(
            &ended_no_result_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-edit".into(),
                tool_call_name: "Edit".into(),
            },
        )
        .unwrap();
    f.store
        .append_run_event(
            &ended_no_result_run,
            &AgUiEvent::ToolCallEnd {
                tool_call_id: "tc-edit".into(),
            },
        )
        .unwrap();

    let clean_thread = thread_in(&f.store, &project_id);
    let readonly_run = running(&f.store, &clean_thread);
    f.store
        .append_run_event(
            &readonly_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-read".into(),
                tool_call_name: "Read".into(),
            },
        )
        .unwrap();

    let successor = Store::open(&f.path, "epoch-c").unwrap();
    let recovery = successor.recover().unwrap();
    assert_eq!(recovery.interrupted_runs, 3);
    assert!(recovery.interrupted_threads.contains(&f.thread));
    assert!(
        recovery
            .interrupted_threads
            .contains(&ended_no_result_thread)
    );
    assert!(recovery.interrupted_threads.contains(&clean_thread));
    assert!(
        recovery.uncertain_threads.contains(&f.thread),
        "open Bash tool call must mark thread uncertain"
    );
    assert!(
        recovery.uncertain_threads.contains(&ended_no_result_thread),
        "Edit tool call with ToolCallEnd but no ToolCallResult must still mark thread uncertain"
    );
    assert!(
        !recovery.uncertain_threads.contains(&clean_thread),
        "open read-only Read tool call should not mark thread uncertain"
    );
    assert_eq!(
        successor.run(&mutating_run).unwrap().state,
        RunState::Interrupted
    );
    assert_eq!(
        successor.run(&ended_no_result_run).unwrap().state,
        RunState::Interrupted
    );
    assert_eq!(
        successor.run(&readonly_run).unwrap().state,
        RunState::Interrupted
    );

    // `tc-edit` already had `ToolCallEnd`, so recovery must synthesize only `ToolCallResult` (no duplicate `ToolCallEnd`).
    let edit_events = successor
        .events_after(&ended_no_result_thread, 0, 100)
        .unwrap();
    let edit_ends = edit_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "tc-edit"))
        .count();
    let edit_results = edit_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "tc-edit"))
        .count();
    assert_eq!(edit_ends, 1, "must not synthesize duplicate ToolCallEnd");
    assert_eq!(edit_results, 1, "must synthesize ToolCallResult");

    // `tc-bash` had neither `ToolCallEnd` nor `ToolCallResult`, so recovery synthesizes both.
    let bash_events = successor.events_after(&f.thread, 0, 100).unwrap();
    let bash_ends = bash_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "tc-bash"))
        .count();
    let bash_results = bash_events
        .iter()
        .filter(|e| matches!(&e.event, AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "tc-bash"))
        .count();
    assert_eq!(bash_ends, 1, "must synthesize ToolCallEnd");
    assert_eq!(bash_results, 1, "must synthesize ToolCallResult");
}

#[test]
fn run_usage_totals_since_preserves_codex_cumulative_dedup() {
    let f = fixture();
    let p = f.store.thread(&f.thread).unwrap().project_id;
    let c = [0; 3].map(|_| thread_with_engine(&f.store, &p, "codex"));
    let cl = thread_with_engine(&f.store, &p, "claude");
    for (t, s, d, m, i, ca, o) in [
        (&c[0], Some("s1"), "02", 0, 100, 20, 10),
        (&c[0], Some("s1"), "04", 0, 250, 80, 50),
        (&c[1], Some("s2"), "01", 0, 90, 0, 10),
        (&c[1], Some("s2"), "02", 0, 150, 0, 30),
        (&c[2], None, "03", 1, 15, 0, 5),
        (&c[2], None, "05", 1, 25, 0, 8),
        (&cl, None, "03", 2, 40, 0, 10),
        (&cl, None, "04", 2, 60, 0, 20),
    ] {
        let raw = match m {
            0 => json!({"total": {"inputTokens": i, "cachedInputTokens": ca, "outputTokens": o}}),
            1 => json!({"last": {"inputTokens": i, "outputTokens": o}}),
            _ => json!({"input_tokens": i, "output_tokens": o}),
        };
        let u = serde_json::from_value(json!({"raw": raw})).unwrap();
        let eng = if m == 2 { "claude" } else { "codex" };
        f.store
            .insert_completed_run_usage(t, eng, s, &format!("2026-12-{d}T10:00:00Z"), &u);
    }
    let all = f.store.run_usage_totals(None).unwrap();
    for s in ["2026-12-03", "2026-12-04", "2026-12-05", "2026-12-06"] {
        let mut exp = all.clone();
        exp.retain(|r| r.day.as_str() >= s);
        assert_eq!(f.store.run_usage_totals(Some(s)).unwrap(), exp);
    }
    let d4 = f.store.run_usage_totals(Some("2026-12-04")).unwrap();
    assert_eq!((d4.len(), d4[1].input, d4[1].cache_read), (3, 170, 80));
}
