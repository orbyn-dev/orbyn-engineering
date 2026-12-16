use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

use super::*;
use crate::store::code_runs::{CodeRunEnd as StoreRunEnd, NewCodeRun};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

fn fixture() -> (TempDir, Store, String) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("tool-groups.sqlite3"), "tool-groups").unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let project = store
        .add_project(NewProject {
            path: work.to_str().unwrap(),
            name: "app",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "Team".into(),
            engine: "codex".into(),
            model: None,
            cwd: work.to_str().unwrap().into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (dir, store, thread.id)
}

fn append_parent(
    store: &Store,
    thread: &str,
    tool_call_id: &str,
    tool_name: &str,
    args: Value,
    reply: Option<Value>,
) {
    store
        .append_thread_event(
            thread,
            &AgUiEvent::ToolCallStart {
                tool_call_id: tool_call_id.into(),
                tool_call_name: tool_name.into(),
            },
        )
        .unwrap();
    store
        .append_thread_event(
            thread,
            &AgUiEvent::ToolCallArgs {
                tool_call_id: tool_call_id.into(),
                delta: args.to_string(),
            },
        )
        .unwrap();
    if let Some(reply) = reply {
        store
            .append_thread_event(
                thread,
                &AgUiEvent::ToolCallResult {
                    message_id: format!("msg-{tool_call_id}"),
                    tool_call_id: tool_call_id.into(),
                    content: reply.to_string(),
                    role: None,
                },
            )
            .unwrap();
    }
}

fn record_run(
    store: &Store,
    thread: &str,
    run_id: &str,
    calls: &[(u32, &str, &str)],
    started_at: &str,
) {
    store
        .code_run_begin(&NewCodeRun {
            run_id: run_id.into(),
            thread_id: thread.into(),
            script: "return 1".into(),
            script_sha256: "sha".into(),
            seed_start_ms: 0,
            seed: 1,
            started_at: started_at.into(),
            crew_worker: true,
        })
        .unwrap();
    for (index, tool, status) in calls {
        store
            .code_call_begin(run_id, *index, tool, "digest", false)
            .unwrap();
        store
            .code_call_end(run_id, *index, status, "result", 5)
            .unwrap();
    }
    store
        .code_run_end(
            run_id,
            &StoreRunEnd {
                status: "completed",
                ended_at: started_at.into(),
                error: None,
                result: Some("1".into()),
                logs: Vec::new(),
                logs_total: 0,
                truncated: false,
            },
        )
        .unwrap();
}

fn reply_completed(run_id: &str) -> Value {
    json!({ "status": "completed", "runId": run_id, "result": 1, "logs": [] })
}

#[test]
fn joins_a_recorded_code_run_to_its_parent_tool_call() {
    let (_dir, store, thread) = fixture();
    record_run(
        &store,
        &thread,
        "run_1",
        &[
            (1, "orbyn_thread_list", "ok"),
            (2, "orbyn_thread_read", "failed"),
        ],
        "2026-12-17T00:00:00Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-parent",
        "mcp__orbyn_engineering__orbyn_code_run",
        json!({ "code": "return 1" }),
        Some(reply_completed("run_1")),
    );
    // Another tool that happens to return the same JSON shape is not an Orbyn Code Mode parent.
    append_parent(
        &store,
        &thread,
        "tc-other-tool",
        "mcp__other__read",
        json!({}),
        Some(reply_completed("run_1")),
    );

    let read = tool_groups_for_thread(&store, &thread).unwrap();
    assert_eq!(read.thread_id, thread);
    assert_eq!(read.groups.len(), 1);
    let group = &read.groups[0];
    assert_eq!(group.parent_tool_call_id, "tc-parent");
    assert_eq!(
        group.parent_tool_name,
        "mcp__orbyn_engineering__orbyn_code_run"
    );
    assert_eq!(group.parent_description, "Code Mode run");
    assert_eq!(group.run_id, "run_1");
    assert!(group.trusted);
    assert_eq!(group.child_count, 2);
    assert_eq!(group.children.len(), 2);
    assert_eq!(group.children[0].tool_call_id, "code-run:run_1:1");
    assert_eq!(group.children[0].index, 1);
    assert_eq!(group.children[0].tool, "orbyn_thread_list");
    assert_eq!(group.children[0].status, "ok");
    assert_eq!(group.children[0].duration_ms, Some(5));
    assert_eq!(group.children[1].tool_call_id, "code-run:run_1:2");
    assert_eq!(group.children[1].status, "failed");
}

#[test]
fn orphan_runs_unmatched_parents_and_zero_child_runs_are_omitted() {
    let (_dir, store, thread) = fixture();
    // A run with calls but no parent tool call is an orphan: children are not exposed without a parent.
    record_run(
        &store,
        &thread,
        "run_orphan",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:01Z",
    );
    // A parent event naming a run that was never recorded is ignored.
    append_parent(
        &store,
        &thread,
        "tc-unknown",
        "mcp__orbyn_engineering__orbyn_code_run",
        json!({ "code": "x" }),
        Some(reply_completed("run_missing")),
    );
    // A parent with the wrong tool name never matches its recorded run.
    record_run(
        &store,
        &thread,
        "run_wrong_tool",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:02Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-read",
        "Read",
        json!({}),
        Some(reply_completed("run_wrong_tool")),
    );
    // A recorded run with no calls has nothing to group.
    record_run(&store, &thread, "run_empty", &[], "2026-12-17T00:00:03Z");
    append_parent(
        &store,
        &thread,
        "tc-empty",
        "orbyn_code_run",
        json!({ "code": "return 1" }),
        Some(reply_completed("run_empty")),
    );

    let read = tool_groups_for_thread(&store, &thread).unwrap();
    assert!(read.groups.is_empty(), "{read:?}");
}

#[test]
fn a_resumed_run_attaches_children_to_the_earliest_parent_only() {
    let (_dir, store, thread) = fixture();
    record_run(
        &store,
        &thread,
        "run_resume",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:00Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-start",
        "mcp__orbyn_engineering__orbyn_code_run",
        json!({ "code": "return 1" }),
        Some(json!({ "status": "paused", "runId": "run_resume", "pending": [] })),
    );
    append_parent(
        &store,
        &thread,
        "tc-resume",
        "mcp__orbyn_engineering__orbyn_code_run",
        json!({ "run_id": "run_resume" }),
        Some(reply_completed("run_resume")),
    );

    let read = tool_groups_for_thread(&store, &thread).unwrap();
    assert_eq!(read.groups.len(), 1, "one run gives one group: {read:?}");
    assert_eq!(read.groups[0].parent_tool_call_id, "tc-start");

    // A resume call whose earlier start lost its reply can still be the trusted parent through its
    // recorded run_id argument; no reply needs to be guessed.
    record_run(
        &store,
        &thread,
        "run_args",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:01Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-resume-only",
        "orbyn_engineering.orbyn_code_run",
        json!({ "run_id": "run_args" }),
        None,
    );
    let read = tool_groups_for_thread(&store, &thread).unwrap();
    let resumed = read
        .groups
        .iter()
        .find(|group| group.run_id == "run_args")
        .expect("resume parent");
    assert_eq!(resumed.parent_tool_call_id, "tc-resume-only");
}

#[test]
fn groups_are_scoped_to_their_thread_and_children_are_bounded() {
    let (_dir, store, thread_a) = fixture();
    // Reuse the same store for a second thread in the same project.
    let project_id: String = store.thread(&thread_a).unwrap().project_id;
    let other_dir = _dir.path().join("other");
    std::fs::create_dir_all(&other_dir).unwrap();
    let thread_b = store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "Other".into(),
            engine: "codex".into(),
            model: None,
            cwd: other_dir.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    record_run(
        &store,
        &thread_a,
        "run_a",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:00Z",
    );
    append_parent(
        &store,
        &thread_a,
        "tc-a",
        "orbyn_code_run",
        json!({ "code": "a" }),
        Some(reply_completed("run_a")),
    );
    record_run(
        &store,
        &thread_b,
        "run_b",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:01Z",
    );
    append_parent(
        &store,
        &thread_b,
        "tc-b",
        "orbyn_code_run",
        json!({ "code": "b" }),
        Some(reply_completed("run_b")),
    );
    // A parent event for run_a placed on thread_b must not leak into thread_a's group or make a
    // cross-thread group on thread_b.
    append_parent(
        &store,
        &thread_b,
        "tc-a-on-b",
        "orbyn_code_run",
        json!({ "code": "a" }),
        Some(reply_completed("run_a")),
    );
    let read_a = tool_groups_for_thread(&store, &thread_a).unwrap();
    assert_eq!(
        read_a
            .groups
            .iter()
            .map(|group| group.run_id.as_str())
            .collect::<Vec<_>>(),
        vec!["run_a"]
    );
    assert_eq!(read_a.groups[0].parent_tool_call_id, "tc-a");
    let read_b = tool_groups_for_thread(&store, &thread_b).unwrap();
    assert_eq!(
        read_b
            .groups
            .iter()
            .map(|group| group.run_id.as_str())
            .collect::<Vec<_>>(),
        vec!["run_b"]
    );
    assert_eq!(read_b.groups[0].parent_tool_call_id, "tc-b");

    // More calls than the bound keeps only the first 200 valid children and reports that count.
    let calls: Vec<(u32, &str, &str)> = (1..=205)
        .map(|index| (index, "orbyn_thread_list", "ok"))
        .collect();
    record_run(&store, &thread_b, "run_big", &calls, "2026-12-17T00:00:02Z");
    append_parent(
        &store,
        &thread_b,
        "tc-big",
        "orbyn_code_run",
        json!({ "code": "big" }),
        Some(reply_completed("run_big")),
    );
    let big = tool_groups_for_thread(&store, &thread_b).unwrap();
    let group = big
        .groups
        .iter()
        .find(|group| group.run_id == "run_big")
        .unwrap();
    assert_eq!(group.child_count, 200);
    assert_eq!(group.children.len(), 200);
    assert_eq!(group.children.last().unwrap().index, 200);
    assert_eq!(group.children[0].tool_call_id, "code-run:run_big:1");
}

#[test]
fn malformed_replies_and_call_rows_are_ignored() {
    let (_dir, store, thread) = fixture();
    record_run(
        &store,
        &thread,
        "run_ok",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:00Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-ok",
        "orbyn_code_run",
        json!({ "code": "ok" }),
        Some(reply_completed("run_ok")),
    );
    // A recorded run whose parent reply is malformed, and one whose reply carries a bogus status
    // or run id, are orphans and ignored.
    record_run(
        &store,
        &thread,
        "run_bad_reply",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:01Z",
    );
    append_parent(
        &store,
        &thread,
        "tc-bad-reply",
        "orbyn_code_run",
        json!({ "code": "x" }),
        Some(json!("plain text")),
    );
    append_parent(
        &store,
        &thread,
        "tc-wrong-status",
        "orbyn_code_run",
        json!({ "code": "x" }),
        Some(json!({ "status": "bogus", "runId": "run_bad_reply" })),
    );
    // A malformed child row in an otherwise matched run is skipped; the valid call still counts.
    record_run(
        &store,
        &thread,
        "run_rows",
        &[(1, "orbyn_thread_list", "ok")],
        "2026-12-17T00:00:02Z",
    );
    store
        .code_call_begin("run_rows", 0, "", "digest", false)
        .unwrap();
    store
        .code_call_end("run_rows", 0, "ok", "result", 1)
        .unwrap();
    store
        .code_call_begin("run_rows", 2, "orbyn_thread_read", "digest", false)
        .unwrap();
    store
        .code_call_end("run_rows", 2, "bogus", "result", 1)
        .unwrap();
    append_parent(
        &store,
        &thread,
        "tc-rows",
        "orbyn_code_run",
        json!({ "code": "rows" }),
        Some(reply_completed("run_rows")),
    );

    let read = tool_groups_for_thread(&store, &thread).unwrap();
    let run_ids: Vec<&str> = read
        .groups
        .iter()
        .map(|group| group.run_id.as_str())
        .collect();
    assert_eq!(run_ids, vec!["run_ok", "run_rows"]);
    let rows = read
        .groups
        .iter()
        .find(|group| group.run_id == "run_rows")
        .unwrap();
    assert_eq!(rows.child_count, 1);
    assert_eq!(rows.children[0].index, 1);
}

#[test]
fn runs_are_bounded_to_the_newest_twenty() {
    let (_dir, store, thread) = fixture();
    for index in 0..21 {
        let run_id = format!("run_{index:02}");
        let started = format!("2026-12-17T00:00:{index:02}Z");
        record_run(
            &store,
            &thread,
            &run_id,
            &[(1, "orbyn_thread_list", "ok")],
            &started,
        );
        append_parent(
            &store,
            &thread,
            &format!("tc-{index:02}"),
            "orbyn_code_run",
            json!({ "code": "x" }),
            Some(reply_completed(&run_id)),
        );
    }
    let read = tool_groups_for_thread(&store, &thread).unwrap();
    assert_eq!(read.groups.len(), 20);
}
