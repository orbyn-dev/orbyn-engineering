use orbyn_contracts::{
    ActionKind, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    DelegationOrigin, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use super::super::ModeScope;
use super::super::channel_lease::channel_write_denial;
use super::{command_ask, scope, test_core};
use crate::crew::autopilot::Mode;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::governance::approvals::{ActionAsk, Review};
use crate::store::NewProject;
use crate::testing::TempDir;

#[test]
fn channel_write_denial_reports_targets_and_grants_without_command_text() {
    let mut ask = ActionAsk {
        kind: ActionKind::FileChange,
        target: "edit with private arguments".into(),
        summary: "private summary".into(),
        detail: json!({ "command": "private command" }),
        paths: vec!["src/ok.rs".into(), "../outside.rs".into()],
    };
    let denial = channel_write_denial("denied", &ask, &["**".into()]);
    assert!(denial.contains("../outside.rs"));
    assert!(denial.contains("src/ok.rs"));
    assert!(denial.contains("**"));
    assert!(!denial.contains("private"));
    ask.paths.clear();
    ask.target = "C:\\work\\my file\n.txt".into();
    let denial = channel_write_denial("denied", &ask, &["src/**".into()]);
    assert!(denial.contains("C:\\work\\my file\\n.txt"));
}

#[tokio::test]
async fn channel_bot_autopilot_approves_in_lease_writes_and_checks_and_denies_out_of_lease_or_protected()
 {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::create_dir_all(worktree.join("docs")).unwrap();
    std::fs::write(worktree.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(worktree.join("docs/guide.md"), "# Guide\n").unwrap();
    std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();

    let core = test_core(&dir);
    let project = core
        .store
        .add_project(NewProject {
            path: worktree.to_string_lossy().as_ref(),
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();

    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 2,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: vec!["cargo test -p orbyn-core".into()],
        detected_stack: Vec::new(),
        roster: vec![CrewBotConfig {
            id: "build".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_style: Default::default(),
            face_color: "#4F8EF7".into(),
            provider: "opencode".into(),
            model: "default".into(),
            effort: BotEffort::Medium,
            worktree_isolated: true,
            enabled: true,
            skill_profile: None,
        }],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            "bot-child-lease".to_owned(),
            ActiveChannelBotRun {
                parent_thread_id: "parent-1".to_owned(),
                project_id: project.id.clone(),
                bot_id: "build".to_owned(),
                bot_name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                worktree_isolated: true,
                task_id: "task-lease-1".to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-1".to_owned()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: vec!["src/**".to_owned()],
                engine: "codex".to_owned(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 1,
                step_count: 0,
            },
        );
    }

    let bot_supervised = scope(
        "bot-child-lease",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    let in_lease_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "src/lib.rs".into(),
        summary: "Edit src/lib.rs".into(),
        detail: json!({}),
        paths: vec!["src/lib.rs".into()],
    };
    let out_of_lease_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "docs/guide.md".into(),
        summary: "Edit docs/guide.md".into(),
        detail: json!({}),
        paths: vec!["docs/guide.md".into()],
    };
    let protected_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: ".env".into(),
        summary: "Edit .env".into(),
        detail: json!({}),
        paths: vec![".env".into()],
    };

    // 1. In-lease write is auto-approved under Supervised when Autopilot is on.
    assert_eq!(
        core.crew_review_action(&bot_supervised, &in_lease_write)
            .await,
        Review::Approved
    );
    // 2. Configured project check command is auto-approved.
    assert_eq!(
        core.crew_review_action(&bot_supervised, &command_ask("cargo test -p orbyn-core"))
            .await,
        Review::Approved
    );
    // 3. Out-of-lease write is denied fail-closed.
    assert!(matches!(
        core.crew_review_action(&bot_supervised, &out_of_lease_write)
            .await,
        Review::Deny(ref msg) if msg.contains("docs/guide.md") && msg.contains("src/**") && msg.contains("write")
    ));
    // 4. Protected secret file write is denied by hard rule.
    assert!(matches!(
        core.crew_review_action(&bot_supervised, &protected_write)
            .await,
        Review::Deny(_)
    ));
    // 5. Autopilot Mode::Off falls back to Pass for in-lease writes and checks.
    core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Off)
        .unwrap();
    assert_eq!(
        core.crew_review_action(&bot_supervised, &in_lease_write)
            .await,
        Review::Pass
    );
    assert_eq!(
        core.crew_review_action(&bot_supervised, &command_ask("cargo test -p orbyn-core"))
            .await,
        Review::Pass
    );
    // Out-of-lease write stays denied even with Autopilot Off.
    assert!(matches!(
        core.crew_review_action(&bot_supervised, &out_of_lease_write)
            .await,
        Review::Deny(_)
    ));

    // 6. Whole-worktree grant ("**") auto-approves in-worktree writes when Autopilot is on,
    //    while still denying protected files.
    core.set_crew_autopilot_mode(&ModeScope::Repo(project.id.clone()), Mode::Full)
        .unwrap();
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child
            .get_mut("bot-child-lease")
            .unwrap()
            .owned_paths = vec!["**".to_owned()];
    }
    let crew_config_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: ".orbyn/crew.json".into(),
        summary: "Edit .orbyn/crew.json".into(),
        detail: json!({}),
        paths: vec![".orbyn/crew.json".into()],
    };
    assert_eq!(
        core.crew_review_action(&bot_supervised, &out_of_lease_write)
            .await,
        Review::Approved
    );
    // A relative target can resolve outside the checkout when engine_cwd differs.
    let mut other_cwd = scope(
        "bot-child-lease",
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    other_cwd.write_scope.as_mut().unwrap().engine_cwd = dir.path().to_path_buf();
    let outside_write = ActionAsk {
        kind: ActionKind::FileChange,
        target: "outside file.txt".into(),
        summary: "Edit file".into(),
        detail: json!({}),
        paths: vec!["outside file.txt".into()],
    };
    assert!(matches!(
        core.crew_review_action(&other_cwd, &outside_write).await,
        Review::Deny(ref msg) if msg.contains("leased worktree")
            && msg.contains("outside file.txt") && msg.contains("**")
    ));
    // `.env` and CI workflow files always require explicit human review (`Review::Person`,
    // never silent `Review::Pass`) even under `AutoEdits` / `FullAccess`, and `.orbyn/crew.json`
    // is denied fail-closed by hard rule N7.
    assert_eq!(
        core.crew_review_action(&bot_supervised, &protected_write)
            .await,
        Review::Person
    );
    assert!(matches!(
        core.crew_review_action(&bot_supervised, &crew_config_write)
            .await,
        Review::Deny(ref msg) if msg.contains("N7")
    ));

    // 7. Unparseable owned_paths fail closed on FileChange even in FullAccess.
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child
            .get_mut("bot-child-lease")
            .unwrap()
            .owned_paths = vec!["src/*.rs".to_owned()];
    }
    let bot_full = scope(
        "bot-child-lease",
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    assert!(matches!(
        core.crew_review_action(&bot_full, &in_lease_write).await,
        Review::Deny(_)
    ));

    // 8. Hard-rule command (e.g., force-push main) is denied even in FullAccess.
    assert!(matches!(
        core.crew_review_action(&bot_full, &command_ask("git push --force origin main"))
            .await,
        Review::Deny(_)
    ));

    core.runs.shutdown().await;
}
