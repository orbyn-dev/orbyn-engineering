use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, PermissionMode, ProjectCrewProfile,
    UpdateThread,
};

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::agents::permission_modes::offered;
use crate::crew::channel_runner::{
    append_writer_guidance, build_worker_prompt, inherited_bot_permission_mode,
};
use crate::crew::profile::{bot_effort_wire, goal_roster_readiness};

#[tokio::test]
async fn inherited_bot_permission_mode_clamps_to_driver_capabilities() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let mut parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let all_modes = PermissionMode::ALL;
    let opencode_modes = offered("opencode");
    let kiro_modes = offered("kiro");

    let cases = [
        (
            PermissionMode::FullAccess,
            PermissionMode::FullAccess,
            PermissionMode::FullAccess,
            PermissionMode::NoApprovals,
        ),
        (
            PermissionMode::Auto,
            PermissionMode::Auto,
            PermissionMode::Supervised,
            PermissionMode::NoApprovals,
        ),
        (
            PermissionMode::AutoEdits,
            PermissionMode::AutoEdits,
            PermissionMode::AutoEdits,
            PermissionMode::NoApprovals,
        ),
        (
            PermissionMode::Supervised,
            PermissionMode::Supervised,
            PermissionMode::Supervised,
            PermissionMode::NoApprovals,
        ),
        (
            PermissionMode::NoApprovals,
            PermissionMode::Supervised,
            PermissionMode::Supervised,
            PermissionMode::NoApprovals,
        ),
    ];

    for (parent_mode, expected_all, expected_opencode, expected_kiro) in cases {
        let updated = core
            .store
            .update_thread(
                &parent.id,
                &UpdateThread {
                    permission_mode: Some(parent_mode),
                    ..Default::default()
                },
                "test",
            )
            .unwrap();
        assert_eq!(
            inherited_bot_permission_mode(&updated, &all_modes),
            expected_all,
            "ALL for {parent_mode:?}"
        );
        assert_eq!(
            inherited_bot_permission_mode(&updated, &opencode_modes),
            expected_opencode,
            "opencode for {parent_mode:?}"
        );
        assert_eq!(
            inherited_bot_permission_mode(&updated, &kiro_modes),
            expected_kiro,
            "kiro for {parent_mode:?}"
        );
    }

    parent.lifecycle = None;
    assert_eq!(
        inherited_bot_permission_mode(&parent, &all_modes),
        PermissionMode::Supervised
    );
    assert_eq!(
        inherited_bot_permission_mode(&parent, &opencode_modes),
        PermissionMode::Supervised
    );
    assert_eq!(
        inherited_bot_permission_mode(&parent, &kiro_modes),
        PermissionMode::NoApprovals
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn chief_of_staff_context_directs_crew_delegate_and_bans_internal_subagents_and_legacy_route()
{
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: &dir.path().to_string_lossy(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let reviewer = CrewBotConfig {
        id: "review".into(),
        name: "Review Bot".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let researcher = CrewBotConfig {
        id: "research".into(),
        name: "Research Bot".into(),
        role: CrewBotRole::Researcher,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#06B6D4".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let builder = CrewBotConfig {
        id: "build".into(),
        name: "Build Bot".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: true,
        enabled: true,
        skill_profile: None,
    };
    let mut disabled = test_bot(BotEffort::Low);
    disabled.id = "hidden".into();
    disabled.name = "Hidden Bot".into();
    disabled.enabled = false;

    let mut profile = test_profile(&project.id, reviewer);
    profile.roster.push(researcher);
    profile.roster.push(builder);
    profile.roster.push(disabled);
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    let ctx = core
        .chief_of_staff_context(&thread)
        .expect("chief of staff context in Ready Team mode");
    assert!(ctx.contains("<chief_of_staff_coordinator>"), "{ctx}");
    assert!(ctx.contains("</chief_of_staff_coordinator>"), "{ctx}");
    assert!(ctx.contains("crew_delegate"), "{ctx}");
    assert!(
        ctx.contains("explore") && ctx.contains("task") && ctx.contains("Agent"),
        "{ctx}"
    );
    assert!(ctx.contains("crew_route"), "{ctx}");
    assert!(
        ctx.contains("orbyn_thread_wait") && ctx.contains("automatically wakes"),
        "{ctx}"
    );
    assert!(
        ctx.contains("`bot`: `review`") && ctx.contains("`@review`"),
        "{ctx}"
    );
    assert!(
        ctx.contains("code reviews, PR/diff reviews, bug and security audits"),
        "{ctx}"
    );
    assert!(
        ctx.contains("`bot`: `research`") && ctx.contains("`@research`"),
        "{ctx}"
    );
    assert!(
        ctx.contains("codebase audits, exploration, investigation, and research"),
        "{ctx}"
    );
    assert!(
        ctx.contains("`bot`: `build`") && ctx.contains("`@build`"),
        "{ctx}"
    );
    assert!(
        ctx.contains("code edits, feature implementation, and bug fixes"),
        "{ctx}"
    );
    assert!(
        ctx.contains("sem_impact")
            && ctx.contains("sem_find")
            && ctx.contains("sem_diff")
            && ctx.contains("sem_certify")
            && ctx.contains("SingleWriteLease"),
        "{ctx}"
    );
    assert!(ctx.contains("Implementation bot IDs: build."), "{ctx}");
    assert!(ctx.contains("Use one writer at a time"), "{ctx}");
    assert!(!ctx.contains("Hidden Bot"), "{ctx}");
    let request = "Change the default theme";
    assert_eq!(core.crew_turn_context(&thread, request, &[]).unwrap(), ctx);
    core.store.trust_project(&project.id, "test").unwrap();
    let planning = core.crew_turn_context(&thread, request, &[]).unwrap();
    assert!(planning.contains("Synthetic Theme model only"));
    let wake = "<crew-bot-results>Change the default theme</crew-bot-results>";
    assert_eq!(core.crew_turn_context(&thread, wake, &[]).unwrap(), ctx);
    core.runs.shutdown().await;
}

#[test]
fn goal_roster_separates_workers_from_verifiers_and_ignores_disabled_bots_and_chief() {
    let bot = |id: &str, role: CrewBotRole| CrewBotConfig {
        id: id.into(),
        role,
        provider: "codex".into(),
        worktree_isolated: true,
        ..test_bot(BotEffort::Default)
    };
    let mut profile = test_profile("project", bot("CHIEF", CrewBotRole::Builder));
    profile.roster.extend([
        bot("research", CrewBotRole::Researcher),
        bot("qa", CrewBotRole::Tester),
        CrewBotConfig {
            enabled: false,
            ..bot("hidden", CrewBotRole::Reviewer)
        },
        CrewBotConfig {
            provider: "alpha".into(),
            ..bot("review", CrewBotRole::Reviewer)
        },
    ]);
    let ready = goal_roster_readiness(&profile);
    assert_eq!(ready.workers, 1);
    assert_eq!(ready.writer_capacity(4, true), 0);
    assert!(ready.has_codex_tester);
    assert!(!ready.has_codex_reviewer);
    let mut text = String::new();
    append_writer_guidance(&mut text, &profile, true);
    assert!(text.contains("No implementation writer is configured"));
    profile.roster[2].enabled = false;
    profile.roster[3].enabled = true;
    let ready = goal_roster_readiness(&profile);
    assert!(!ready.has_codex_tester);
    assert!(ready.has_codex_reviewer);
}

#[test]
fn parallel_guidance_requires_distinct_isolated_writers_and_project_capacity() {
    let mut first = test_bot(BotEffort::Default);
    first.worktree_isolated = true;
    let mut profile = test_profile("project", first.clone());
    profile.roster.push(CrewBotConfig {
        id: "ui".into(),
        role: CrewBotRole::Designer,
        ..first
    });
    let guidance = |profile: &ProjectCrewProfile, worktrees| {
        let mut text = String::new();
        append_writer_guidance(&mut text, profile, worktrees);
        text
    };
    let text = guidance(&profile, true);
    assert!(text.contains("Implementation bot IDs: builder, ui."));
    assert!(text.contains("Coding concurrency ceiling: 2."));
    assert!(text.contains("disjoint owned_paths"));
    assert!(text.contains("one serial queue"));
    assert!(guidance(&profile, false).contains("Use one writer at a time"));
    profile.max_parallel_bots = 1;
    assert!(guidance(&profile, true).contains("Use one writer at a time"));
    profile.max_parallel_bots = 4;
    profile.roster[1].worktree_isolated = false;
    let text = guidance(&profile, true);
    assert!(text.contains("Implementation bot IDs: builder."));
    assert!(text.contains("Use one writer at a time"));
}

#[test]
fn build_worker_prompt_includes_role_aware_sem_guidance() {
    let make_bot = |id: &str, name: &str, role: CrewBotRole| CrewBotConfig {
        id: id.into(),
        name: name.into(),
        role,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#06B6D4".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };

    let researcher = build_worker_prompt(
        &make_bot("research", "Researcher", CrewBotRole::Researcher),
        "t-1",
        0,
        "Audit auth",
    );
    assert!(
        researcher.contains("sem_find") && researcher.contains("sem_impact"),
        "{researcher}"
    );
    assert!(researcher.contains("available"), "{researcher}");

    let builder = build_worker_prompt(
        &make_bot("build", "Builder", CrewBotRole::Builder),
        "t-2",
        0,
        "Fix parser",
    );
    assert!(
        builder.contains("sem_find")
            && builder.contains("sem_impact")
            && builder.contains("sem_diff"),
        "{builder}"
    );

    let reviewer = build_worker_prompt(
        &make_bot("review", "Reviewer", CrewBotRole::Reviewer),
        "t-3",
        0,
        "Review diff",
    );
    assert!(
        reviewer.contains("sem_certify")
            && reviewer.contains("sem_diff")
            && reviewer.contains("sem_impact")
            && reviewer.contains("sem_find"),
        "{reviewer}"
    );

    let custom = build_worker_prompt(
        &make_bot("custom", "Custom", CrewBotRole::Custom),
        "t-4",
        1,
        "Helper task",
    );
    assert!(
        custom.contains("sem_find") && custom.contains("sem_certify"),
        "{custom}"
    );
}

#[test]
fn bot_effort_wire_maps_all_six_variants() {
    assert_eq!(bot_effort_wire(BotEffort::Default), None);
    assert_eq!(bot_effort_wire(BotEffort::Low), Some("low"));
    assert_eq!(bot_effort_wire(BotEffort::Medium), Some("medium"));
    assert_eq!(bot_effort_wire(BotEffort::High), Some("high"));
    assert_eq!(bot_effort_wire(BotEffort::ExtraHigh), Some("xhigh"));
    assert_eq!(bot_effort_wire(BotEffort::Max), Some("max"));
}

#[tokio::test]
async fn chief_of_staff_context_includes_computer_use_ladder_only_when_enabled() {
    use orbyn_contracts::{ComputerMode, ComputerUseConfig};

    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let profile = test_profile(&project.id, test_bot(BotEffort::Medium));
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();

    let off_ctx = core.chief_of_staff_context(&thread).unwrap();
    assert!(!off_ctx.contains("<computer_use>"), "{off_ctx}");

    core.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::GuideOnly,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();
    let guide_ctx = core.chief_of_staff_context(&thread).unwrap();
    assert_eq!(
        guide_ctx.matches("<computer_use>").count(),
        1,
        "{guide_ctx}"
    );
    assert!(guide_ctx.contains("Guide-only"), "{guide_ctx}");
    assert!(guide_ctx.contains("computer_list_apps"), "{guide_ctx}");
    assert!(guide_ctx.contains("computer_observe_window"), "{guide_ctx}");
    assert!(guide_ctx.contains("computer_annotate"), "{guide_ctx}");
    assert!(!guide_ctx.contains("computer_ax_action"), "{guide_ctx}");
    assert!(
        guide_ctx.contains("Delegated Crew bots are barred from calling `computer_*` tools"),
        "{guide_ctx}"
    );
    assert!(
        guide_ctx.contains("Priority 1 — Code, files, Git, tests, APIs:"),
        "{guide_ctx}"
    );
    assert!(
        guide_ctx.contains("Priority 2 — Localhost & web checks:"),
        "{guide_ctx}"
    );
    assert!(
        guide_ctx.contains("Priority 3 — Native GUI apps & visual guidance:"),
        "{guide_ctx}"
    );
    assert!(guide_ctx.contains("</computer_use>"), "{guide_ctx}");

    core.store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: true,
        })
        .unwrap();
    let controlled_ctx = core.chief_of_staff_context(&thread).unwrap();
    assert_eq!(
        controlled_ctx.matches("<computer_use>").count(),
        1,
        "{controlled_ctx}"
    );
    assert!(controlled_ctx.contains("Controlled"), "{controlled_ctx}");
    for tool in [
        "computer_ax_action",
        "computer_pointer",
        "computer_browser_navigate",
        "computer_browser_click",
        "computer_desktop",
    ] {
        assert!(
            controlled_ctx.contains(tool),
            "{tool} missing: {controlled_ctx}"
        );
    }
    assert!(
        controlled_ctx.contains("Delegated Crew bots are barred from calling `computer_*` tools"),
        "{controlled_ctx}"
    );
    assert!(controlled_ctx.contains("Priority 1"), "{controlled_ctx}");
    assert!(controlled_ctx.contains("Priority 2"), "{controlled_ctx}");
    assert!(controlled_ctx.contains("Priority 3"), "{controlled_ctx}");

    core.runs.shutdown().await;
}
