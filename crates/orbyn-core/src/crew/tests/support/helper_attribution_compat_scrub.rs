//! Phase 1 helper attribution compatibility and H1 scrubbing replay tests.

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotFaceStyle, CrewBotRole, DelegatedBotSummary, FlowSubagentRow, FlowSubagentSource,
    FlowSubagents, RunState,
};
use serde_json::json;

use super::harness::{Turn, world};
use super::helper_attribution_support::{
    NativeAlphaDriver, append_custom_thread_event, append_run_event, bot_cfg, open_core,
    save_team_profile, setup_crew_worker, start_active_run,
};
use crate::crew::flow::helpers::{sanitize_agent_path, strip_private_paths};
use crate::crew::tests::flow::support::nonce;
use crate::crew::tests::review::support::arc;
use crate::store::{NewProject, NewThread, Store};
use crate::testing::TempDir;

#[tokio::test]
async fn unsupported_engine_reports_unavailable_never_false_zero() {
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    w.core.engines.register(Arc::new(NativeAlphaDriver));
    let lead_thread = w.core.store.thread(&w.lead).unwrap();
    let project_id = lead_thread.project_id;

    let (task_acp, w_acp) = setup_crew_worker(
        &w.core,
        &project_id,
        &w.lead,
        "acp",
        "opencode",
        "secret-acp",
    );
    let (task_alpha, w_alpha) = setup_crew_worker(
        &w.core,
        &project_id,
        &w.lead,
        "alpha",
        "alpha",
        "secret-alpha",
    );
    for w_id in [&w_acp, &w_alpha] {
        let run_id = start_active_run(&w.core, w_id, "run");
        append_run_event(
            &w.core,
            &run_id,
            AgUiEvent::Custom {
                name: "subagent.activity".into(),
                value: json!({
                    "id": "raw-1",
                    "tool": "ShouldStayHidden",
                    "status": "completed",
                }),
            },
        );
        w.core
            .store
            .finish_run(&run_id, RunState::Completed, None)
            .unwrap();
        w.core
            .store
            .create_thread(NewThread {
                project_id: project_id.clone(),
                title: "LinkedShouldStayHidden".into(),
                engine: "opencode".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(w_id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();
    }

    let map = w.core.crew_flow_map("crew-01").await.unwrap();
    for tid in [&task_acp, &task_alpha] {
        let node = map
            .nodes
            .iter()
            .find(|n| n.task.as_deref() == Some(tid.as_str()))
            .unwrap();
        assert_eq!(node.subagents, FlowSubagents::NotReported);
        assert!(node.subagent_rows.is_empty());
    }

    // Channel bots: NotReported hides native/linked rows, while explicit Crew helper still shows.
    let cos = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "CoS".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot_acp = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "Crew @build".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run_id = start_active_run(&w.core, &bot_acp.id, "run");
    append_run_event(
        &w.core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({ "id": "n1", "tool": "HiddenNative", "status": "completed" }),
        },
    );
    w.core
        .store
        .finish_run(&run_id, RunState::Completed, None)
        .unwrap();
    w.core
        .store
        .create_thread(NewThread {
            project_id,
            title: "HiddenLinked".into(),
            engine: "opencode".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(bot_acp.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    append_custom_thread_event(
        &w.core,
        &bot_acp.id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "ExplicitCrew",
            "taskId": "task-explicit-crew",
            "callerRunId": run_id,
            "status": "Done",
        }),
    );

    let bots = w.core.crew_thread_bots(&cos.id).unwrap();
    let b = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(b.subagents, Some(FlowSubagents::NotReported));
    assert_eq!(b.helpers.len(), 1);
    assert_eq!(b.helpers[0].title, "ExplicitCrew");
    assert_eq!(b.helpers[0].source, Some(FlowSubagentSource::Crew));
}

#[test]
fn older_snapshots_and_pre_migration_db_remain_compatible() {
    // 1. Pre-Phase 1 wire JSON without `source`/`scope` or `subagents`/`helpers` deserializes cleanly.
    let legacy_row: FlowSubagentRow = serde_json::from_value(json!({
        "title": "Explore",
        "engine": "claude",
        "state": "completed",
        "tokens": null
    }))
    .unwrap();
    assert_eq!(legacy_row.source, None);
    assert_eq!(legacy_row.scope, None);

    let legacy_bot: DelegatedBotSummary = serde_json::from_value(json!({
        "thread_id": "t1",
        "bot_id": "build",
        "bot_name": "Builder",
        "role": "builder",
        "face_shape": "squircle",
        "face_color": "#4F8EF7",
        "state": "dormant",
        "status_label": "Done",
        "queue_depth": 0
    }))
    .unwrap();
    assert_eq!(legacy_bot.face_style, BotFaceStyle::Mochi);
    assert_eq!(legacy_bot.subagents, None);
    assert!(legacy_bot.helpers.is_empty());

    // 2. Pre-Migration 121 database upgrades cleanly and preserves Session-scoped legacy children.
    let dir = TempDir::new();
    let db_path = dir.path().join("pre121.sqlite3");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in crate::store::MIGRATIONS.iter().filter(|(v, _)| *v <= 120) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, path, name, trusted, is_git, created_at) VALUES ('p1', '/repo', 'repo', 1, 0, '2026-01-01T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('parent', 'p1', 'worker', 'claude', '/repo', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at, parent_thread_id, relation) VALUES ('child', 'p1', 'Legacy sub', 'claude', '/repo', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'parent', 'subagent')",
        [],
    ).unwrap();
    drop(conn);

    let store = Store::open(&db_path, "epoch-1").unwrap();
    let expected_to = crate::store::MIGRATIONS.last().unwrap().0;
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: 120,
            to: expected_to,
        })
    );
    let subs = store.thread_subagents(&["parent".to_owned()]).unwrap();
    let row = &subs["parent"][0];
    assert_eq!(row.thread_id, "child");
    assert_eq!(row.parent_run_id, None);
}

#[tokio::test]
async fn helper_rows_scrub_private_paths_prompts_reasoning_secrets_and_thread_ids() {
    assert_eq!(
        strip_private_paths(
            "Read /Users/alice/repo/a.rs, file:///Users/alice/x and C:\\Users\\bob\\b.txt"
        ),
        "Read [path], file://[path] and [path]"
    );
    assert_eq!(
        sanitize_agent_path("/root/relay/writer").as_deref(),
        Some("relay/writer")
    );
    assert_eq!(sanitize_agent_path("/Users/alice/repo"), None);
    assert_eq!(sanitize_agent_path("/tmp/transcript.jsonl"), None);
    assert_eq!(sanitize_agent_path("state.sqlite3"), None);
    assert_eq!(sanitize_agent_path("root"), None);

    let dir = TempDir::new();
    let project_dir = dir.path().join("repo");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let core = open_core(dir.path());
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    save_team_profile(
        &core,
        &project.id,
        vec![bot_cfg("build", "Builder", CrewBotRole::Builder, "claude")],
    );

    let lead = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let answer_secret = nonce("answerkey");
    let (task_id, worker_id) = setup_crew_worker(
        &core,
        &project.id,
        &lead.id,
        "scrub",
        "claude",
        &answer_secret,
    );
    let run_id = start_active_run(&core, &worker_id, "work");

    let canaries = [
        "CANARY_TEXT_SECRET",
        "CANARY_PROMPT_SECRET",
        "CANARY_REASONING_SECRET",
        "CANARY_TRANSCRIPT_SECRET",
        "CANARY_ARGS_SECRET",
        "CANARY_INPUT_SECRET",
        "CANARY_SUMMARY_SECRET",
        "CANARY_ERROR_SECRET",
        "CANARY_WORKTREE_SECRET",
        &answer_secret,
        "sk-ant-api03-1234567890abcdef1234567890",
    ];

    append_run_event(
        &core,
        &run_id,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-adv",
                "agentThreadId": "thread-secret-id",
                "agentPath": "/Users/alice/private/agent",
                "tool": format!("Run /tmp/run.sh {answer_secret} sk-ant-api03-1234567890abcdef1234567890"),
                "status": "completed",
                "text": "CANARY_TEXT_SECRET",
                "prompt": "CANARY_PROMPT_SECRET",
                "reasoning": "CANARY_REASONING_SECRET",
                "transcriptPath": "/Users/alice/.claude/CANARY_TRANSCRIPT_SECRET.jsonl",
                "args": { "cmd": "CANARY_ARGS_SECRET" },
                "input": "CANARY_INPUT_SECRET",
            }),
        },
    );
    core.store
        .finish_run(&run_id, RunState::Completed, None)
        .unwrap();
    append_custom_thread_event(
        &core,
        &worker_id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "Helper C:\\Users\\bob\\repo",
            "taskId": "task-adv",
            "callerRunId": run_id,
            "status": "Done",
            "summary": "CANARY_SUMMARY_SECRET",
            "error": "CANARY_ERROR_SECRET",
            "worktree": "/Users/alice/wt/CANARY_WORKTREE_SECRET",
        }),
    );

    let map = core.crew_flow_map("crew-01").await.unwrap();
    let node = map
        .nodes
        .iter()
        .find(|n| n.task.as_deref() == Some(task_id.as_str()))
        .unwrap();
    assert_eq!(node.subagent_rows.len(), 2);
    let rows_json = serde_json::to_string(&node.subagent_rows).unwrap();
    for forbidden in ["/Users/", "/home/", "/tmp/", "C:\\", "thread"] {
        assert!(
            !rows_json.contains(forbidden),
            "leaked {forbidden} in {rows_json}"
        );
    }
    for canary in canaries {
        assert!(
            !rows_json.contains(canary),
            "leaked {canary} in {rows_json}"
        );
    }

    // Channel bots scrubbing parity
    let cos = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "CoS".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "Crew @build".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(cos.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let bot_run = start_active_run(&core, &bot_child.id, "work");
    append_run_event(
        &core,
        &bot_run,
        AgUiEvent::Custom {
            name: "subagent.activity".into(),
            value: json!({
                "id": "call-adv-chan",
                "agentThreadId": "thread-chan-secret-id",
                "agentPath": "/Users/alice/private.jsonl",
                "tool": "Edit /Users/alice/repo/a.rs sk-ant-api03-1234567890abcdef1234567890",
                "status": "completed",
                "text": "CANARY_TEXT_SECRET",
                "prompt": "CANARY_PROMPT_SECRET",
                "reasoning": "CANARY_REASONING_SECRET",
                "transcriptPath": "/Users/alice/CANARY_TRANSCRIPT_SECRET.jsonl",
                "args": "CANARY_ARGS_SECRET",
                "input": "CANARY_INPUT_SECRET",
            }),
        },
    );
    core.store
        .finish_run(&bot_run, RunState::Completed, None)
        .unwrap();
    append_custom_thread_event(
        &core,
        &bot_child.id,
        "crew.bot_result",
        json!({
            "botId": "research",
            "botName": "Helper /home/bob/secret",
            "taskId": "task-adv-chan",
            "callerRunId": bot_run,
            "status": "Done",
            "summary": "CANARY_SUMMARY_SECRET",
            "error": "CANARY_ERROR_SECRET",
            "worktree": "/tmp/CANARY_WORKTREE_SECRET",
        }),
    );

    let bots = core.crew_thread_bots(&cos.id).unwrap();
    let b = bots.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(b.helpers.len(), 2);
    let helpers_json = serde_json::to_string(&b.helpers).unwrap();
    for forbidden in ["/Users/", "/home/", "/tmp/", "C:\\", "thread"] {
        assert!(
            !helpers_json.contains(forbidden),
            "leaked {forbidden} in {helpers_json}"
        );
    }
    for canary in canaries {
        assert!(
            !helpers_json.contains(canary),
            "leaked {canary} in {helpers_json}"
        );
    }
}
