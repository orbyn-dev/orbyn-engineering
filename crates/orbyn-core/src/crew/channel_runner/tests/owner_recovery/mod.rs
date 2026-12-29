//! Order 3 Slice 2 restart/checkpoint/fallback-route recovery tests (channel + solo paths).

mod fallback;
mod notices;
use super::*;

use std::collections::BTreeMap;

use orbyn_contracts::RunState;
use orbyn_contracts::{BotEffort, BotQueueItem, CheckpointStatus, ModelInfo, ReplaySafetyClass};
use serde_json::json;

use crate::store::Admission;

fn config(dir: &TempDir) -> CoreConfig {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config
}

fn model(name: &str) -> ModelInfo {
    ModelInfo {
        id: name.into(),
        label: name.into(),
        description: None,
        is_default: true,
        custom: false,
        options: Vec::new(),
        input_modalities: vec!["text".into()],
        context_window: None,
        supports_tools: None,
        upgrade: None,
    }
}

/// Opens a fresh Core over the same data dir and registers the stand-in engine the way the
/// daemon would before `run_lifecycle` calls `continue_interrupted`.
fn open(dir: &TempDir) -> Arc<Core> {
    let core = Arc::new(Core::open(config(dir)).unwrap());
    register_stub_engine(&core, "alpha", vec![model("alpha-big")]);
    core.runs.ensure_crew_bound(&core);
    core
}

fn add_project(core: &Core, dir: &TempDir, trusted: bool) -> (String, String) {
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    if trusted {
        core.store.trust_project(&project.id, "tester").unwrap();
    }
    (project.id, path)
}

fn add_thread(
    core: &Core,
    project: &str,
    cwd: &str,
    title: &str,
    parent: Option<&str>,
    relation: Option<&str>,
) -> String {
    core.store
        .create_thread(NewThread {
            project_id: project.to_owned(),
            title: title.to_owned(),
            engine: "alpha".into(),
            model: None,
            cwd: cwd.to_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: parent.map(str::to_owned),
            relation: relation.map(str::to_owned),
            scratch: false,
        })
        .unwrap()
        .id
}

fn interrupt(core: &Core, thread: &str) -> String {
    let run = core
        .store
        .admit_run(Admission {
            thread_id: thread,
            prompt: "work",
            actor: "tester",
        })
        .unwrap();
    core.store.mark_starting(&run.id).unwrap();
    core.store.mark_running(&run.id).unwrap();
    run.id
}

fn recover_events(core: &Core, thread: &str) -> Vec<serde_json::Value> {
    core.store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom { name, value } if name == "context.recovery" => Some(value),
            _ => None,
        })
        .collect()
}

fn recover_codes(core: &Core, thread: &str) -> Vec<String> {
    recover_events(core, thread)
        .iter()
        .map(|event| event["code"].as_str().unwrap().to_owned())
        .collect()
}

fn queue_item(parent: &str, project: &str, bot: &str, task: &str) -> BotQueueItem {
    BotQueueItem {
        task_id: task.into(),
        thread_id: parent.into(),
        project_id: project.into(),
        bot_id: bot.into(),
        prompt: "queued work".into(),
        cursor: 0,
        owned_paths: Vec::new(),
        worktree_path: None,
        is_writer: false,
        depth: 0,
        origin: Default::default(),
        batch_run_id: None,
        provider: None,
        model: None,
        effort: None,
        enqueued_at: "2026-12-18T00:00:00Z".into(),
    }
}

fn enable_continuation(core: &Core, project: &str) {
    core.set_preferences(
        Some(project),
        &BTreeMap::from([("continue_threads_after_update".into(), json!(true))]),
    )
    .unwrap();
}

fn save_roster(core: &Core, project: &str) {
    let bot = test_bot(BotEffort::Medium);
    let mut profile = test_profile(project, bot.clone());
    let mut reviewer = bot;
    reviewer.id = "reviewer".into();
    reviewer.name = "Reviewer".into();
    profile.roster.push(reviewer);
    core.store
        .save_project_crew_profile(&profile, "tester")
        .unwrap();
}

#[tokio::test]
async fn restart_pauses_a_channel_bot_child_with_a_checkpoint_and_keeps_queued_items() {
    let dir = TempDir::new();
    let first = open(&dir);
    let (project, cwd) = add_project(&first, &dir, true);
    enable_continuation(&first, &project);
    save_roster(&first, &project);
    let parent = add_thread(&first, &project, &cwd, "chief", None, None);
    let child = add_thread(
        &first,
        &project,
        &cwd,
        "Crew @builder",
        Some(&parent),
        Some("subagent"),
    );
    let run = interrupt(&first, &child);
    first
        .store
        .note_thread_event(
            &child,
            "context.injection",
            json!({"schema": 1, "task": "task-restart-1", "engine": "alpha", "attempt": run}),
        )
        .unwrap();
    first
        .store
        .enqueue_crew_bot_queue_item(&queue_item(&parent, &project, "reviewer", "task-queued-2"))
        .unwrap();
    drop(first);

    let restarted = open(&dir);
    assert!(
        restarted.recovery.interrupted_threads.contains(&child),
        "the interrupted channel child is recovered"
    );
    restarted.continue_interrupted();

    // No generic continuation, no replay: the interrupted run and queued item stay untouched.
    assert_eq!(restarted.store.run_count(&child).unwrap(), 1);
    assert_eq!(
        restarted.store.run(&run).unwrap().state,
        RunState::Interrupted
    );
    assert!(restarted.store.thread(&child).unwrap().active_run.is_none());
    let queued = restarted.store.list_crew_bot_queue_items().unwrap();
    assert_eq!(queued.len(), 1, "queued work is preserved");
    assert_eq!(queued[0].task_id, "task-queued-2");

    // The durable PausedForOwner checkpoint carries the durable facts and unknown replay safety.
    let checkpoints = restarted
        .store
        .list_crew_worker_checkpoints(&project)
        .unwrap();
    assert_eq!(checkpoints.len(), 1);
    let checkpoint = &checkpoints[0];
    assert_eq!(checkpoint.project_id, project);
    assert_eq!(checkpoint.run_id, run);
    assert_eq!(checkpoint.bot_id, "builder");
    assert_eq!(checkpoint.thread_id.as_deref(), Some(child.as_str()));
    assert_eq!(checkpoint.status, CheckpointStatus::PausedForOwner);
    assert_eq!(checkpoint.replay_safety, ReplaySafetyClass::Unknown);
    assert_eq!(
        checkpoint.interruption_reason.as_deref(),
        Some("restart_interrupted")
    );
    assert_eq!(checkpoint.checkpoint_ref.as_deref(), Some("task-restart-1"));
    assert!(checkpoint.objective.contains("task-restart-1"));

    let events = recover_events(&restarted, &child);
    let codes = recover_codes(&restarted, &child);
    assert_eq!(
        codes,
        vec!["owner_selected", "restart_interrupted", "checkpoint_saved"],
        "{events:?}"
    );
    let interrupted = &events[1];
    let saved = &events[2];
    assert_eq!(interrupted["checkpointId"], checkpoint.id);
    assert_eq!(saved["checkpointId"], checkpoint.id);
    assert_eq!(saved["generation"], format!("fresh:alpha:{run}"));
    assert_eq!(saved["run"], serde_json::Value::Null);

    // The session view notices the paused recovery without touching it.
    let view = restarted.crew_thread_session(&parent).await.unwrap();
    let notice = view
        .notices
        .iter()
        .find(|notice| notice.code == "worker_restart_paused")
        .unwrap_or_else(|| panic!("missing restart notice: {:?}", view.notices));
    assert_eq!(notice.tone, "warning");
    assert_eq!(notice.worker_thread_id.as_deref(), Some(child.as_str()));
}

#[tokio::test]
async fn restart_never_auto_restores_private_history() {
    let dir = TempDir::new();
    let first = open(&dir);
    let (project, cwd) = add_project(&first, &dir, true);
    enable_continuation(&first, &project);
    save_roster(&first, &project);
    let parent = add_thread(&first, &project, &cwd, "chief", None, None);
    let child = add_thread(
        &first,
        &project,
        &cwd,
        "Crew @builder",
        Some(&parent),
        Some("subagent"),
    );
    let run = interrupt(&first, &child);
    first
        .store
        .note_thread_event(&child, "context.compacted", json!({"trigger": "auto"}))
        .unwrap();
    let seq = first
        .store
        .latest_custom_event_seq(&child, "context.compacted")
        .unwrap()
        .unwrap();
    first
        .store
        .note_thread_event(
            &child,
            "crew.context_restore",
            json!({
                "state": "requested",
                "episode": format!("compaction:{seq}"),
                "selection_id": "sel-1",
                "actor": "person",
                "item_count": 0,
                "bytes": 0,
                "items": []
            }),
        )
        .unwrap();
    drop(first);

    let restarted = open(&dir);
    restarted.continue_interrupted();
    let codes = recover_codes(&restarted, &child);
    assert_eq!(
        codes,
        vec![
            "owner_selected",
            "restart_interrupted",
            "checkpoint_saved",
            "private_history_not_restored"
        ],
        "{codes:?}"
    );
    let private = recover_events(&restarted, &child).pop().unwrap();
    assert_eq!(private["episode"], format!("compaction:{seq}"));
    // The pending selection is left for explicit action: no applied restore event exists.
    let events = restarted.store.thread_event_tail(&child, 5_000).unwrap();
    assert!(
        !events.iter().any(|row| matches!(
            &row.event,
            AgUiEvent::Custom { name, value }
                if name == "crew.context_restore" && value["state"] == "applied"
        )),
        "restart must not apply a recorded-context selection"
    );
    let checkpoints = restarted
        .store
        .list_crew_worker_checkpoints(&project)
        .unwrap();
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].run_id, run);
    let view = restarted.crew_thread_session(&parent).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "worker_private_history_not_restored"),
        "{:?}",
        view.notices
    );
}

#[tokio::test]
async fn restart_blocks_recovery_when_project_trust_is_closed() {
    let dir = TempDir::new();
    let first = open(&dir);
    let (project, cwd) = add_project(&first, &dir, true);
    enable_continuation(&first, &project);
    let parent = add_thread(&first, &project, &cwd, "chief", None, None);
    let child = add_thread(
        &first,
        &project,
        &cwd,
        "Crew @builder",
        Some(&parent),
        Some("subagent"),
    );
    let run = interrupt(&first, &child);
    // Close project trust after the durable facts exist, as a revoked grant would.
    first.store.untrust_project_for_test(&project);
    drop(first);

    let restarted = open(&dir);
    restarted.continue_interrupted();
    let codes = recover_codes(&restarted, &child);
    assert_eq!(
        codes,
        vec![
            "owner_selected",
            "restart_interrupted",
            "checkpoint_unavailable",
            "grant_revoked"
        ],
        "closed trust records the blocked restart and names the unavailable checkpoint: {codes:?}"
    );
    assert!(!codes.iter().any(|code| code == "checkpoint_saved"));
    assert!(!codes.iter().any(|code| code == "restart_reconciled"));
    assert_eq!(restarted.store.run_count(&child).unwrap(), 1);
    assert_eq!(
        restarted.store.run(&run).unwrap().state,
        RunState::Interrupted
    );
    let raw: i64 = restarted
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_worker_checkpoints WHERE project_id = ?1",
            [&project],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(raw, 0, "no checkpoint is written under closed trust");
}

#[tokio::test]
async fn solo_restart_keeps_bounded_continuation_and_records_closed_codes() {
    let dir = TempDir::new();
    let first = open(&dir);
    // A continuation admits a run, so the workspace and project are set up like a real daemon.
    let library = crate::testing::library(&dir.path().join("library"));
    first
        .workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = first.new_project("project", false, None).await.unwrap();
    first.store.trust_project(&project.id, "tester").unwrap();
    enable_continuation(&first, &project.id);
    let cwd = project.path.clone();
    let clean = add_thread(&first, &project.id, &cwd, "clean", None, None);
    let uncertain = add_thread(&first, &project.id, &cwd, "uncertain", None, None);
    let clean_run = interrupt(&first, &clean);
    let uncertain_run = interrupt(&first, &uncertain);
    first
        .store
        .append_run_event(
            &uncertain_run,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-write".into(),
                tool_call_name: "Write".into(),
            },
        )
        .unwrap();
    drop(first);

    let restarted = open(&dir);
    assert!(restarted.recovery.uncertain_threads.contains(&uncertain));
    restarted.continue_interrupted();

    assert_eq!(
        restarted.store.run_count(&clean).unwrap(),
        2,
        "codes={:?} events={:?}",
        recover_codes(&restarted, &clean),
        recover_events(&restarted, &clean)
    );
    assert_eq!(
        recover_codes(&restarted, &clean),
        vec![
            "owner_selected",
            "restart_interrupted",
            "restart_reconciled"
        ],
        "{:?}",
        recover_events(&restarted, &clean)
    );
    let clean_events = recover_events(&restarted, &clean);
    assert_eq!(
        clean_events[1]["generation"],
        format!("thread:alpha:{clean}")
    );

    assert_eq!(restarted.store.run_count(&uncertain).unwrap(), 1);
    assert_eq!(
        restarted.store.run(&uncertain_run).unwrap().state,
        RunState::Interrupted
    );
    assert_eq!(
        recover_codes(&restarted, &uncertain),
        vec!["owner_selected", "write_outcome_unknown"],
        "{:?}",
        recover_events(&restarted, &uncertain)
    );
    assert_eq!(
        restarted.store.run(&clean_run).unwrap().state,
        RunState::Interrupted
    );
}
