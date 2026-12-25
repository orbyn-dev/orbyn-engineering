use orbyn_contracts::{BotEffort, CrewBotRole, PermissionMode, RunState};
use serde_json::{Value, json};

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::crew::autopilot::{Mode, ModeScope};
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

const PROMPT: &str = "Run as a Crew goal\nObjective: Correct CSV dates\nAcceptance: Account midnight is respected\nDelivery: patch";

fn plan() -> Value {
    json!({"action": "plan", "steps": [
        {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
        {"id":"docs","title":"Update examples","kind":"work","depends_on":[]},
        {"id":"verify","title":"Run the tests","kind":"check","depends_on":["dates","docs"]},
        {"id":"review","title":"Review the changes","kind":"review","depends_on":["dates","docs"]}
    ]})
}

#[tokio::test]
async fn goal_admission_requires_the_person_and_claims_each_ready_step_once() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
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
    core.crew_save_project_profile(&project.id, profile.clone())
        .await
        .unwrap();
    assert!(core.validate_crew_goal_start(&thread.id, PROMPT).is_err());
    for (name, role) in [
        ("qa", CrewBotRole::Tester),
        ("review", CrewBotRole::Reviewer),
    ] {
        profile.roster.push(orbyn_contracts::CrewBotConfig {
            id: name.into(),
            name: name.into(),
            role,
            provider: "codex".into(),
            ..bot.clone()
        });
    }
    // Stub engine "alpha" is not a verifier. Persist a fixture Codex roster without probing it.
    let profiles = crate::crew::profile::ProjectCrewStore::new(core.store.clone());
    profiles
        .save_profile(&project.id, profile.clone(), None, "test")
        .unwrap();
    let mode = ModeScope::Crew(thread.id.clone());
    core.set_crew_autopilot_mode(&mode, Mode::Off).unwrap();
    assert!(core.validate_crew_goal_start(&thread.id, PROMPT).is_err());
    core.set_crew_autopilot_mode(&mode, Mode::Full).unwrap();
    core.validate_crew_goal_start(&thread.id, PROMPT).unwrap();
    let binding = |run_id: String| McpBinding {
        scope: RunScope {
            run_id,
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
    let admit = |actor: &str| {
        core.store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: PROMPT,
                actor,
            })
            .unwrap()
    };
    let ordinary = admit("user");
    assert!(
        core.crew_delegate_tool(&binding(ordinary.id.clone()), &plan())
            .await
            .is_err()
    );
    core.store
        .finish_run(&ordinary.id, RunState::Completed, None)
        .unwrap();
    let pending = core.prepare_crew_goal(&thread.id, PROMPT).await.unwrap();
    let lead = binding(admit("person:crew_goal").id);
    core.store
        .record_planning_goal(&thread.id, &lead.scope.run_id, &pending)
        .unwrap();
    assert_eq!(pending.baseline_branch.as_deref(), Some("lead"));
    crate::testing::run_git(&repo, &["checkout", "-qb", "personal"]);
    assert!(core.crew_delegate_tool(&lead, &plan()).await.is_err());
    crate::testing::run_git(&repo, &["checkout", "-q", "lead"]);
    let response = core.crew_delegate_tool(&lead, &plan()).await.unwrap();
    assert_eq!(response["goal"]["baseline_branch"], "lead");
    assert_eq!(response["goal"]["plan"]["delivery"], "patch");
    assert_eq!(response["goal"]["plan"]["objective"], "Correct CSV dates");
    let id = response["goal"]["id"].as_str().unwrap();
    let live = core.store.thread(&thread.id).unwrap();
    let claim = |step: &str, task: &str, bot: &orbyn_contracts::CrewBotConfig| {
        core.claim_goal_dispatch(
            &lead,
            &json!({"goal_id":id,"step_id":step,"reason":"This bot owns the touched area."}),
            &live,
            bot,
            task,
        )
    };
    assert!(
        core.claim_goal_dispatch(&lead, &json!({}), &live, &bot, "bypass")
            .is_err()
    );
    assert!(
        core.dispatch_bot_delegation_for_test(&thread.id, &profile, &bot, "untracked")
            .is_err()
    );
    let mut changed = profile.clone();
    changed.checks = vec!["true".into()];
    profiles
        .save_profile(&project.id, changed, None, "test")
        .unwrap();
    assert!(claim("dates", "changed-checks", &bot).is_err());
    profiles
        .save_profile(&project.id, profile.clone(), None, "test")
        .unwrap();
    assert!(claim("dates", "first", &bot).unwrap());
    assert!(claim("dates", "duplicate", &bot).is_err());
    assert!(claim("docs", "parallel", &bot).unwrap());
    assert!(
        claim(
            "verify",
            "early",
            &orbyn_contracts::CrewBotConfig {
                role: CrewBotRole::Tester,
                ..bot.clone()
            }
        )
        .is_err()
    );
    assert!(
        core.crew_control_goal(&thread.id, id, "complete")
            .await
            .is_err()
    );
    let paused = core
        .crew_control_goal(&thread.id, id, "pause")
        .await
        .unwrap();
    assert_eq!(paused.state, "paused");
    assert!(
        core.dispatch_bot_delegation_for_test(&thread.id, &profile, &bot, "untracked")
            .is_err()
    );
    assert!(claim("docs", "paused", &bot).is_err());
    assert!(
        core.crew_control_goal(&thread.id, "stale", "stop")
            .await
            .is_err()
    );
    let before_stop = core.crew_thread_bots(&thread.id).unwrap().goal.unwrap();
    assert_eq!(before_stop.attempts.len(), 2);
    assert!(before_stop.attempts.iter().all(|a| a.state == "queued"));
    // The fixture admitted this run directly, so release it before using the person-facing stop.
    core.store
        .finish_run(&lead.scope.run_id, RunState::Completed, None)
        .unwrap();
    let human = admit("user");
    let prompt = format!("<crew-goal-wake id=\"{id}\"/>\nWake");
    let owned = core
        .store
        .enqueue_crew_note(&thread.id, &prompt, &[], &Default::default())
        .unwrap();
    let unrelated = core
        .store
        .enqueue_crew_note(&thread.id, "other Crew note", &[], &Default::default())
        .unwrap();
    let manual = core
        .store
        .enqueue(&thread.id, &prompt, &[], &Default::default())
        .unwrap();
    let stopped = core
        .crew_control_goal(&thread.id, id, "stop")
        .await
        .unwrap();
    assert_eq!(
        core.store
            .thread(&thread.id)
            .unwrap()
            .active_run
            .unwrap()
            .id,
        human.id
    );
    core.store
        .finish_run(&human.id, RunState::Completed, None)
        .unwrap();
    assert!(core.store.queued(&owned.id).is_err());
    assert!(core.store.queued(&manual.id).is_ok());
    assert!(core.store.queued(&unrelated.id).is_ok());
    assert_eq!(stopped.state, "stopped");
    assert!(stopped.attempts.iter().all(|a| a.state == "cancelled"));
    assert!(core.crew_delegate_tool(&lead, &plan()).await.is_err());
    core.runs.shutdown().await;
}

#[test]
fn goal_input_requires_exactly_the_person_fields() {
    use super::super::goals::user_plan;
    assert!(user_plan(PROMPT, vec![]).is_ok());
    assert!(user_plan(&format!("{PROMPT}\nDelivery: merge"), vec![]).is_err());
    assert!(
        user_plan(
            &PROMPT.replace("Delivery: patch", "Delivery: deploy"),
            vec![]
        )
        .is_err()
    );
    assert!(user_plan(&PROMPT.replace("Correct CSV dates", ""), vec![]).is_err());
}

#[test]
fn idle_recovery_uses_goal_wakes_not_the_batch_wake_budget() {
    use crate::crew::channel_wake::{BotWakeOutcome, ChannelWakeCoordinator};
    let mut wake = ChannelWakeCoordinator::default();
    assert!(wake.reserve_goal_wake("thread", 1));
    assert!(!wake.reserve_goal_wake("thread", 1));
    wake.register_delegation("thread", "lead", "work");
    wake.on_parent_run_ended("thread", "lead", RunState::Completed, 1);
    let transition = wake.on_bot_settled(
        "thread",
        BotWakeOutcome {
            bot_id: "worker".into(),
            bot_name: "Worker".into(),
            task_id: "work".into(),
            status: "Done".into(),
            summary: Some("Finished".into()),
            review_notice: None,
            error: None,
        },
        1,
    );
    assert!(
        transition.ready.is_some(),
        "settled workers have their own wake allowance"
    );
    assert!(wake.on_human_message("thread"));
    assert!(wake.reserve_goal_wake("thread", 1));
}
