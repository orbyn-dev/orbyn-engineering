//! Explicit deliverables: scope/workspace validation, verification-gated state derivation, and the
//! thin Chief command. A read never claims verification without recorded evidence.

use std::path::Path;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewGoalPlan, CrewGoalStep,
    CrewThreadMode, CrewWorkMode, PresentDeliverableRequest, ProjectCrewProfile,
    ProjectCrewProfileState, RemoveDeliverableRequest,
};
use serde_json::json;

use super::replay::{HEAD, arc, lighthouse};
use super::review::support::lead_binding;
use super::support::fake::stamper;
use super::support::harness::{Turn, World, brief, key};
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::crew::profile::ProjectCrewStore;
use crate::error::CoreError;
use crate::store::{Admission, Snapshot};

const ORIGINAL: &str = "export const focusOrder = ['first', 'then'];\n";
const CHANGED: &str = "export const focusOrder = ['second'];\n";

fn bot(id: &str, name: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.into(),
        name: name.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: provider.into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World) {
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    let profile = ProjectCrewProfile {
        project_id: project.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: vec!["echo configured-check".into()],
        detected_stack: Vec::new(),
        roster: vec![
            bot("builder", "Builder", CrewBotRole::Builder, "alpha"),
            bot("tester", "Tester", CrewBotRole::Tester, "codex"),
            bot("reviewer", "Reviewer", CrewBotRole::Reviewer, "codex"),
        ],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    ProjectCrewStore::new(w.core.store.clone())
        .save_profile(&project, profile, None, "test")
        .unwrap();
}

fn plan() -> CrewGoalPlan {
    let step = |id: &str, title: &str, kind: &str, deps: &[&str]| CrewGoalStep {
        id: id.into(),
        title: title.into(),
        kind: kind.into(),
        depends_on: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        ..Default::default()
    };
    CrewGoalPlan {
        objective: "Ship the shared controls".into(),
        acceptance: "The keyboard check and review pass on one revision.".into(),
        delivery: "patch".into(),
        steps: vec![
            step("w", "Shared controls", "work", &[]),
            step("c", "Keyboard check", "check", &["w"]),
            step("r", "Final readiness review", "review", &["c"]),
        ],
    }
}

/// One Crew attempt task, its worker thread and an open engine run for that worker.
fn attempt_task(w: &World, label: &str, write: &str) -> (String, String, String) {
    let s = stamper();
    let mut draft = brief(json!({ "outcome": format!("Work {label}.") }));
    draft["files"] = json!([{ "path": write, "mode": "write" }]);
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, &crate::util::new_id())
        .unwrap();
    let parent = w.core.store.thread(&w.lead).unwrap();
    let worker = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: format!("worker-{label}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id;
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &worker,
            prompt: "attempt turn",
            actor: "person",
        })
        .unwrap();
    w.core.store.mark_starting(&run.id).unwrap();
    w.core.store.mark_running(&run.id).unwrap();
    w.core.store.add_crew_run(&task.id, &w.lead, label).unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    (task.id, worker, run.id)
}

fn record(w: &World, run: &str, path: &str, content: &str) {
    let limits = (200, 32 * 1024 * 1024);
    w.core
        .store
        .record_change(run, path, Snapshot::Absent, false, limits)
        .unwrap();
    w.core
        .store
        .record_change(
            run,
            path,
            Snapshot::Stored(content.as_bytes().to_vec()),
            true,
            limits,
        )
        .unwrap();
}

fn write_file(repo: &Path, path: &str, content: &str) {
    let full = repo.join(path);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(full, content).unwrap();
}

fn claim(w: &World, goal: &str, step: &str, task: &str, bot: &str) {
    w.core
        .store
        .claim_crew_goal_step(&w.lead, goal, step, task, bot, bot, "Owns the step.")
        .unwrap();
}

fn start(w: &World, task: &str) {
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            task,
            Some("Started."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
}

fn verified_attempt(w: &World, task: &str) {
    w.core
        .store
        .mark_crew_goal_attempt(
            &w.lead,
            task,
            "succeeded",
            Some(&format!("Verified HEAD {HEAD}")),
        )
        .unwrap();
}

#[cfg(unix)]
fn link_outside(outside: &Path, link: &Path) {
    std::os::unix::fs::symlink(outside, link).unwrap();
}

#[cfg(windows)]
fn link_outside(outside: &Path, link: &Path) {
    std::os::windows::fs::symlink_file(outside, link).unwrap();
}

#[tokio::test]
async fn deliverables_are_scoped_gated_by_evidence_and_flag_changed_missing_moved() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    save_profile(&w);
    std::fs::create_dir_all(w.repo.join("src")).unwrap();
    std::fs::create_dir_all(w.repo.join("docs")).unwrap();
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, plan(), None)
        .unwrap();
    let (task_w, worker_w, run_w) = attempt_task(&w, "builder-step", "src/**");
    claim(&w, &goal.id, "w", &task_w, "U2");
    start(&w, &task_w);
    write_file(&w.repo, "src/controls.ts", ORIGINAL);
    record(&w, &run_w, "src/controls.ts", ORIGINAL);
    write_file(&w.repo, "docs/notes.md", "# Notes\n");
    record(&w, &run_w, "docs/notes.md", "# Notes\n");
    write_file(&w.repo, "other/outside.ts", "export {};\n");

    // Before the work attempt finishes, nothing can be presented.
    let unfinished = w.core.crew_present_deliverable(
        &w.lead,
        &PresentDeliverableRequest {
            task_id: task_w.clone(),
            path: "src/controls.ts".into(),
        },
    );
    assert!(matches!(unfinished, Err(CoreError::Invalid(_))));

    w.core
        .store
        .finish_crew_goal_writer(&w.lead, &task_w, HEAD, "Committed the controls.")
        .unwrap();

    // A file inside the declared write scope is presentable, and a recorded observed change
    // outside the scope is presentable too; an unobserved file outside scope is refused.
    let controls = w
        .core
        .crew_present_deliverable(
            &w.lead,
            &PresentDeliverableRequest {
                task_id: task_w.clone(),
                path: "src/controls.ts".into(),
            },
        )
        .unwrap();
    assert_eq!(controls.state, "presented");
    assert!(controls.evidence.is_none(), "no verification yet");
    assert_eq!(controls.producing_bot_id, "U2");
    assert_eq!(controls.producing_bot_name.as_deref(), Some("U2"));
    assert_eq!(controls.revision, HEAD);
    assert_eq!(controls.attempt_id, task_w);
    let original_digest = crate::util::sha256_hex(ORIGINAL.as_bytes());
    let changed_digest = crate::util::sha256_hex(CHANGED.as_bytes());
    assert_eq!(controls.digest, original_digest);
    assert_eq!(controls.size, ORIGINAL.len() as u64);
    assert_eq!(controls.selected_by, "person");
    let notes = w
        .core
        .crew_present_deliverable(
            &w.lead,
            &PresentDeliverableRequest {
                task_id: task_w.clone(),
                path: "docs/notes.md".into(),
            },
        )
        .unwrap();
    assert_eq!(notes.state, "presented");
    w.core
        .crew_remove_deliverable(
            &w.lead,
            &RemoveDeliverableRequest {
                path: "docs/notes.md".into(),
            },
        )
        .unwrap();
    // Removal is idempotent.
    w.core
        .crew_remove_deliverable(
            &w.lead,
            &RemoveDeliverableRequest {
                path: "docs/notes.md".into(),
            },
        )
        .unwrap();

    let refused = |path: &str| {
        w.core.crew_present_deliverable(
            &w.lead,
            &PresentDeliverableRequest {
                task_id: task_w.clone(),
                path: path.into(),
            },
        )
    };
    for bad in [
        "other/outside.ts",
        "src/../other/outside.ts",
        "/etc/passwd",
        "",
    ] {
        assert!(matches!(refused(bad), Err(CoreError::Invalid(_))), "{bad}");
    }
    let absolute = w.repo.join("src/controls.ts");
    assert!(matches!(
        refused(&absolute.to_string_lossy()),
        Err(CoreError::Invalid(_))
    ));

    // A symlink in the write scope that leaves the checkout is refused, never hashed.
    let outside = w.repo.parent().unwrap().join("deliverables-outside.txt");
    std::fs::write(&outside, ORIGINAL).unwrap();
    let escape = w.repo.join("src/escape.ts");
    link_outside(&outside, &escape);
    assert!(matches!(
        refused("src/escape.ts"),
        Err(CoreError::Invalid(_))
    ));
    // A child worker thread is not the parent conversation.
    let child = w.core.crew_present_deliverable(
        &worker_w,
        &PresentDeliverableRequest {
            task_id: task_w.clone(),
            path: "src/controls.ts".into(),
        },
    );
    assert!(matches!(child, Err(CoreError::Invalid(_))));
    // An unknown task fails closed.
    let unknown = w.core.crew_present_deliverable(
        &w.lead,
        &PresentDeliverableRequest {
            task_id: "missing-task".into(),
            path: "src/controls.ts".into(),
        },
    );
    assert!(matches!(unknown, Err(CoreError::NotFound(_))));

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.deliverables.len(), 1);
    assert_eq!(view.deliverables[0].path, "src/controls.ts");
    assert_eq!(view.deliverables[0].state, "presented");

    // Pass the check and the review on the same candidate revision: only now is the file verified.
    let (task_c, _, _) = attempt_task(&w, "tester-step", "src/**");
    claim(&w, &goal.id, "c", &task_c, "U4");
    start(&w, &task_c);
    verified_attempt(&w, &task_c);
    let (task_r, _, _) = attempt_task(&w, "reviewer-step", "src/**");
    claim(&w, &goal.id, "r", &task_r, "U5");
    start(&w, &task_r);
    verified_attempt(&w, &task_r);

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let row = &view.deliverables[0];
    assert_eq!(row.state, "verified");
    assert_eq!(
        row.evidence.as_deref(),
        Some("Keyboard check, Final readiness review")
    );
    assert!(row.last_seen_at.is_none());

    // Editing the file flags it changed, with the recorded digest kept and the current digest shown.
    write_file(&w.repo, "src/controls.ts", CHANGED);
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let row = &view.deliverables[0];
    assert_eq!(row.state, "changed");
    assert!(
        row.evidence.is_none(),
        "changed never claims the old verification"
    );
    assert_eq!(row.digest, original_digest);
    assert_eq!(row.current_digest.as_deref(), Some(changed_digest.as_str()));
    assert_eq!(row.current_size, Some(CHANGED.len() as u64));

    // Moving the original bytes to another observed path of the same task reads as moved.
    record(&w, &run_w, "docs/moved.ts", ORIGINAL);
    write_file(&w.repo, "docs/moved.ts", ORIGINAL);
    std::fs::remove_file(w.repo.join("src/controls.ts")).unwrap();
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let row = &view.deliverables[0];
    assert_eq!(row.state, "moved");
    assert_eq!(row.moved_to.as_deref(), Some("docs/moved.ts"));
    assert_eq!(
        row.last_seen_at.as_deref(),
        Some(controls.selected_at.as_str())
    );
    assert!(row.evidence.is_none());

    // When the moved copy is gone too, the file is missing with its last recorded observation time.
    std::fs::remove_file(w.repo.join("docs/moved.ts")).unwrap();
    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let row = &view.deliverables[0];
    assert_eq!(row.state, "missing");
    assert!(row.moved_to.is_none());
    assert_eq!(
        row.last_seen_at.as_deref(),
        Some(controls.selected_at.as_str())
    );
}

#[tokio::test]
async fn deliverables_remain_readable_after_the_worker_thread_is_deleted() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    save_profile(&w);
    let (task, worker, run) = attempt_task(&w, "builder-step", "src/**");
    let store = &w.core.store;
    store
        .present_crew_deliverable(crate::store::NewCrewDeliverable {
            parent_thread_id: &w.lead,
            task_id: &task,
            attempt_id: &task,
            path: "src/missing.ts",
            producing_bot_id: "builder",
            revision: HEAD,
            digest: &crate::util::sha256_hex(ORIGINAL.as_bytes()),
            size: ORIGINAL.len() as u64,
            selected_by: "person",
        })
        .unwrap();
    store
        .finish_run(&run, orbyn_contracts::RunState::Completed, None)
        .unwrap();
    store.delete_thread(&worker, "person").unwrap();
    assert_eq!(
        store.crew_run(&task).unwrap().unwrap().worker_thread_id,
        Some(worker)
    );

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.deliverables.len(), 1);
    assert_eq!(view.deliverables[0].state, "missing");
}

#[tokio::test]
async fn deliverables_list_failure_does_not_return_an_empty_session() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    save_profile(&w);
    assert!(
        w.core
            .crew_thread_session(&w.lead)
            .await
            .unwrap()
            .deliverables
            .is_empty()
    );
    w.core
        .store
        .writer_for_test()
        .execute_batch("DROP TABLE crew_deliverables")
        .unwrap();
    assert!(matches!(
        w.core.crew_thread_session(&w.lead).await,
        Err(CoreError::Store(_))
    ));
}

#[tokio::test]
async fn chief_presents_a_selected_final_file_through_crew_delegate() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    save_profile(&w);
    std::fs::create_dir_all(w.repo.join("src")).unwrap();
    w.core
        .set_crew_autopilot_mode(&ModeScope::Crew(w.lead.clone()), Mode::Full)
        .unwrap();
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, plan(), None)
        .unwrap();
    let (task_w, _, run_w) = attempt_task(&w, "builder-step", "src/**");
    claim(&w, &goal.id, "w", &task_w, "U2");
    start(&w, &task_w);
    write_file(&w.repo, "src/controls.ts", ORIGINAL);
    record(&w, &run_w, "src/controls.ts", ORIGINAL);
    w.core
        .store
        .finish_crew_goal_writer(&w.lead, &task_w, HEAD, "Committed the controls.")
        .unwrap();

    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.lead,
            prompt: "lead turn",
            actor: "person:crew_goal",
        })
        .unwrap();
    w.core.store.mark_starting(&run.id).unwrap();
    w.core.store.mark_running(&run.id).unwrap();
    let mut binding = lead_binding(&w);
    binding.scope.run_id = run.id.clone();
    let response = w
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "action": "present",
                "goal_id": goal.id,
                "step_id": "w",
                "path": "src/controls.ts"
            }),
        )
        .await
        .unwrap();
    assert_eq!(response["deliverable"]["path"], "src/controls.ts");
    assert_eq!(response["deliverable"]["state"], "presented");
    assert_eq!(response["deliverable"]["selected_by"], "chief");
    assert_eq!(response["deliverable"]["producing_bot_name"], "U2");

    // The same scope/workspace rules apply to the agent surface: an unobserved file outside the
    // write scope is refused and nothing is stored.
    write_file(&w.repo, "other/not-observed.ts", "export {};\n");
    let refused = w
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "action": "present",
                "goal_id": goal.id,
                "step_id": "w",
                "path": "other/not-observed.ts"
            }),
        )
        .await;
    assert!(refused.is_err());

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(view.deliverables.len(), 1);
    assert_eq!(view.deliverables[0].selected_by, "chief");
}
