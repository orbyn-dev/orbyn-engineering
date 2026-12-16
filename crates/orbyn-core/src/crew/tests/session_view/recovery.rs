//! Integration tests for F3 write overlap, F4 redistribution and F5 lost-plan notices on
//! synthetic Lighthouse state.

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use super::super::replay::{HEAD, arc, board, lighthouse};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, World, brief, key};

fn bot(id: &str, name: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    CrewBotConfig {
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".to_owned(),
        provider: provider.to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    }
}

fn save_profile(w: &World, project_id: &str) {
    w.core
        .store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project_id.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster: vec![
                    bot("builder", "Builder", CrewBotRole::Builder, "alpha"),
                    bot("reviewer", "Reviewer", CrewBotRole::Reviewer, "codex"),
                    bot("tester", "Tester", CrewBotRole::Tester, "codex"),
                ],
                updated_at: None,
            },
            "test",
        )
        .unwrap();
}

/// One real crew task and worker thread for a live attempt. `write` adds a declared write path.
fn attempt_task(w: &World, label: &str, write: Option<&str>) -> (String, String) {
    let s = stamper();
    let mut draft = brief(json!({ "outcome": format!("Work {label}.") }));
    draft["files"] = match write {
        Some(path) => json!([{ "path": path, "mode": "write" }]),
        None => json!([]),
    };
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
    w.core.store.add_crew_run(&task.id, &w.lead, label).unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    (task.id, worker)
}

fn claim_as(w: &World, goal_id: &str, step: &str, task: &str, bot: &str) {
    w.core
        .store
        .claim_crew_goal_step(&w.lead, goal_id, step, task, bot, bot, "Owns the step.")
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

fn append(w: &World, worker: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(worker, event).unwrap();
}

#[tokio::test]
async fn overlapping_live_writers_and_a_lost_worker_plan_raise_notices() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();

    // Two live builders declare the same write scope; a third live attempt is read-only.
    let (controls, worker_controls) = attempt_task(&w, "u2", Some("src/controls/**"));
    claim_as(&w, &goal.id, "T-controls", &controls, "U2");
    start(&w, &controls);
    let (docs, worker_docs) = attempt_task(&w, "u3", Some("src/controls/**"));
    claim_as(&w, &goal.id, "T-docs", &docs, "U3");
    start(&w, &docs);
    let (fixtures, worker_fixtures) = attempt_task(&w, "u4", None);
    claim_as(&w, &goal.id, "T-fixtures", &fixtures, "U4");
    start(&w, &fixtures);

    // U2 reported a local plan, was compacted, then moved on without reporting it again.
    append(
        &w,
        &worker_controls,
        &AgUiEvent::ActivitySnapshot {
            message_id: "plan-1".into(),
            activity_type: "plan".into(),
            content: json!({ "steps": [
                { "title": "Check focus order", "status": "in_progress" },
                { "title": "Run keyboard fixture", "status": "pending" },
                { "title": "Write notes", "status": "completed" }
            ] }),
            replace: Some(true),
        },
    );
    append(
        &w,
        &worker_controls,
        &AgUiEvent::Custom {
            name: "context.compacted".into(),
            value: json!({ "compactionId": "cmp-1" }),
        },
    );
    append(
        &w,
        &worker_controls,
        &AgUiEvent::ToolCallStart {
            tool_call_id: "tc-1".into(),
            tool_call_name: "Read".into(),
        },
    );
    append(
        &w,
        &worker_controls,
        &AgUiEvent::ToolCallEnd {
            tool_call_id: "tc-1".into(),
        },
    );

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(
        view.workers.len(),
        3,
        "three live workers: {:?}",
        view.workers
    );
    // F3: exactly one competing-write notice, between the two writers; the read-only attempt
    // is not treated as a competing writer.
    let overlaps: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "write_overlap")
        .collect();
    assert_eq!(overlaps.len(), 1, "{:?}", view.notices);
    assert!(
        overlaps[0]
            .reason
            .contains("U2 and U3 both write src/controls/**")
    );
    assert!(overlaps[0].reason.contains("hold the new write"));
    assert!(!overlaps[0].reason.contains("U4"));
    assert_eq!(overlaps[0].task_id.as_deref(), Some("T-docs"));
    assert_eq!(overlaps[0].bot_id.as_deref(), Some("U3"));
    assert_eq!(
        overlaps[0].worker_thread_id.as_deref(),
        Some(worker_docs.as_str())
    );
    // F5: the confirmed lost plan is reported once for U2's own plan, with the unfinished count.
    let lost: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "worker_plan_lost")
        .collect();
    assert_eq!(lost.len(), 1, "{:?}", view.notices);
    assert_eq!(lost[0].task_id.as_deref(), Some("T-controls"));
    assert_eq!(lost[0].attempt_id.as_deref(), Some(controls.as_str()));
    assert_eq!(
        lost[0].worker_thread_id.as_deref(),
        Some(worker_controls.as_str())
    );
    assert!(lost[0].reason.contains("did not reappear after compaction"));
    assert!(lost[0].reason.contains("2 unfinished"));
    // While the two writers are live, no ready step can move; full-board notices stay absent.
    assert!(
        view.notices
            .iter()
            .all(|notice| notice.code != "redistributable_work")
    );
    assert!(view.notices.iter().all(|notice| !matches!(
        notice.code.as_str(),
        "repeat_calls" | "stuck_quiet" | "possible_stall"
    )));
    // Reading again changes nothing and reports the same notices.
    let again = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(again.notices.len(), view.notices.len());
    assert_eq!(again.workers.len(), 3);
    let _ = (worker_fixtures, controls);
}

#[tokio::test]
async fn redistribution_names_unclaimed_ready_work_and_an_idle_capable_bot() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();

    // U2 finishes the shared controls for the current revision; T-a11y and T-review are now
    // ready and unclaimed while T-integrate waits for both.
    let (controls, _worker) = attempt_task(&w, "u2", Some("src/controls/**"));
    claim_as(&w, &goal.id, "T-controls", &controls, "U2");
    start(&w, &controls);
    w.core
        .store
        .finish_crew_goal_writer(&w.lead, &controls, HEAD, &format!("Verified HEAD {HEAD}"))
        .unwrap();

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let moves: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "redistributable_work")
        .collect();
    let a11y = moves
        .iter()
        .find(|notice| notice.task_id.as_deref() == Some("T-a11y"))
        .expect("T-a11y is ready to move");
    assert_eq!(a11y.bot_id.as_deref(), Some("builder"));
    assert!(a11y.reason.contains("Builder"));
    assert!(a11y.reason.contains("waiting step"));
    let review = moves
        .iter()
        .find(|notice| notice.task_id.as_deref() == Some("T-review"))
        .expect("T-review is ready to move");
    assert_eq!(review.bot_id.as_deref(), Some("reviewer"));
    assert!(
        moves
            .iter()
            .all(|notice| notice.task_id.as_deref() != Some("T-controls"))
    );
    assert!(
        moves
            .iter()
            .all(|notice| notice.task_id.as_deref() != Some("T-integrate"))
    );
    assert!(
        view.notices
            .iter()
            .all(|notice| notice.code != "write_overlap")
    );

    // Once U3 starts T-a11y, that step is active and no longer listed; the independent review
    // can still move to the idle Reviewer.
    let (a11y_task, _a11y_worker) = attempt_task(&w, "u3", Some("src/controls/**"));
    claim_as(&w, &goal.id, "T-a11y", &a11y_task, "U3");
    start(&w, &a11y_task);
    let after = w.core.crew_thread_session(&w.lead).await.unwrap();
    let moves: Vec<_> = after
        .notices
        .iter()
        .filter(|notice| notice.code == "redistributable_work")
        .collect();
    assert!(
        moves
            .iter()
            .all(|notice| notice.task_id.as_deref() != Some("T-a11y"))
    );
    assert!(
        moves
            .iter()
            .any(|notice| notice.task_id.as_deref() == Some("T-review"))
    );
    // No competing write: U3 is the only live writer, and U2's finished attempt does not count.
    assert!(
        after
            .notices
            .iter()
            .all(|notice| notice.code != "write_overlap")
    );
}
