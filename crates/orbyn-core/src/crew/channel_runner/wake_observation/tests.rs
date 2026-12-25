use super::projection::*;
use super::*;

use crate::crew::channel_wake::step_readiness;
use orbyn_contracts::{CrewGoal, CrewGoalAttempt};
use serde_json::json;

fn goal_with_attempts(attempts: Vec<CrewGoalAttempt>) -> CrewGoal {
    let mut goal: CrewGoal = serde_json::from_value(json!({
        "id": "goal-1",
        "state": "active",
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "ship it",
            "acceptance": "tests pass",
            "delivery": "patch",
            "steps": [
                {"id": "a", "title": "A", "kind": "work", "depends_on": []},
                {"id": "b", "title": "B", "kind": "work", "depends_on": []},
                {"id": "c", "title": "C", "kind": "check", "depends_on": ["a", "b"]}
            ]
        },
        "attempts": []
    }))
    .unwrap();
    goal.attempts = attempts;
    goal
}

fn attempt(task: &str, step: &str, state: &str, superseded: bool) -> CrewGoalAttempt {
    let mut value: CrewGoalAttempt = serde_json::from_value(json!({
        "task_id": task,
        "step_id": step,
        "bot_id": "builder",
        "bot_name": "Builder",
        "reason": "work",
        "state": state,
        "queued_at": "2026-12-18T00:00:00Z"
    }))
    .unwrap();
    if superseded {
        value.superseded_at = Some("2026-12-18T00:00:02Z".into());
    }
    value
}

#[test]
fn readiness_uses_the_same_dependency_rules_as_the_wake_coordinator() {
    let goal = goal_with_attempts(vec![attempt("t-a", "a", "running", false)]);
    let readiness = step_readiness(&goal);
    assert_eq!(readiness.len(), 3);
    assert!(
        !readiness[0].ready,
        "a step with a current attempt is not ready"
    );
    assert!(
        readiness[1].ready,
        "b has no attempt and no unmet dependency"
    );
    assert_eq!(readiness[2].blocked_by, 2);
    assert!(!readiness[2].ready);
    let goal = goal_with_attempts(vec![
        attempt("t-a", "a", "succeeded", false),
        attempt("t-b", "b", "succeeded", false),
    ]);
    let readiness = step_readiness(&goal);
    assert!(
        readiness[2].ready,
        "check c is ready once both dependencies passed"
    );
}

#[test]
fn trigger_identity_is_required_for_edges_that_cannot_identify_themselves() {
    let goal = goal_with_attempts(Vec::new());
    assert!(trigger_parts(&WakeEdge::IdleGoal, None).is_none());
    assert!(trigger_parts(&WakeEdge::CiRecheck, Some(&goal)).is_none());
    assert!(
        trigger_parts(
            &WakeEdge::ReviewNotice {
                subject: String::new(),
                notice: "n".into()
            },
            None
        )
        .is_none()
    );
    assert!(
        trigger_parts(
            &WakeEdge::FormalResult {
                task: "t".into(),
                result: String::new(),
                state: "Passed".into(),
                final_result: true,
                held: false,
            },
            None
        )
        .is_none()
    );
    let idle = trigger_parts(&WakeEdge::IdleGoal, Some(&goal)).unwrap();
    assert_eq!(idle[0], "idle_goal");
    assert!(idle.contains(&"goal-1".to_owned()));
    let batch = trigger_parts(
        &WakeEdge::BatchSettlement {
            batch_run_id: "run-1".into(),
            outcomes: vec![
                ("t-2".into(), "Failed".into()),
                ("t-1".into(), "Done".into()),
            ],
        },
        None,
    )
    .unwrap();
    assert_eq!(
        batch,
        vec!["batch_settlement", "run-1", "t-1", "Done", "t-2", "Failed"]
    );
}

#[test]
fn trigger_parts_are_bounded_and_formal_identity_includes_state_and_held() {
    let formal = |state: &str, held: bool| {
        trigger_parts(
            &WakeEdge::FormalResult {
                task: "t".into(),
                result: "r".into(),
                state: state.into(),
                final_result: true,
                held,
            },
            None,
        )
        .unwrap()
    };
    assert_ne!(formal("Passed", false), formal("Failed", false));
    assert_ne!(formal("Passed", false), formal("Passed", true));
    // 12 outcomes + batch id + edge = 26 parts, over the 24-part cap: fail open.
    let outcomes: Vec<(String, String)> = (0..12)
        .map(|index| (format!("task-{index}"), "Done".into()))
        .collect();
    let batch = WakeEdge::BatchSettlement {
        batch_run_id: "run-1".into(),
        outcomes,
    };
    assert!(trigger_parts(&batch, None).is_none());
}

#[test]
fn oversized_trigger_identity_fails_closed_to_trigger_missing() {
    let edge = WakeEdge::ReviewNotice {
        subject: "subject".into(),
        notice: "n".repeat(MAX_TRIGGER_BYTES + 1),
    };
    assert!(trigger_parts(&edge, None).is_none());
}

#[test]
fn goal_revision_ignores_timestamps_and_tracks_attempt_state() {
    let mut goal = goal_with_attempts(vec![attempt("t-a", "a", "running", false)]);
    let first = goal_revision_digest(Some(&goal)).unwrap();
    goal.updated_at = "2030-01-01T00:00:00Z".into();
    assert_eq!(first, goal_revision_digest(Some(&goal)).unwrap());
    goal.attempts[0].state = "failed".into();
    assert_ne!(first, goal_revision_digest(Some(&goal)).unwrap());
}

#[test]
fn dependency_markers_track_passed_superseded_and_writer_evidence() {
    let goal = goal_with_attempts(vec![attempt("t-a", "a", "succeeded", false)]);
    let markers = dependency_markers(Some(&goal)).unwrap();
    assert_eq!(markers.len(), 2);
    let joined = markers.join(" ");
    assert!(joined.contains("a|true|false|false|"));
    assert!(joined.contains("b|false|false|false|"));
    let mut goal = goal;
    goal.attempts[0].superseded_at = Some("2026-12-18T00:00:02Z".into());
    let markers = dependency_markers(Some(&goal)).unwrap();
    assert!(markers.join(" ").contains("a|false|true|false|"));
}

#[test]
fn digest_is_unambiguous_with_length_prefixes() {
    assert_ne!(
        digest(&["ab".into(), "c".into()]),
        digest(&["a".into(), "bc".into()])
    );
    assert_eq!(
        digest(&["a".into(), "b".into()]),
        digest(&["a".into(), "b".into()])
    );
}

#[test]
fn gather_authority_caps_total_approval_rows_across_threads() {
    use crate::app::{Core, CoreConfig};
    use crate::store::{NewProject, NewThread};

    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    let core = Core::open(cfg).unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let make_thread = |title: &str, parent: Option<String>| {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.into(),
                engine: "codex".into(),
                model: Some("gpt-5".into()),
                cwd: path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: parent,
                relation: None,
                scratch: false,
            })
            .unwrap()
    };
    let lead = make_thread("lead", None);
    let child = make_thread("child", Some(lead.id.clone()));
    let lead_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &lead.id,
            prompt: "lead",
            actor: "user",
        })
        .unwrap();
    let child_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &child.id,
            prompt: "child",
            actor: "crew",
        })
        .unwrap();

    let conn = rusqlite::Connection::open(dir.path().join("orbyn.sqlite3")).unwrap();
    let insert_approval = |id: &str, thread_id: &str, run_id: &str| {
        conn.execute(
            "INSERT INTO approvals (id, thread_id, run_id, engine, kind, target, summary, detail, state, created_at)
             VALUES (?1, ?2, ?3, 'codex', 'command', 'ls', 'ls', '{}', 'pending', '2026-01-01T00:00:00Z')",
            rusqlite::params![id, thread_id, run_id],
        )
        .unwrap();
    };

    // 100 approvals on lead + 100 on child = 200 total (each < 200, total == MAX_APPROVAL_ROWS): succeeds.
    for i in 0..100 {
        insert_approval(&format!("a-lead-{i}"), &lead.id, &lead_run.id);
        insert_approval(&format!("a-child-{i}"), &child.id, &child_run.id);
    }
    assert!(
        core.gather_authority(
            &lead,
            &lead.id,
            TargetRole::Lead,
            std::slice::from_ref(&child.id),
        )
        .is_some()
    );

    // 101st approval on child brings total to 201 > MAX_APPROVAL_ROWS: must fail open (None).
    insert_approval("a-child-overflow", &child.id, &child_run.id);
    assert!(
        core.gather_authority(
            &lead,
            &lead.id,
            TargetRole::Lead,
            std::slice::from_ref(&child.id),
        )
        .is_none()
    );
}
