//! Goal-step keyed dispatch: deterministic race claims once; completed/failed attempts are
//! reported from durable goal records without a new claim.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{BotEffort, CrewBotConfig, CrewBotRole, PermissionMode, RunState};
use serde_json::{Value, json};

use super::{NewProject, NewThread, TempDir, blocking_core, test_bot, test_profile, wait_until};
use crate::app::Core;
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::dispatch_intent::{DispatchKeyInputs, dispatch_intent_key, goal_revision_digest};
use crate::crew::goal::CrewGoalStore;
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

const PROMPT: &str = "Run as a Crew goal\nObjective: Correct CSV dates\nAcceptance: Account midnight is respected\nDelivery: patch";
const WORK: &str = "Correct CSV dates in the export";

fn plan() -> Value {
    json!({"action": "plan", "steps": [
        {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
        {"id":"docs","title":"Update examples","kind":"work","depends_on":[]},
        {"id":"verify","title":"Run the tests","kind":"check","depends_on":["dates","docs"]},
        {"id":"review","title":"Review the changes","kind":"review","depends_on":["dates","docs"]}
    ]})
}

async fn setup_goal(
    core: &Arc<Core>,
    dir: &TempDir,
) -> (String, String, String, McpBinding, CrewBotConfig) {
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let repo = dir.path().join("goal-repo");
    std::fs::create_dir(&repo).unwrap();
    crate::testing::run_git(&repo, &["init", "-q", "-b", "lead"]);
    crate::testing::run_git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ],
    );
    let path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "calendar",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot = test_bot(BotEffort::Default);
    let mut profile = test_profile(&project.id, bot.clone());
    profile.checks = vec!["cargo test".into()];
    for (name, role) in [
        ("qa", CrewBotRole::Tester),
        ("review", CrewBotRole::Reviewer),
    ] {
        profile.roster.push(CrewBotConfig {
            id: name.into(),
            name: name.into(),
            role,
            provider: "codex".into(),
            ..bot.clone()
        });
    }
    core.crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();
    crate::crew::profile::ProjectCrewStore::new(core.store.clone())
        .save_profile(&project.id, profile.clone(), None, "test")
        .unwrap();
    let mode = ModeScope::Crew(thread.id.clone());
    core.set_crew_autopilot_mode(&mode, Mode::Off).unwrap();
    core.set_crew_autopilot_mode(&mode, Mode::Full).unwrap();
    let admission = core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: PROMPT,
            actor: "person:crew_goal",
        })
        .unwrap();
    let binding = McpBinding {
        scope: RunScope {
            run_id: admission.id.clone(),
            thread_id: thread.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::Supervised,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let pending = core.prepare_crew_goal(&thread.id, PROMPT).await.unwrap();
    core.store
        .record_planning_goal(&thread.id, &binding.scope.run_id, &pending)
        .unwrap();
    let response = core.crew_delegate_tool(&binding, &plan()).await.unwrap();
    let goal_id = response["goal"]["id"].as_str().unwrap().to_owned();
    // The planning fixture used Codex roles to pass admission; only the Builder work steps are
    // dispatched here, so keep the dispatch profile Ready with the stub engine.
    let mut dispatch_profile = test_profile(&project.id, bot.clone());
    dispatch_profile.checks = vec!["cargo test".into()];
    crate::crew::profile::ProjectCrewStore::new(core.store.clone())
        .save_profile(&project.id, dispatch_profile, None, "test")
        .unwrap();
    (project.id, thread.id, goal_id, binding, bot)
}

#[tokio::test]
async fn concurrent_identical_keyed_goal_step_dispatches_claim_once() {
    let dir = TempDir::new();
    let (core, _starts, release) = blocking_core(&dir).await;
    let (_project_id, thread_id, goal_id, lead, _bot) = setup_goal(&core, &dir).await;
    let args = json!({
        "bot":"builder", "prompt":WORK, "goal_id":goal_id, "step_id":"dates",
        "reason":"This bot owns the dates.", "dispatch_key":"goal-race-1"
    });
    let (first, second) = tokio::join!(
        core.crew_delegate_tool(&lead, &args),
        core.crew_delegate_tool(&lead, &args)
    );
    let first = first.expect("first goal dispatch");
    let second = second.expect("second goal dispatch");
    let task = first["task_id"].as_str().unwrap();
    assert_eq!(task, second["task_id"].as_str().unwrap());
    assert_eq!(
        usize::from(first["existing"] == true) + usize::from(second["existing"] == true),
        1
    );
    let goal = core.store.crew_goal(&thread_id).unwrap().unwrap();
    assert_eq!(
        goal.attempts
            .iter()
            .filter(|a| a.step_id == "dates")
            .count(),
        1,
        "goal step must be claimed once"
    );
    wait_until(200, Duration::from_millis(5), || {
        core.crew
            .bot_drain
            .thread_snapshots(&thread_id)
            .is_empty()
            .then_some(())
    })
    .await;
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn completed_and_failed_goal_attempts_are_returned_from_durable_records() {
    let dir = TempDir::new();
    let core = super::stub_core(&dir, Vec::new());
    let (project_id, thread_id, goal_id, lead, bot) = setup_goal(&core, &dir).await;
    let goal = core.store.crew_goal(&thread_id).unwrap().unwrap();
    let revision = goal_revision_digest(&goal);
    let key_for = |step: &str, prompt: &str, key: &str| {
        dispatch_intent_key(&DispatchKeyInputs {
            project_id: &project_id,
            thread_id: &thread_id,
            goal_id: Some(&goal_id),
            goal_revision: Some(&revision),
            step_id: Some(step),
            bot: &bot,
            prompt,
            owned_paths: &[],
            parallel: false,
            target_repo: None,
            history_run_ids: &[],
            run_id: &lead.scope.run_id,
            dispatch_key: Some(key),
        })
    };
    let now = crate::util::unix_now();
    let done_key = key_for("dates", "dates work", "goal-done-key");
    let failed_key = key_for("docs", "docs work", "goal-fail-key");
    core.store
        .reserve_crew_dispatch(
            &done_key,
            &project_id,
            &thread_id,
            "task-done",
            Some(&goal_id),
            Some("dates"),
            "builder",
            now,
        )
        .unwrap();
    core.store
        .reserve_crew_dispatch(
            &failed_key,
            &project_id,
            &thread_id,
            "task-failed",
            Some(&goal_id),
            Some("docs"),
            "builder",
            now,
        )
        .unwrap();
    core.store
        .claim_crew_goal_bot(
            &thread_id,
            &goal_id,
            "dates",
            "task-done",
            &bot,
            "This bot owns the dates.",
        )
        .unwrap();
    core.store
        .claim_crew_goal_bot(
            &thread_id,
            &goal_id,
            "docs",
            "task-failed",
            &bot,
            "This bot owns the docs.",
        )
        .unwrap();
    core.store
        .mark_crew_goal_attempt(&thread_id, "task-done", "running", None)
        .unwrap();
    core.store
        .mark_crew_goal_attempt(&thread_id, "task-done", "succeeded", Some("check passed"))
        .unwrap();
    core.store
        .mark_crew_goal_attempt(&thread_id, "task-failed", "failed", Some("check failed"))
        .unwrap();

    let done = core
        .crew_delegate_tool(
            &lead,
            &json!({"bot":"builder", "prompt":"dates work", "goal_id":goal_id, "step_id":"dates", "reason":"This bot owns the dates.", "dispatch_key":"goal-done-key"}),
        )
        .await
        .unwrap();
    assert_eq!(done["existing"], true, "{done}");
    assert_eq!(done["task_id"], "task-done");
    assert_eq!(done["prior_assignment"]["state"], "completed", "{done}");

    let failed = core
        .crew_delegate_tool(
            &lead,
            &json!({"bot":"builder", "prompt":"docs work", "goal_id":goal_id, "step_id":"docs", "reason":"This bot owns the docs.", "dispatch_key":"goal-fail-key"}),
        )
        .await
        .unwrap();
    assert_eq!(failed["existing"], true, "{failed}");
    assert_eq!(failed["task_id"], "task-failed");
    assert_eq!(failed["prior_assignment"]["state"], "failed", "{failed}");
    assert_eq!(
        failed["prior_assignment"]["reason"], "check failed",
        "{failed}"
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert_eq!(core.crew.bot_drain.thread_snapshots(&thread_id).len(), 0);
    core.store
        .finish_run(&lead.scope.run_id, RunState::Completed, None)
        .unwrap();
    core.runs.shutdown().await;
}
