//! Restart recovery: one automatic resume, then a held `needs_person` crash-loop state with the last
//! durable progress; unknown writes are surfaced first and block a resume; another task is untouched.

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, CreateThread, CrewHash, CrewId, CrewMember, CrewObject, CrewTimestamp, CrewToken,
    ModelSelection, NeedsYouKind, PermissionMode, WorkspaceSetup,
};
use rusqlite::params;
use serde_json::json;

use crate::crew::Stamper;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, World, brief, key, world};
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

/// An idle worker thread in the lead's project, as a restart leaves one.
async fn idle_thread(w: &World, title: &str) -> String {
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    w.core
        .create_thread(CreateThread {
            project_id: Some(project),
            engine: "alpha".into(),
            model: None,
            title: Some(title.to_owned()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id
}

/// A `running` task with a worker and nothing active: what a restart leaves behind.
async fn dead_task(w: &World, member: &str, minutes: u32) -> (String, String) {
    let s = stamper();
    let draft = brief(json!({
        "outcome": format!("Resume after a restart ({member})."),
        "files": [],
        "budget": { "turns": 20, "minutes": minutes },
    }));
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, &crate::util::new_id())
        .unwrap();
    // The lead that resumes the task leads its crew; the direct fixture names it as the crew.
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET crew_id = ?2 WHERE id = ?1",
            params![task.id, w.lead],
        )
        .unwrap();
    w.core
        .store
        .add_crew_run(&task.id, &w.lead, member)
        .unwrap();
    let thread = idle_thread(w, "worker").await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(&task.id, &thread, &cwd, None)
        .unwrap();
    for step in ["routed", "running"] {
        w.core.store.move_crew_task(&task.id, step, None).unwrap();
    }
    (task.id, thread)
}

fn audits(w: &World, task: &str, action: &str) -> Vec<orbyn_contracts::AuditEvent> {
    let mut rows: Vec<_> = w
        .core
        .store
        .list_audit(None, 1000)
        .unwrap()
        .into_iter()
        .filter(|row| row.target == task && row.action == action)
        .collect();
    rows.sort_by_key(|row| row.id);
    rows
}

/// The lead binding `crew_resume` takes, for a task this lead leads.
fn lead_binding(w: &World) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: "run-seam".into(),
            thread_id: w.lead.clone(),
            project_id: w.core.store.thread(&w.lead).unwrap().project_id,
            engine: "alpha".into(),
            family: "alpha".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

/// Drives the task through its one automatic resume and then the crash-loop hold.
async fn hold_after_second_death(w: &World, id: &str, first: &str, label: &str) -> String {
    w.until("the first resume starts", |w| !w.sent_to(first).is_empty())
        .await;
    let second = idle_thread(w, label).await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(id, &second, &cwd, None)
        .unwrap();
    w.core.recover_crew_tasks().await;
    second
}

#[tokio::test]
async fn a_held_crash_loop_resumes_only_manually_and_holds_again() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first) = dead_task(&w, "worker-loop", 30).await;
    w.core.recover_crew_tasks().await;
    assert_eq!(w.task(&id).state, "running");
    let second = hold_after_second_death(&w, &id, &first, "worker-loop-2").await;
    assert_eq!(w.task(&id).state, "needs_person");
    assert_eq!(audits(&w, &id, "crew.task.restart_stopped").len(), 1);

    // The lead's explicit resume takes the same held attempt back to running; it is not an automatic resume.
    let answer = w
        .core
        .crew_resume_tool(&lead_binding(&w), &json!({ "task": id }))
        .await
        .unwrap();
    assert_eq!(answer["state"], "running");
    assert_eq!(answer["task"], id);
    assert_eq!(w.core.store.crew_run(&id).unwrap().unwrap().resume_count, 1);
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);

    // Another death after the manual resume is held again, with a higher interruption count and no new auto-resume.
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    let third = idle_thread(&w, "worker-loop-3").await;
    w.core
        .store
        .set_crew_worker(&id, &third, &cwd, None)
        .unwrap();
    w.core.recover_crew_tasks().await;
    assert_eq!(w.task(&id).state, "needs_person");
    let held = audits(&w, &id, "crew.task.restart_stopped");
    assert_eq!(held.len(), 2);
    assert_eq!(held[1].detail["interruptions"], 3);
    assert_eq!(held[1].detail["held"], "needs_person");
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(run.resume_count, 1, "no further automatic resume was spent");
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);
    assert!(
        w.sent_to(&third).is_empty(),
        "no automatic prompt on the third death"
    );
    assert!(
        w.sent_to(&second).len() <= 2,
        "the second worker got the auto and manual prompts only"
    );
}

#[tokio::test]
async fn a_held_task_shows_the_last_durable_progress_it_actually_had() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first) = dead_task(&w, "worker-progress", 30).await;
    let task = w.task(&id);
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    // A worker report and a checkpoint request are the durable progress this task really had.
    let s = Stamper {
        crew_id: CrewId::new(task.crew_id.clone()).unwrap(),
        engine: CrewToken::new("alpha").unwrap(),
        member: CrewMember::new(run.member.clone()).unwrap(),
        now: CrewTimestamp::new("2026-12-17T09:00:00Z").unwrap(),
    };
    let report = s
        .report(
            &json!({ "summary": "Focus order updated in settings." }),
            &CrewId::new(task.run_id.clone()).unwrap(),
            &CrewHash::new(task.id.clone()).unwrap(),
        )
        .unwrap();
    w.core
        .store
        .add_crew_object(&id, &CrewObject::Report(report))
        .unwrap();
    let lead = w.core.store.thread(&w.lead).unwrap();
    w.core
        .store
        .record_crew_checkpoint_request(&crate::store::NewCrewCheckpointRequest {
            parent_thread_id: &w.lead,
            project_id: &lead.project_id,
            goal_id: Some("goal-progress"),
            step_id: Some("step-progress"),
            task_id: &id,
            bot_id: "worker-progress",
            worker_thread_id: &first,
            episode_key: "episode-progress",
            episode_kind: "stuck_quiet",
            note: Some("Where is the keyboard fixture?"),
            requested_by: "chief",
            event_marker: 0,
        })
        .unwrap();

    w.core.recover_crew_tasks().await;
    hold_after_second_death(&w, &id, &first, "worker-progress-2").await;

    let held = audits(&w, &id, "crew.task.restart_stopped");
    assert_eq!(held.len(), 1);
    let progress = &held[0].detail["last_progress"];
    assert_eq!(progress["state"], "running");
    assert_eq!(progress["attempts"], 2);
    assert_eq!(progress["last_report"], "Focus order updated in settings.");
    assert_eq!(progress["checkpoint"]["state"], "requested");
    assert_eq!(
        progress["checkpoint"]["note"],
        serde_json::Value::Null,
        "the checkpoint note is not copied into progress"
    );
    assert!(progress["last_event_at"].is_string());

    let reason = w
        .core
        .crew_needs_you()
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == id)
        .and_then(|item| item.reason)
        .expect("the held task's reason");
    assert!(
        reason.contains("Last durable progress: Focus order updated in settings. (2 attempts)."),
        "{reason}"
    );
    assert!(reason.ends_with("Resume is manual."), "{reason}");
    assert!(reason.chars().count() <= 160, "one bounded line: {reason}");
}

#[tokio::test]
async fn with_no_report_the_held_reason_invents_no_progress() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first) = dead_task(&w, "worker-noreport", 30).await;
    w.core.recover_crew_tasks().await;
    hold_after_second_death(&w, &id, &first, "worker-noreport-2").await;

    let held = audits(&w, &id, "crew.task.restart_stopped");
    let progress = &held[0].detail["last_progress"];
    assert_eq!(progress["attempts"], 2);
    assert!(
        progress.get("last_report").is_none(),
        "no report was invented"
    );
    assert!(
        progress.get("checkpoint").is_none(),
        "no checkpoint was invented"
    );
    let reason = w
        .core
        .crew_needs_you()
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == id)
        .and_then(|item| item.reason)
        .expect("the held task's reason");
    assert!(
        reason.contains("Last durable progress: 2 attempts recorded; no report yet."),
        "{reason}"
    );
    assert!(!reason.contains("Focus order"), "{reason}");
}

#[tokio::test]
async fn one_tasks_crash_loop_does_not_leak_to_another() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (a, first) = dead_task(&w, "worker-a", 30).await;
    w.core.recover_crew_tasks().await;
    hold_after_second_death(&w, &a, &first, "worker-a-2").await;
    assert_eq!(w.task(&a).state, "needs_person");

    // A different task resumes normally after the same kind of restart; A's hold and counts stay A's.
    let (b, _) = dead_task(&w, "worker-b", 30).await;
    w.core.recover_crew_tasks().await;
    assert_eq!(
        w.task(&b).state,
        "running",
        "B auto-resumes once while A stays held"
    );
    assert_eq!(w.task(&a).state, "needs_person");
    let run_b = w.core.store.crew_run(&b).unwrap().unwrap();
    assert_eq!((run_b.resume_count, run_b.attempts), (1, 1));
    assert_eq!(audits(&w, &b, "crew.task.resumed").len(), 1);
    assert!(audits(&w, &b, "crew.task.restart_stopped").is_empty());
    assert_eq!(audits(&w, &a, "crew.task.resumed").len(), 1);
    assert_eq!(audits(&w, &a, "crew.task.restart_stopped").len(), 1);
    assert_eq!(
        audits(&w, &a, "crew.task.restart_stopped")[0].detail["interruptions"],
        2
    );
    let items = w.core.crew_needs_you().unwrap().items;
    assert!(items.iter().any(|item| item.id == a));
    assert!(items.iter().all(|item| item.id != b));
}

#[tokio::test]
async fn unknown_writes_with_a_pending_write_hold_the_task_and_refuse_resume() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let root = crate::testing::library(&dir.path().join("library"));
    let make_config = || {
        let mut config = crate::CoreConfig::new(data.clone(), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config.engines.lookup_latest = false;
        config.engines.update_timeout = std::time::Duration::from_secs(30);
        config
    };
    let (task, lead, worker, other_task, reopened) = {
        let first = Arc::new(crate::app::Core::open(make_config()).unwrap());
        first
            .workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let project = first.new_project("project", false, None).await.unwrap();
        first.store.trust_project(&project.id, "t").unwrap();
        let lead = first
            .create_thread(CreateThread {
                project_id: Some(project.id.clone()),
                engine: "codex".into(),
                model: None,
                title: Some("lead".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: Default::default(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        let worker = first
            .create_thread(CreateThread {
                project_id: Some(project.id.clone()),
                engine: "codex".into(),
                model: None,
                title: Some("worker".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: Default::default(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        let other = first
            .create_thread(CreateThread {
                project_id: Some(project.id),
                engine: "codex".into(),
                model: None,
                title: Some("other-worker".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: Default::default(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        let s = stamper();
        let draft = brief(json!({
            "outcome": "Write the pending file.",
            "files": [],
            "budget": { "turns": 20, "minutes": 30 },
        }));
        let b = s.brief(&draft).unwrap();
        let answer_key = s.answer_key(&key(), &b.id).unwrap();
        let task = first
            .store
            .create_crew_task(&b, &answer_key, &crate::util::new_id())
            .unwrap();
        first
            .store
            .writer_for_test()
            .execute(
                "UPDATE crew_tasks SET crew_id = ?2 WHERE id = ?1",
                params![task.id, lead.id],
            )
            .unwrap();
        first
            .store
            .add_crew_run(&task.id, &lead.id, "worker-uncertain")
            .unwrap();
        first
            .store
            .set_crew_worker(&task.id, &worker.id, &lead.cwd, None)
            .unwrap();
        for step in ["routed", "running"] {
            first.store.move_crew_task(&task.id, step, None).unwrap();
        }
        std::fs::create_dir_all(std::path::Path::new(&lead.cwd).join("src")).unwrap();
        std::fs::write(
            std::path::Path::new(&lead.cwd).join("src/pending.ts"),
            "export const pending = 1;\n",
        )
        .unwrap();
        let active_run = first
            .store
            .admit_run(crate::store::Admission {
                thread_id: &worker.id,
                prompt: "write the pending file",
                actor: "system:crew",
            })
            .unwrap();
        first.store.mark_starting(&active_run.id).unwrap();
        first.store.mark_running(&active_run.id).unwrap();
        first
            .store
            .append_run_event(
                &active_run.id,
                &AgUiEvent::ToolCallStart {
                    tool_call_id: "tc-write".into(),
                    tool_call_name: "write_file".into(),
                },
            )
            .unwrap();
        first
            .store
            .enqueue(
                &worker.id,
                "stale resume brief",
                &[],
                &ModelSelection::default(),
            )
            .unwrap();
        let b_draft = brief(json!({
            "outcome": "Unrelated builder.",
            "files": [],
            "budget": { "turns": 20, "minutes": 30 },
        }));
        let b2 = s.brief(&b_draft).unwrap();
        let b_key = s.answer_key(&key(), &b2.id).unwrap();
        let other_task = first
            .store
            .create_crew_task(&b2, &b_key, &crate::util::new_id())
            .unwrap();
        first
            .store
            .writer_for_test()
            .execute(
                "UPDATE crew_tasks SET crew_id = ?2 WHERE id = ?1",
                params![other_task.id, lead.id],
            )
            .unwrap();
        first
            .store
            .add_crew_run(&other_task.id, &lead.id, "worker-other")
            .unwrap();
        first
            .store
            .set_crew_worker(&other_task.id, &other.id, &lead.cwd, None)
            .unwrap();
        for step in ["routed", "running"] {
            first
                .store
                .move_crew_task(&other_task.id, step, None)
                .unwrap();
        }
        drop(first);
        let reopened = Arc::new(crate::app::Core::open(make_config()).unwrap());
        (task.id, lead.id, worker.id, other_task.id, reopened)
    };

    assert!(
        reopened.recovery.uncertain_threads.contains(&worker),
        "startup recovery must flag the worker thread as uncertain"
    );
    reopened.recover_crew_tasks().await;

    let held = reopened.store.crew_task(&task).unwrap().unwrap();
    assert_eq!(
        held.state, "needs_person",
        "unknown writes hold the task, never auto-resume it"
    );
    assert_eq!(
        (held.stop_reason.as_deref(), held.stop_detail.as_deref()),
        (None, None)
    );
    let rows = reopened.store.list_audit(None, 1000).unwrap();
    let stop: Vec<_> = rows
        .iter()
        .filter(|row| row.target == task && row.action == "crew.task.restart_stopped")
        .collect();
    assert_eq!(stop.len(), 1);
    assert_eq!(stop[0].detail["why"], "uncertain_tool_effects");
    assert_eq!(stop[0].detail["held"], "needs_person");
    assert_eq!(stop[0].detail["unknown_writes"], true);
    assert_eq!(stop[0].detail["interruptions"], 1);
    assert_eq!(stop[0].detail["last_progress"]["state"], "running");
    assert_eq!(stop[0].detail["last_progress"]["attempts"], 1);
    assert!(
        reopened.store.list_queue(&worker).unwrap().is_empty(),
        "the stranded resume brief was cleared, not sent"
    );
    // The pending write is preserved as it was; nothing resumed or overwrote it.
    let lead_thread = reopened.store.thread(&lead).unwrap();
    let pending = std::path::Path::new(&lead_thread.cwd).join("src/pending.ts");
    assert_eq!(
        std::fs::read_to_string(&pending).unwrap(),
        "export const pending = 1;\n"
    );
    // No new run was admitted on the uncertain worker.
    assert_eq!(reopened.store.run_count(&worker).unwrap(), 1);

    // A held unknown-writes task is refused a resume, with the reason; it stays held and nothing is sent.
    let binding = McpBinding {
        scope: RunScope {
            run_id: "run-seam".into(),
            thread_id: lead.clone(),
            project_id: lead_thread.project_id.clone(),
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let refused = reopened
        .crew_resume_tool(&binding, &json!({ "task": task }))
        .await
        .unwrap_err();
    assert!(
        format!("{refused:?}").contains("unknown writes"),
        "{refused:?}"
    );
    assert_eq!(
        reopened.store.crew_task(&task).unwrap().unwrap().state,
        "needs_person"
    );
    assert!(reopened.store.list_queue(&worker).unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(&pending).unwrap(),
        "export const pending = 1;\n"
    );

    // The other builder is unaffected: it auto-resumes once, with its own audit only.
    let other = reopened.store.crew_task(&other_task).unwrap().unwrap();
    assert_eq!(other.state, "running", "the unrelated builder resumes once");
    let other_run = reopened.store.crew_run(&other_task).unwrap().unwrap();
    assert_eq!((other_run.resume_count, other_run.attempts), (1, 1));
    let other_rows: Vec<_> = rows
        .iter()
        .filter(|row| row.target == other_task && row.action == "crew.task.resumed")
        .collect();
    assert_eq!(other_rows.len(), 1);
    assert!(
        other_rows[0].detail["last_progress"]["state"].is_string(),
        "the other task's resume row carries its own durable progress"
    );
    assert!(
        rows.iter()
            .filter(|row| row.target == other_task && row.action == "crew.task.restart_stopped")
            .count()
            == 0,
        "an uncertain task's hold never leaks into another task's rows"
    );

    // The needs-you row carries the unknown-writes reason, one bounded line.
    let items = reopened.crew_needs_you().unwrap().items;
    let item = items
        .iter()
        .find(|item| item.id == task)
        .expect("the held task's needs-you row");
    assert_eq!(item.kind, NeedsYouKind::TaskNeedsPerson);
    let reason = item.reason.as_deref().unwrap_or_default();
    assert!(
        reason.starts_with(
            "Unknown writes; automatic resume paused. Reconcile the worktree before resuming."
        ),
        "{reason}"
    );
    assert!(reason.chars().count() <= 160, "one bounded line: {reason}");
}
