//! Order 3 Slice 2 fallback route parity and audit tests.

use super::*;

use crate::util::sha256_hex;

use orbyn_contracts::{
    BotEffort, BotQueueItem, CheckpointStatus, FallbackPolicyMode, FallbackTarget, ModelInfo,
    ProviderHoldReason, ReplaySafetyClass, SaveCheckpointRequest, SetFallbackPolicyRequest,
    SwitchEngine,
};

fn recover_events(core: &Core, thread: &str) -> Vec<serde_json::Value> {
    core.store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom { name, value } if name == "context.recovery" => Some(value),
            _ => None,
        })
        .collect()
}

fn model(name: &str) -> ModelInfo {
    ModelInfo {
        id: name.into(),
        label: name.into(),
        description: None,
        is_default: true,
        custom: false,
        options: Vec::new(),
        input_modalities: vec!["text".into()],
        context_window: None,
        supports_tools: None,
        upgrade: None,
    }
}

fn fallback_item(parent: &str, project: &str, bot: &str) -> BotQueueItem {
    BotQueueItem {
        task_id: "task-fallback".into(),
        thread_id: parent.into(),
        project_id: project.into(),
        bot_id: bot.into(),
        prompt: "work".into(),
        cursor: 0,
        owned_paths: Vec::new(),
        worktree_path: None,
        is_writer: false,
        depth: 0,
        origin: Default::default(),
        batch_run_id: None,
        provider: Some("claude-s2".into()),
        model: Some("claude-big".into()),
        effort: None,
        enqueued_at: "2026-12-18T00:00:00Z".into(),
    }
}

#[tokio::test]
async fn fallback_refuses_a_reduced_route_and_audits_the_effective_route() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    // Unique ids with the real provider families: the built-in drivers stay unavailable in tests.
    register_stub_family(
        &core,
        "claude-s2",
        Some("claude"),
        vec![model("claude-big")],
    );
    register_stub_family(&core, "codex-s2", Some("codex"), vec![model("codex-big")]);
    register_stub_family(
        &core,
        "custom-s2",
        Some("custom"),
        vec![model("custom-small")],
    );
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: root.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let mut bot = test_bot(BotEffort::Default);
    bot.provider = "claude-s2".into();
    bot.model = "claude-big".into();
    // L7: seed an older paused checkpoint first; the audit must name the newest one.
    let older = core
        .crew_save_worker_checkpoint(
            &project.id,
            SaveCheckpointRequest {
                run_id: "run-older".into(),
                bot_id: "builder".into(),
                thread_id: Some(parent.clone()),
                objective: "Older paused checkpoint".into(),
                completed_steps: Vec::new(),
                changed_files: Vec::new(),
                assumptions: Vec::new(),
                remaining_tasks: vec!["Older paused work.".into()],
                verified_evidence: Vec::new(),
                checkpoint_ref: Some("task-older".into()),
                replay_safety: ReplaySafetyClass::Unknown,
                interruption_reason: Some("provider_hold".into()),
                status: Some(CheckpointStatus::PausedForOwner),
            },
        )
        .unwrap();
    let checkpoint = core
        .crew_save_worker_checkpoint(
            &project.id,
            SaveCheckpointRequest {
                run_id: "run-prev".into(),
                bot_id: "builder".into(),
                thread_id: Some(parent.clone()),
                objective: "Reconcile interrupted Crew task task-fallback".into(),
                completed_steps: Vec::new(),
                changed_files: Vec::new(),
                assumptions: Vec::new(),
                remaining_tasks: vec!["Check prior effects before resuming this task.".into()],
                verified_evidence: Vec::new(),
                checkpoint_ref: Some("task-fallback".into()),
                replay_safety: ReplaySafetyClass::Unknown,
                interruption_reason: Some("provider_hold".into()),
                status: Some(CheckpointStatus::PausedForOwner),
            },
        )
        .unwrap();
    // Hold matching is case-insensitive, like continuity's is_target_held check.
    core.crew_record_provider_hold(
        &project.id,
        "CLAUDE-S2",
        "CLAUDE-BIG",
        ProviderHoldReason::RateLimit,
        "2099-01-01T00:00:00Z",
    )
    .unwrap();
    core.crew_set_fallback_policy(
        &project.id,
        SetFallbackPolicyRequest {
            bot_id: "builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![
                FallbackTarget {
                    provider: "custom-s2".into(),
                    model: "custom-small".into(),
                    effort: None,
                },
                FallbackTarget {
                    provider: "codex-s2".into(),
                    model: "codex-big".into(),
                    effort: None,
                },
            ],
            require_capability_parity: true,
        },
    )
    .unwrap();
    let statuses = core.engines.statuses(false).await.unwrap();
    let mut item = fallback_item(&parent, &project.id, &bot.id);
    core.apply_worker_hold(&project.id, &bot, &mut item, &statuses)
        .await
        .unwrap();
    // The target that dropped compaction capability was refused; the capable target carried it.
    assert_eq!(item.provider.as_deref(), Some("codex-s2"));
    assert_eq!(item.model.as_deref(), Some("codex-big"));
    let events = recover_events(&core, &parent);
    let refused = events
        .iter()
        .find(|event| event["code"] == "unsupported_route")
        .unwrap_or_else(|| panic!("missing refusal record: {events:?}"));
    assert_eq!(refused["routeOwner"], "unsupported");
    assert_eq!(refused["routeVersion"], "acp-available-commands");
    assert_eq!(refused["owner"], "unsupported");
    assert_eq!(refused["run"], serde_json::Value::Null);
    let audits = core.store.list_audit(Some(&parent), 20).unwrap();
    let fallback = audits
        .iter()
        .find(|audit| audit.action == "crew.continuity.fallback_authorized")
        .expect("fallback audit row");
    assert_eq!(fallback.detail["recoveryRoute"]["owner"], "native_auto");
    assert_eq!(
        fallback.detail["recoveryRoute"]["version"],
        "codex-app-server"
    );
    // Codex is native-auto for both manual /compact and automatic compaction.
    assert_eq!(
        fallback.detail["recoveryRoute"]["manual"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(fallback.detail["checkpointId"], checkpoint.id);
    // Both paused checkpoints are preserved; the audit names the newest one (L7 ordering).
    let checkpoints = core
        .store
        .list_crew_worker_checkpoints(&project.id)
        .unwrap();
    assert_eq!(checkpoints.len(), 2);
    assert!(
        checkpoints.iter().any(|row| {
            row.id == checkpoint.id && row.status == CheckpointStatus::PausedForOwner
        })
    );
    assert!(
        checkpoints
            .iter()
            .any(|row| { row.id == older.id && row.status == CheckpointStatus::PausedForOwner })
    );

    // With only the reduced target configured, the switch is refused and nothing changes.
    core.crew_set_fallback_policy(
        &project.id,
        SetFallbackPolicyRequest {
            bot_id: "builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![FallbackTarget {
                provider: "custom-s2".into(),
                model: "custom-small".into(),
                effort: None,
            }],
            require_capability_parity: true,
        },
    )
    .unwrap();
    let mut second = fallback_item(&parent, &project.id, &bot.id);
    assert!(
        core.apply_worker_hold(&project.id, &bot, &mut second, &statuses)
            .await
            .is_err()
    );
    assert_eq!(second.provider.as_deref(), Some("claude-s2"));
    assert_eq!(second.model.as_deref(), Some("claude-big"));
    let audits = core.store.list_audit(Some(&parent), 20).unwrap();
    assert_eq!(
        audits
            .iter()
            .filter(|audit| audit.action == "crew.continuity.fallback_authorized")
            .count(),
        1,
        "a refused fallback writes no authorization audit"
    );
}

#[tokio::test]
async fn restart_session_and_engine_switch_record_handoff_checkpoints() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    register_stub_family(&core, "codex-s2", Some("codex"), vec![model("codex-big")]);
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: root.to_str().unwrap(),
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "handoff".into(),
            engine: "alpha".into(),
            model: None,
            cwd: root.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    // Durable conversation text so the handoff carries real facts.
    core.store
        .append_thread_event(
            &thread,
            &AgUiEvent::TextMessageStart {
                message_id: "m1".into(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    core.store
        .append_thread_event(
            &thread,
            &AgUiEvent::TextMessageContent {
                message_id: "m1".into(),
                delta: "work summary".into(),
            },
        )
        .unwrap();

    // Explicit fresh-session/continue: keeps the handoff and records it as a closed checkpoint.
    core.restart_session(&thread, "tester").unwrap();
    let handoff = core.store.recovery_handoff(&thread).unwrap();
    assert!(handoff.contains("work summary"), "{handoff:?}");
    let events = recover_events(&core, &thread);
    let reset = events.last().unwrap();
    assert_eq!(reset["code"], "checkpoint_saved");
    assert_eq!(reset["handoffDigest"], sha256_hex(handoff.as_bytes()));
    assert_eq!(reset["generation"], format!("thread:alpha:{thread}"));
    assert_eq!(reset["routeOwner"], "unsupported");
    assert_eq!(reset["routeVersion"], "acp-available-commands");
    assert!(reset.get("routeChange").is_none());

    // Engine switch: same handoff, new generation and the route change recorded on the record.
    core.switch_engine(
        &thread,
        &SwitchEngine {
            engine: "codex-s2".into(),
            model: Some("codex-big".into()),
            effort: None,
            options: Default::default(),
        },
        "tester",
    )
    .unwrap();
    let switched = core.store.thread(&thread).unwrap();
    assert_eq!(switched.engine, "codex-s2");
    let events = recover_events(&core, &thread);
    let change = events.last().unwrap();
    assert_eq!(change["code"], "checkpoint_saved");
    assert_eq!(change["generation"], format!("thread:codex-s2:{thread}"));
    assert_eq!(change["routeOwner"], "native_auto");
    assert_eq!(change["routeVersion"], "codex-app-server");
    assert_eq!(change["routeChange"]["fromOwner"], "unsupported");
    assert_eq!(
        change["routeChange"]["fromVersion"],
        "acp-available-commands"
    );
    assert_eq!(change["routeChange"]["toOwner"], "native_auto");
    assert_eq!(change["routeChange"]["toVersion"], "codex-app-server");
    assert_eq!(change["handoffDigest"], sha256_hex(handoff.as_bytes()));
    // The handoff is preserved for the next run; no new table or handoff copy was invented.
    assert_eq!(core.store.recovery_handoff(&thread).unwrap(), handoff);
}
