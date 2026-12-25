use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    ActionKind, BotEffort, BotFaceShape, CreatePolicyRule, CrewBotConfig, CrewBotRole,
    CrewThreadMode, CrewWorkMode, DelegationOrigin, PermissionMode, PolicyEffect,
    ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;

use super::{command_ask, scope, test_core};
use crate::CoreConfig;
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::governance::approvals::{ActionAsk, Review};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

#[tokio::test]
async fn team_mode_chief_of_staff_enforces_small_edit_cap_with_solo_and_no_builder_fallbacks() {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    for f in ["a.rs", "b.rs", "c.rs", "d.rs"] {
        std::fs::write(worktree.join("src").join(f), "// file\n").unwrap();
    }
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
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "codex".into(),
            cwd: worktree.to_string_lossy().into_owned(),
            worktree: None,
            model: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let builder = CrewBotConfig {
        id: "build".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "codex".into(),
        model: "default".into(),
        effort: BotEffort::High,
        worktree_isolated: true,
        enabled: true,
        skill_profile: None,
    };
    let reviewer = CrewBotConfig {
        id: "review".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "claude".into(),
        model: "default".into(),
        effort: BotEffort::High,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut profile = ProjectCrewProfile {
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
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![builder.clone(), reviewer.clone()],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    let file_ask = |rel: &str| ActionAsk {
        kind: ActionKind::FileChange,
        target: rel.to_owned(),
        summary: format!("Edit {rel}"),
        detail: json!({}),
        paths: vec![rel.to_owned()],
    };

    // 1. Ready Team mode + enabled Builder: up to 2 distinct files pass, 3rd file is denied.
    let mut run1 = scope(
        &parent.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    run1.run_id = "run-cos-1".into();
    assert_eq!(
        core.crew_review_action(&run1, &file_ask("src/a.rs")).await,
        Review::Pass
    );
    // Re-editing file 1 stays within 2 distinct files.
    assert_eq!(
        core.crew_review_action(&run1, &file_ask("src/a.rs")).await,
        Review::Pass
    );
    assert_eq!(
        core.crew_review_action(&run1, &file_ask("src/b.rs")).await,
        Review::Pass
    );
    // 3rd distinct file is denied with structured guidance naming crew_delegate & Builder.
    assert!(matches!(
        core.crew_review_action(&run1, &file_ask("src/c.rs")).await,
        Review::Deny(ref msg)
            if msg.contains("crew_delegate") && msg.contains("build") && msg.contains("Solo")
    ));
    // Shell redirect write to 3rd file is also denied, while coordinator git commands pass.
    assert!(matches!(
        core.crew_review_action(&run1, &command_ask("echo hi > src/c.rs"))
            .await,
        Review::Deny(ref msg) if msg.contains("crew_delegate")
    ));
    assert_eq!(
        core.crew_review_action(&run1, &command_ask("git status --short"))
            .await,
        Review::Pass
    );
    assert!(matches!(
        core.crew_review_action(&run1, &command_ask("git apply fix.patch"))
            .await,
        Review::Deny(ref msg) if msg.contains("crew_delegate")
    ));

    // 2. Releasing a denied provisional reservation frees its slot for a subsequent edit.
    let mut run2 = scope(
        &parent.id,
        &project.id,
        PermissionMode::Supervised,
        &worktree,
    );
    run2.run_id = "run-cos-2".into();
    assert_eq!(
        core.crew_review_action(&run2, &file_ask("src/a.rs")).await,
        Review::Pass
    );
    core.release_chief_of_staff_write_reservation(&run2, &file_ask("src/a.rs"));
    assert_eq!(
        core.crew_review_action(&run2, &file_ask("src/b.rs")).await,
        Review::Pass
    );
    assert_eq!(
        core.crew_review_action(&run2, &file_ask("src/c.rs")).await,
        Review::Pass
    );
    assert!(matches!(
        core.crew_review_action(&run2, &file_ask("src/d.rs")).await,
        Review::Deny(_)
    ));

    // 3. Single multi-file FileChange touching 3 files at once is denied immediately.
    let mut run3 = scope(
        &parent.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    run3.run_id = "run-cos-3".into();
    let batch_ask = ActionAsk {
        kind: ActionKind::FileChange,
        target: "src/a.rs".into(),
        summary: "Edit 3 files".into(),
        detail: json!({}),
        paths: vec!["src/a.rs".into(), "src/b.rs".into(), "src/c.rs".into()],
    };
    assert!(matches!(
        core.crew_review_action(&run3, &batch_ask).await,
        Review::Deny(ref msg) if msg.contains("crew_delegate")
    ));

    // 4. No-Builder fallback: when only read-only bots (Reviewer) are enabled, CoS is NOT blocked.
    let mut no_builder = profile.clone();
    no_builder.roster = vec![reviewer];
    core.store
        .save_project_crew_profile(&no_builder, "test")
        .unwrap();
    assert_eq!(
        core.crew_review_action(&run3, &batch_ask).await,
        Review::Pass
    );

    // 5. Solo-mode passthrough: even with Builder enabled, Solo mode allows direct multi-file edits.
    profile.default_thread_mode = Some(CrewThreadMode::Solo);
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    assert_eq!(
        core.crew_review_action(&run3, &batch_ask).await,
        Review::Pass
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn approval_gate_holds_env_and_ci_under_full_access_and_releases_denied_cos_reservations() {
    let dir = TempDir::new();
    let worktree = dir.path().join("repo");
    std::fs::create_dir_all(worktree.join(".github/workflows")).unwrap();
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::write(worktree.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(worktree.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
    for f in ["a.rs", "b.rs", "c.rs"] {
        std::fs::write(worktree.join("src").join(f), "// ok\n").unwrap();
    }

    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.approval_timeout = Duration::from_millis(80);
    let core = Arc::new(Core::open(config).unwrap());
    core.gate
        .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
    core.gate
        .bind_lease(Arc::new(crate::crew::LeaseGuard(Arc::downgrade(&core))));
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
    core.store.trust_project(&project.id, "test").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "codex".into(),
            cwd: worktree.to_string_lossy().into_owned(),
            worktree: None,
            model: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @build".into(),
            engine: "codex".into(),
            cwd: worktree.to_string_lossy().into_owned(),
            worktree: None,
            model: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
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
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![CrewBotConfig {
            id: "build".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_style: Default::default(),
            face_color: "#4F8EF7".into(),
            provider: "codex".into(),
            model: "default".into(),
            effort: BotEffort::High,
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

    let bot_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &bot_child.id,
            prompt: "run",
            actor: "test",
        })
        .unwrap();
    {
        let mut reg = core
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reg.active_by_child.insert(
            bot_child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "build".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-gate-1".into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: Some("run-parent".into()),
                caller_thread_id: None,
                worktree: Some(worktree.to_string_lossy().into_owned()),
                owned_paths: vec!["**".to_owned()],
                engine: "codex".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
            },
        );
    }

    // 1. Under FullAccess, WholeWorktree edits to .env and .github/workflows/ci.yml must NOT
    //    auto-approve; ApprovalGate holds them for human decision (expiring on timeout here).
    let mut bot_full = scope(
        &bot_child.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    bot_full.run_id = bot_run.id.clone();
    for target in [".env", ".github/workflows/ci.yml"] {
        let ask = ActionAsk {
            kind: ActionKind::FileChange,
            target: target.into(),
            summary: format!("Edit {target}"),
            detail: json!({}),
            paths: vec![target.into()],
        };
        let verdict = core.gate.request(&bot_full, ask).await;
        assert!(
            !verdict.is_allowed(),
            "WholeWorktree edit to {target} must not auto-allow under FullAccess"
        );
    }

    // 2. Policy-denied Chief of Staff edit releases its provisional reservation via note_denied
    //    so two subsequent allowed edits still succeed within the 2-file threshold.
    let cos_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &parent.id,
            prompt: "edit",
            actor: "test",
        })
        .unwrap();
    let blocked_abs = worktree.join("src/a.rs").to_string_lossy().into_owned();
    core.store
        .add_rule(
            &CreatePolicyRule {
                note: Some("block a.rs".into()),
                kind: ActionKind::FileChange,
                pattern: blocked_abs,
                engine: None,
                effect: PolicyEffect::Deny,
            },
            "test",
        )
        .unwrap();
    let mut cos_full = scope(
        &parent.id,
        &project.id,
        PermissionMode::FullAccess,
        &worktree,
    );
    cos_full.run_id = cos_run.id.clone();

    let make_ask = |rel: &str| ActionAsk {
        kind: ActionKind::FileChange,
        target: rel.to_owned(),
        summary: format!("Edit {rel}"),
        detail: json!({}),
        paths: vec![rel.to_owned()],
    };
    assert!(
        !core
            .gate
            .request(&cos_full, make_ask("src/a.rs"))
            .await
            .is_allowed()
    );
    assert!(
        core.gate
            .request(&cos_full, make_ask("src/b.rs"))
            .await
            .is_allowed()
    );
    assert!(
        core.gate
            .request(&cos_full, make_ask("src/c.rs"))
            .await
            .is_allowed()
    );

    core.runs.shutdown().await;
}
