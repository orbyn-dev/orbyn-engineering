use orbyn_contracts::{BotSessionState, RunState};

use super::*;
use crate::app::CoreConfig;
use crate::store::{Admission, NewProject, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::BotEffort;

fn test_core(dir: &std::path::Path) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn create_child(
    core: &Core,
    project_id: &str,
    cwd: &str,
    parent_id: &str,
    title: &str,
    relation: &str,
) -> Thread {
    core.store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: title.to_owned(),
            engine: "alpha".to_owned(),
            model: None,
            cwd: cwd.to_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent_id.to_owned()),
            relation: Some(relation.to_owned()),
            scratch: false,
        })
        .unwrap()
}

#[test]
fn parses_crew_subagent_bot_ids_and_rejects_chief_or_non_crew() {
    assert_eq!(
        parse_crew_subagent_bot_id("Crew @build").as_deref(),
        Some("build")
    );
    assert_eq!(
        parse_crew_subagent_bot_id("  crew  @review-2 ").as_deref(),
        Some("review-2")
    );
    assert_eq!(parse_crew_subagent_bot_id("Crew @chief"), None);
    assert_eq!(parse_crew_subagent_bot_id("Crew @Chief"), None);
    assert_eq!(parse_crew_subagent_bot_id("Crew@build"), None);
    assert_eq!(parse_crew_subagent_bot_id("Subagent worker"), None);
    assert_eq!(parse_crew_subagent_bot_id("🔥 emoji"), None);
}

#[test]
fn reconciles_persisted_subagent_bots_across_restart_with_names_worker_ids_and_statuses() {
    let dir = TempDir::new();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();

    let (parent_id, build_new_id, review_id, research_id, secops_id) = {
        let core = test_core(dir.path());
        let project = core
            .store
            .add_project(NewProject {
                path: &project_path,
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        // Save a global default roster naming custom bot `@secops` -> `SecOps`.
        let mut global = CrewGlobalSettings::default();
        global.default_roster.push(CrewBotConfig {
            id: "secops".to_owned(),
            name: "SecOps".to_owned(),
            role: CrewBotRole::Custom,
            face_shape: BotFaceShape::Arch,
            face_style: Default::default(),
            face_color: "#EF4444".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Default,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        });
        core.crew_save_global_settings(&global).unwrap();

        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Lead thread".into(),
                engine: "alpha".into(),
                model: None,
                cwd: project_path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        // Superseded older Crew @build child thread + newer completed Crew @build child thread.
        let build_old = create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @build",
            "subagent",
        );
        let old_run = core
            .store
            .admit_run(Admission {
                thread_id: &build_old.id,
                prompt: "old",
                actor: "crew",
            })
            .unwrap();
        core.store
            .finish_run(&old_run.id, RunState::Failed, Some("stale fail"))
            .unwrap();

        let build_new = create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @build",
            "subagent",
        );
        let build_run = core
            .store
            .admit_run(Admission {
                thread_id: &build_new.id,
                prompt: "build",
                actor: "crew",
            })
            .unwrap();
        core.store
            .finish_run(&build_run.id, RunState::Completed, None)
            .unwrap();

        // Failed Crew @review child thread.
        let review = create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @review",
            "subagent",
        );
        let review_run = core
            .store
            .admit_run(Admission {
                thread_id: &review.id,
                prompt: "review",
                actor: "crew",
            })
            .unwrap();
        core.store
            .finish_run(&review_run.id, RunState::Failed, Some("provider offline"))
            .unwrap();

        // Never-ran Crew @research child thread -> Idle.
        let research = create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @research",
            "subagent",
        );

        // Custom Crew @secops child thread -> Stopped on cancelled run.
        let secops = create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @secops",
            "subagent",
        );
        let secops_run = core
            .store
            .admit_run(Admission {
                thread_id: &secops.id,
                prompt: "audit",
                actor: "crew",
            })
            .unwrap();
        core.store
            .finish_run(&secops_run.id, RunState::Cancelled, None)
            .unwrap();

        // Non-Crew subagent and Crew @chief must not be reconciled as delegated bots.
        create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @chief",
            "subagent",
        );
        create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Plain subagent",
            "subagent",
        );
        create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            "Crew @forked",
            "fork",
        );

        (parent.id, build_new.id, review.id, research.id, secops.id)
    };

    // Re-open a fresh Core (simulating daemon restart with empty in-memory ThreadChannelService).
    let restarted = test_core(dir.path());
    assert!(
        restarted
            .crew
            .channels
            .thread_bots(&parent_id)
            .bots
            .is_empty()
    );

    let resp = restarted.crew_thread_bots(&parent_id).unwrap();
    let ids: Vec<&str> = resp.bots.iter().map(|b| b.bot_id.as_str()).collect();
    assert_eq!(ids, vec!["build", "research", "review", "secops"]);

    let build = resp.bots.iter().find(|b| b.bot_id == "build").unwrap();
    assert_eq!(build.bot_name, "Builder");
    assert_eq!(build.role, CrewBotRole::Builder);
    assert_eq!(build.state, BotSessionState::Dormant);
    assert_eq!(build.status_label, "Done");
    assert_eq!(
        build.worker_thread_id.as_deref(),
        Some(build_new_id.as_str())
    );
    assert_eq!(build.last_error, None);

    let review = resp.bots.iter().find(|b| b.bot_id == "review").unwrap();
    assert_eq!(review.bot_name, "Reviewer");
    assert_eq!(review.role, CrewBotRole::Reviewer);
    assert_eq!(review.state, BotSessionState::Dormant);
    assert_eq!(review.status_label, "Failed");
    assert_eq!(review.worker_thread_id.as_deref(), Some(review_id.as_str()));
    assert_eq!(review.last_error.as_deref(), Some("provider offline"));

    let research = resp.bots.iter().find(|b| b.bot_id == "research").unwrap();
    assert_eq!(research.bot_name, "Researcher");
    assert_eq!(research.role, CrewBotRole::Researcher);
    assert_eq!(research.state, BotSessionState::Dormant);
    assert_eq!(research.status_label, "Idle");
    assert_eq!(
        research.worker_thread_id.as_deref(),
        Some(research_id.as_str())
    );

    let secops = resp.bots.iter().find(|b| b.bot_id == "secops").unwrap();
    assert_eq!(secops.bot_name, "SecOps");
    assert_eq!(secops.role, CrewBotRole::Custom);
    assert_eq!(secops.status_label, "Stopped");
    assert_eq!(secops.worker_thread_id.as_deref(), Some(secops_id.as_str()));

    // SSE initial snapshot returns the exact same reconciled bots.
    let snapshot = restarted.crew_thread_channel_snapshot(&parent_id).unwrap();
    assert_eq!(snapshot.bots, resp.bots);
}

#[tokio::test]
async fn persisted_channel_bots_resolves_face_style_from_project_global_and_default() {
    use orbyn_contracts::{
        BotFaceStyle, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState,
    };

    let dir = TempDir::new();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();

    let core = test_core(dir.path());
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    // Global default face style is PeekABoo, and global roster sets Ahoge on `@secops`.
    let global = CrewGlobalSettings {
        default_face_style: BotFaceStyle::PeekABoo,
        default_roster: vec![CrewBotConfig {
            id: "secops".to_owned(),
            name: "SecOps".to_owned(),
            role: CrewBotRole::Custom,
            face_shape: BotFaceShape::Arch,
            face_style: BotFaceStyle::Ahoge,
            face_color: "#EF4444".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Default,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        }],
        ..CrewGlobalSettings::default()
    };
    core.crew_save_global_settings(&global).unwrap();

    // Project roster overrides `@build` with CoffeeHoodie; `@review` is omitted so it inherits default_face_style.
    core.store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project.id.clone(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: None,
                chief_comms_mode: None,
                work_mode: CrewWorkMode::Isolated,
                roster: vec![CrewBotConfig {
                    id: "build".to_owned(),
                    name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_style: BotFaceStyle::CoffeeHoodie,
                    face_color: "#4F8EF7".to_owned(),
                    provider: "claude".to_owned(),
                    model: "default".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: true,
                    enabled: true,
                    skill_profile: None,
                }],
                max_parallel_bots: 4,
                turn_budget: 20,
                chief_wake_ceiling: None,
                execution_policy: None,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                updated_at: None,
                bot_sunglasses: Default::default(),
            },
            "test",
        )
        .unwrap();

    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead thread".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    for title in ["Crew @build", "Crew @secops", "Crew @review"] {
        create_child(
            &core,
            &project.id,
            &project_path,
            &parent.id,
            title,
            "subagent",
        );
    }

    let bots = core.persisted_channel_bots(&parent.id).unwrap();
    let style_for = |id: &str| bots.iter().find(|b| b.bot_id == id).unwrap().face_style;
    assert_eq!(style_for("build"), BotFaceStyle::CoffeeHoodie);
    assert_eq!(style_for("secops"), BotFaceStyle::Ahoge);
    assert_eq!(style_for("review"), BotFaceStyle::PeekABoo);
}

#[test]
fn persisted_channel_bots_propagates_child_threads_store_error() {
    let dir = TempDir::new();
    let core = test_core(dir.path());
    let db_path = core.config.data_dir.join("orbyn.sqlite3");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("DROP TABLE threads")
        .unwrap();
    assert!(core.persisted_channel_bots("parent-1").is_err());
}
