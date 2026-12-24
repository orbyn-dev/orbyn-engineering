//! Formal verification of an already integrated revision using local Git and scripted engines.
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::tests::forge::merge_queue::gitq;
use crate::crew::tests::review::support::{commit_all, lead_binding, reviewed};
use crate::crew::tests::support::harness::{Turn, report, world_forge_review};
use crate::crew::{goal::CrewGoalStore, profile::ProjectCrewStore};
use crate::store::Admission;
use crate::testing::run_git;

const PROMPT: &str = "Run as a Crew goal\nObjective: Improve exports\nAcceptance: Local verification passes\nDelivery: merge";

fn team(project: &str) -> ProjectCrewProfile {
    let bot = |name: &str, role, provider: &str| CrewBotConfig {
        id: name.into(),
        name: name.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: provider.into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    ProjectCrewProfile {
        project_id: project.into(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: vec![],
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![
            bot("builder", CrewBotRole::Builder, "alpha"),
            bot("tester", CrewBotRole::Tester, "codex"),
            bot("reviewer", CrewBotRole::Reviewer, "codex"),
        ],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: vec!["echo configured-check".into()],
        detected_stack: vec![],
        updated_at: None,
        bot_sunglasses: Default::default(),
    }
}

#[tokio::test]
async fn formal_goal_uses_the_original_policy_and_reviews_the_integrated_commit() {
    let w = world_forge_review(Arc::new(|turn, _| {
        if turn == 0 {
            Turn::Report(report("Verified checkout."))
        } else {
            reviewed(vec![])
        }
    }))
    .await;
    let core = &w.core;
    let store = &core.store;
    let mut binding = lead_binding(&w);
    let project = &binding.scope.project_id;
    ProjectCrewStore::new(store.clone())
        .save_profile(project, team(project), None, "test")
        .unwrap();
    core.set_crew_autopilot_mode(&ModeScope::Crew(w.lead.clone()), Mode::Full)
        .unwrap();
    std::fs::create_dir_all(w.repo.join(".orbyn")).unwrap();
    let rules = w.repo.join(".orbyn/crew.json");
    std::fs::write(&rules, r#"{"checks":[{"run":"echo baseline-check"}]}"#).unwrap();
    commit_all(&w.repo, "original policy");
    run_git(
        &w.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/invoices.git",
        ],
    );
    run_git(&w.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let pending = core.prepare_crew_goal(&w.lead, PROMPT).await.unwrap();
    let baseline = pending.baseline_head.clone();
    binding.scope.run_id = store
        .admit_run(Admission {
            thread_id: &w.lead,
            prompt: PROMPT,
            actor: "person:crew_goal",
        })
        .unwrap()
        .id;
    store
        .record_planning_goal(&w.lead, &binding.scope.run_id, &pending)
        .unwrap();
    core.crew_delegate_tool(&binding, &json!({"action":"plan","steps":[
        {"id":"build","title":"Build export","kind":"work","depends_on":[]},
        {"id":"check","title":"Check exports","kind":"check","depends_on":["build"]},
        {"id":"review","title":"Review exports","kind":"review","depends_on":["build"]},
        {"id":"ship","title":"Deliver exports","kind":"delivery","depends_on":["check","review"]}
    ]})).await.unwrap();
    std::fs::write(&rules, r#"{"checks":[{"run":"exit 1"}]}"#).unwrap();
    std::fs::write(w.repo.join("src/export.txt"), "integrated").unwrap();
    commit_all(&w.repo, "integrated change with a different check");
    let head = gitq(&w.repo, &["rev-parse", "HEAD"]).await;
    let args = json!({"goal_id":pending.id,"head":head});
    assert!(core.crew_start_tool(&binding, &args).await.is_err());
    for step in ["build", "check", "review"] {
        store
            .claim_crew_goal_step(
                &w.lead,
                &pending.id,
                step,
                step,
                step,
                step,
                "assigned by role",
            )
            .unwrap();
        store
            .mark_crew_goal_attempt(&w.lead, step, "running", None)
            .unwrap();
        store
            .mark_crew_goal_attempt(
                &w.lead,
                step,
                "succeeded",
                Some(&format!("Verified HEAD {head}")),
            )
            .unwrap();
    }
    for wrong in [
        json!({"goal_id":"stale","head":head}),
        json!({"goal_id":pending.id,"head":baseline}),
        json!({"goal_id":pending.id,"head":head,"answer_key":{}}),
        json!({"brief":{},"answer_key":{}}),
    ] {
        assert!(core.crew_start_tool(&binding, &wrong).await.is_err());
    }
    let answer = core.crew_start_tool(&binding, &args).await.unwrap();
    let task = answer["task"].as_str().unwrap();
    assert_eq!(
        store.crew_goal_subject(task).unwrap(),
        Some((pending.id.clone(), baseline.clone(), head.clone()))
    );
    assert_eq!(
        store
            .crew_goal_candidate_task(&pending.id)
            .unwrap()
            .as_deref(),
        Some(task)
    );
    let brief = store.crew_brief(task).unwrap().unwrap();
    assert_eq!(brief.write_paths().count(), 0);
    let paths: Vec<_> = brief.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, [".orbyn/crew.json", "src/export.txt"]);
    let key = store.crew_answer_key(task).unwrap().unwrap();
    assert!(
        key.checks
            .iter()
            .any(|c| c.params["run"] == "echo configured-check")
    );
    assert!(key.checks.iter().any(|c| c.params["name"] == "inherited"));
    w.until_state(task, "passed").await;
    assert!(core.crew_start_tool(&binding, &args).await.is_err());
    assert!(
        store
            .require_new_goal_candidate(&pending.id, &head)
            .is_err()
    );
    assert!(
        store
            .require_new_goal_candidate(&pending.id, &"f".repeat(40))
            .is_ok()
    );
    assert_eq!(
        store.crew_goal_candidate_tasks(&pending.id).unwrap(),
        vec![task.to_owned()]
    );
    let run = store.crew_run(task).unwrap().unwrap();
    assert_eq!(run.base_commit.as_deref(), Some(baseline.as_str()));
    let lead = store.thread(&w.lead).unwrap();
    core.require_goal_candidate(&lead, task, &head).unwrap();
    assert!(core.require_goal_candidate(&lead, task, &baseline).is_err());
    let lanes = w.review(task, &["correctness", "security"]).await;
    assert_eq!(lanes.len(), 2);
    for lane in lanes {
        w.until_state(&lane, "passed").await;
        assert_eq!(store.crew_review(&lane).unwrap().unwrap().commit, head);
        assert_eq!(
            store
                .crew_run(&lane)
                .unwrap()
                .unwrap()
                .base_commit
                .as_deref(),
            Some(head.as_str())
        );
    }
    assert_eq!(
        core.review_status(task).unwrap()["lanes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
