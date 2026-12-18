//! The allocation request is advisory. The service owns the execution identities.
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotQueueItem, CrewBotConfig, CrewBotRole, CrewWorkMode, DelegationOrigin,
    ProjectCrewProfile,
};

use super::{TempDir, test_bot, test_profile};
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_runner::{append_writer_guidance, build_worker_prompt, parallel};
use crate::store::Store;

fn profile() -> ProjectCrewProfile {
    let mut builder = test_bot(BotEffort::High);
    builder.worktree_isolated = true;
    let mut profile = test_profile("project", builder);
    profile.work_mode = CrewWorkMode::Parallel;
    profile.max_parallel_bots = 3;
    profile
}

fn item(bot: &CrewBotConfig, path: &str) -> BotQueueItem {
    BotQueueItem {
        task_id: parallel::task_id(bot.id != "builder"),
        project_id: "project".into(),
        thread_id: "thread".into(),
        bot_id: bot.id.clone(),
        prompt: "Implement the assigned change".into(),
        cursor: 0,
        owned_paths: vec![path.into()],
        worktree_path: None,
        is_writer: true,
        depth: 0,
        origin: DelegationOrigin::ChiefOfStaff,
        batch_run_id: Some("turn".into()),
        provider: Some(bot.provider.clone()),
        model: Some(bot.model.clone()),
        effort: Some(bot.effort),
        enqueued_at: "2026-12-13T00:00:00Z".into(),
    }
}

fn allocate(
    scheduler: &BotDrainScheduler,
    profile: &ProjectCrewProfile,
    path: &str,
) -> Option<CrewBotConfig> {
    parallel::allocate(
        scheduler,
        profile,
        "thread",
        &profile.roster[0],
        &[path.to_owned()],
    )
}

#[test]
fn queued_and_acquiring_writers_count_before_the_first_edit() {
    let scheduler = BotDrainScheduler::new();
    let mut profile = profile();
    assert!(allocate(&scheduler, &profile, "api/**").is_none());
    scheduler
        .enqueue(item(&profile.roster[0], "api/**"))
        .unwrap();
    assert!(allocate(&scheduler, &profile, "api/export.rs").is_none());
    assert!(allocate(&scheduler, &profile, "**").is_none());
    let second = allocate(&scheduler, &profile, "client/**").unwrap();
    assert_eq!(second.name, "Builder · 2");
    assert!(second.id.starts_with("auto-builder-"));
    assert!(second.worktree_isolated);
    assert_eq!(second.effort, BotEffort::High);
    scheduler.enqueue(item(&second, "client/**")).unwrap();
    scheduler.try_acquire("thread", &second.id, 3).unwrap();
    assert!(allocate(&scheduler, &profile, "client/test.ts").is_none());
    let third = allocate(&scheduler, &profile, "docs/**").unwrap();
    assert_ne!(second.id, third.id);
    assert_eq!(third.name, "Builder · 3");
    scheduler.enqueue(item(&third, "docs/**")).unwrap();
    assert!(allocate(&scheduler, &profile, "another.txt").is_none());
    assert_eq!(profile.roster.len(), 1);
    profile.max_parallel_bots = 4;
    let mut other = item(&profile.roster[0], "other/**");
    other.thread_id = "other".into();
    scheduler.enqueue(other).unwrap();
    assert!(allocate(&scheduler, &profile, "another.txt").is_none());
}

#[test]
fn restored_work_requires_the_original_enabled_isolated_preset_and_real_lease() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e1").unwrap());
    let profile = profile();
    let second = {
        let scheduler = BotDrainScheduler::with_store(store.clone()).unwrap();
        scheduler
            .enqueue(item(&profile.roster[0], "api/**"))
            .unwrap();
        let second = allocate(&scheduler, &profile, "client/**").unwrap();
        scheduler.enqueue(item(&second, "client/**")).unwrap();
        second
    };
    let restored = BotDrainScheduler::with_store(store).unwrap();
    let queued = restored.queued_items("thread", &second.id).pop().unwrap();
    let resolve = |p: &ProjectCrewProfile| parallel::queued_config(p, &queued);
    assert_eq!(resolve(&profile).unwrap().id, second.id);
    assert!(build_worker_prompt(&second, &queued.task_id, 0, "work").contains("Do NOT spawn"));
    let mut changed = profile.clone();
    changed.roster[0].enabled = false;
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.roster[0].role = CrewBotRole::Reviewer;
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.roster[0].model = "other".into();
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.roster[0].worktree_isolated = false;
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.roster.push(second);
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.max_parallel_bots = 1;
    assert!(resolve(&changed).is_none());
    changed = profile.clone();
    changed.work_mode = CrewWorkMode::Isolated;
    assert!(resolve(&changed).is_none());
    for invalid in [
        BotQueueItem {
            depth: 1,
            ..queued.clone()
        },
        BotQueueItem {
            origin: DelegationOrigin::Human,
            ..queued.clone()
        },
        BotQueueItem {
            owned_paths: vec!["**".into()],
            ..queued.clone()
        },
        BotQueueItem {
            effort: Some(BotEffort::Low),
            ..queued.clone()
        },
        BotQueueItem {
            thread_id: "other".into(),
            ..queued.clone()
        },
        BotQueueItem {
            task_id: "untrusted".into(),
            ..queued.clone()
        },
    ] {
        assert!(parallel::queued_config(&profile, &invalid).is_none());
    }
}

#[test]
fn one_parallel_builder_can_split_work_but_an_isolated_project_stays_serial() {
    let mut profile = profile();
    let mut guidance = String::new();
    append_writer_guidance(&mut guidance, &profile, true);
    assert!(guidance.contains("parallel=true"));
    assert!(guidance.contains("Coding concurrency ceiling: 3."));
    profile.work_mode = CrewWorkMode::Isolated;
    guidance.clear();
    append_writer_guidance(&mut guidance, &profile, true);
    assert!(!guidance.contains("parallel=true"));
    assert!(guidance.contains("Use one writer at a time"));
}

#[tokio::test]
async fn continuity_hold_blocks_launch_until_a_matching_fallback_is_authorized() {
    use orbyn_contracts::{
        FallbackPolicyMode, FallbackTarget, ModelInfo, ProviderHoldReason, SetFallbackPolicyRequest,
    };

    let dir = TempDir::new();
    let model = |name: &str| ModelInfo {
        id: name.into(),
        label: name.into(),
        description: None,
        is_default: name == "alpha-big",
        custom: false,
        options: Vec::new(),
        input_modalities: vec!["text".into()],
        context_window: None,
        supports_tools: None,
        upgrade: None,
    };
    let core = super::stub_core(&dir, vec![model("alpha-big"), model("alpha-fast")]);
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "hold",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let bot = test_bot(BotEffort::Default);
    let mut queued = item(&bot, "src/main.rs");
    queued.project_id = project.id.clone();
    queued.model = Some("alpha-big".into());
    let statuses = core.engines.statuses(false).await.unwrap();
    core.crew_record_provider_hold(
        &project.id,
        "alpha",
        "alpha-big",
        ProviderHoldReason::RateLimit,
        "2099-01-01T00:00:00Z",
    )
    .unwrap();
    assert!(
        core.apply_worker_hold(&project.id, &bot, &mut queued, &statuses)
            .await
            .is_err()
    );
    assert_eq!(queued.model.as_deref(), Some("alpha-big"));
    core.crew_set_fallback_policy(
        &project.id,
        SetFallbackPolicyRequest {
            bot_id: bot.id.clone(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![FallbackTarget {
                provider: "alpha".into(),
                model: "alpha-fast".into(),
                effort: None,
            }],
            require_capability_parity: true,
        },
    )
    .unwrap();
    core.apply_worker_hold(&project.id, &bot, &mut queued, &statuses)
        .await
        .unwrap();
    assert_eq!(queued.model.as_deref(), Some("alpha-fast"));
}
