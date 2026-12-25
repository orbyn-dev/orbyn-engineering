use super::*;
use std::sync::{Arc, Barrier};
fn channel_fixture() -> (Arc<Core>, TempDir, String, String, String) {
    let dir = TempDir::new();
    let (core, project_id) = open_core(&dir);
    let core = Arc::new(core);
    let cwd = dir.path().to_string_lossy().into_owned();
    let make = |title: &str, parent: Option<String>, relation: Option<&str>| {
        core.store
            .create_thread(NewThread {
                project_id: project_id.clone(),
                title: title.into(),
                engine: "alpha".into(),
                model: None,
                cwd: cwd.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: parent,
                relation: relation.map(str::to_owned),
                scratch: false,
            })
            .unwrap()
            .id
    };
    let parent = make("chief", None, None);
    let child = make("Crew @builder", Some(parent.clone()), Some("subagent"));
    let mut profile = ProjectCrewProfile::unconfigured(&project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = vec![CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        provider: "alpha".into(),
        model: "alpha-big".into(),
        enabled: true,
        ..Default::default()
    }];
    core.store
        .save_project_crew_profile(&profile, "tester")
        .unwrap();
    (core, dir, project_id, parent, child)
}
fn paused_request(child: &str, task: &str, remaining_tasks: Vec<String>) -> SaveCheckpointRequest {
    SaveCheckpointRequest {
        run_id: "run-1".into(),
        bot_id: "builder".into(),
        thread_id: Some(child.into()),
        objective: "Finish the interrupted work".into(),
        completed_steps: vec![],
        changed_files: vec![],
        assumptions: vec![],
        remaining_tasks,
        verified_evidence: vec![],
        checkpoint_ref: Some(task.into()),
        replay_safety: ReplaySafetyClass::Unknown,
        interruption_reason: None,
        status: Some(CheckpointStatus::PausedForOwner),
    }
}
#[test]
fn checkpoint_fields_are_real_and_resume_enqueues_the_interrupted_bot_task() {
    let (core, _dir, project_id, parent, child) = channel_fixture();
    core.store
        .append_thread_event(
            &child,
            &AgUiEvent::ActivitySnapshot {
                message_id: "plan".into(),
                activity_type: "plan".into(),
                content: serde_json::json!([
                    {"title": "Inspect the issue", "status": "completed"},
                    {"title": "Write the fix", "status": "in_progress"},
                    {"title": "Run the tests", "status": "completed"}
                ]),
                replace: None,
            },
        )
        .unwrap();
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &child,
            prompt: "work",
            actor: "tester",
        })
        .unwrap();
    core.store.mark_starting(&run.id).unwrap();
    core.store.mark_running(&run.id).unwrap();
    core.store
        .record_change(
            &run.id,
            "src/export.rs",
            Snapshot::Stored(b"one".to_vec()),
            false,
            (100, 1_000_000),
        )
        .unwrap();
    core.store
        .record_change(
            &run.id,
            "src/export.rs",
            Snapshot::Stored(b"two".to_vec()),
            true,
            (100, 1_000_000),
        )
        .unwrap();
    core.save_interrupted_bot(
        &project_id,
        "builder",
        "task-1",
        &child,
        &run.id,
        Some("2099-01-01T00:00:00Z".into()),
    )
    .unwrap();
    let state = core.crew_continuity_state(&project_id).unwrap();
    let saved = &state.checkpoints[0];
    assert_eq!(
        saved.completed_steps,
        vec!["Inspect the issue", "Run the tests"]
    );
    assert_eq!(saved.changed_files, vec!["src/export.rs"]);
    assert!(saved.verified_evidence.is_empty());
    let resumed = core
        .crew_resume_worker_checkpoint(&project_id, &saved.id)
        .unwrap();
    assert_eq!(resumed.status, CheckpointStatus::Resumed);
    let queued = core.store.list_crew_bot_queue_items().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].task_id, "task-1");
    assert_eq!(queued[0].thread_id, parent);
    assert_eq!(queued[0].bot_id, "builder");
    assert!(queued[0].prompt.contains("checkpoint"));
    let again = core
        .crew_resume_worker_checkpoint(&project_id, &saved.id)
        .unwrap();
    assert_eq!(again.status, CheckpointStatus::Resumed);
    assert_eq!(core.store.list_crew_bot_queue_items().unwrap().len(), 1);
}

#[test]
fn concurrent_resume_enqueues_once() {
    let (core, _dir, project_id, parent, child) = channel_fixture();
    let cp = core
        .crew_save_worker_checkpoint(
            &project_id,
            paused_request(&child, "task-race", vec!["Finish".into()]),
        )
        .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let core = Arc::clone(&core);
        let barrier = Arc::clone(&barrier);
        let project_id = project_id.clone();
        let id = cp.id.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            core.crew_resume_worker_checkpoint(&project_id, &id)
                .unwrap()
                .status
        }));
    }
    for handle in handles {
        assert_eq!(handle.join().unwrap(), CheckpointStatus::Resumed);
    }
    let queued = core.store.list_crew_bot_queue_items().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].thread_id, parent);
}
#[test]
fn legacy_resumed_checkpoint_is_repaired_and_prompt_keeps_final_instruction() {
    let (core, _dir, project_id, parent, child) = channel_fixture();
    let remaining: Vec<String> = (0..20)
        .map(|index| format!("step {index} {}", "x".repeat(280)))
        .collect();
    let cp = core
        .crew_save_worker_checkpoint(
            &project_id,
            paused_request(&child, "task-legacy", remaining),
        )
        .unwrap();
    core.store
        .transition_crew_worker_checkpoint(
            &project_id,
            &cp.id,
            CheckpointStatus::Resumed,
            "checkpoint_resumed",
            "person",
        )
        .unwrap();
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    core.crew_resume_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    let queued = core.store.list_crew_bot_queue_items().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].thread_id, parent);
    assert!(queued[0].prompt.chars().count() <= 4_000);
    assert!(queued[0].prompt.ends_with("call crew_report when done."));
    core.crew_resume_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    assert_eq!(core.store.list_crew_bot_queue_items().unwrap().len(), 1);
}
#[test]
fn completed_resumed_work_is_not_enqueued_again() {
    let (core, _dir, project_id, _parent, child) = channel_fixture();
    let cp = core
        .crew_save_worker_checkpoint(
            &project_id,
            paused_request(&child, "task-done", vec!["Finish".into()]),
        )
        .unwrap();
    core.crew_resume_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    assert_eq!(core.store.list_crew_bot_queue_items().unwrap().len(), 1);
    core.store.remove_crew_bot_queue_item("task-done").unwrap();
    let again = core
        .crew_resume_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    assert_eq!(again.status, CheckpointStatus::Resumed);
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
}

#[test]
fn reconcile_channel_restart_uses_latest_run_for_changed_files_when_run_id_absent() {
    let (core, dir, project_id, _parent, child) = channel_fixture();
    let run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &child,
            prompt: "edit file",
            actor: "crew",
        })
        .unwrap();
    core.store
        .finish_run(&run.id, orbyn_contracts::RunState::Completed, None)
        .unwrap();
    // Record a changed file on `run.id` (NOT on `child` thread_id).
    rusqlite::Connection::open(dir.path().join("orbyn.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO run_file_changes (run_id, path, before_state, after_state, before_bytes, after_bytes, recorded_at)
             VALUES (?1, 'src/reconciled.rs', 'missing', 'present', NULL, X'61', '2026-01-01T00:00:00Z')",
            rusqlite::params![run.id],
        )
        .unwrap();

    assert!(core.reconcile_channel_restart(&child));
    let checkpoints = core
        .store
        .list_crew_worker_checkpoints(&project_id)
        .unwrap();
    let cp = checkpoints
        .iter()
        .find(|cp| cp.thread_id.as_deref() == Some(child.as_str()))
        .expect("restart checkpoint created");
    assert_eq!(cp.changed_files, vec!["src/reconciled.rs"]);
}
