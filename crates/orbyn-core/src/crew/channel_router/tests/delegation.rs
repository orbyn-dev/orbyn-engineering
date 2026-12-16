use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotQueueItem, BotSessionState, CrewBotConfig, CrewBotRole,
    CrewGlobalSettings, DelegationOrigin, ThreadChannelState, ThreadRouteTarget,
};

use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;
use crate::error::CoreError;

use super::{post_req, ready_profile};

#[test]
fn dispatch_bot_delegation_enforces_strict_depth_one_retired_and_preserves_summary_fields() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let mut rx = svc.subscribe();
    let profile = ready_profile();
    let builder = &profile.roster[0];
    let reviewer = &profile.roster[1];

    // Depth > CREW_MAX_DEPTH (1) rejected
    let err = svc
        .dispatch_bot_delegation(
            "th-del",
            &profile,
            builder,
            "too deep",
            vec!["src/lib.rs".to_owned()],
            2,
        )
        .unwrap_err();
    assert!(err.to_string().contains("StrictDepthOne"));

    // Depth 1 allowed, sets writer & IndependentReviewGate for builder
    let (task_id, snap, bots) = svc
        .dispatch_bot_delegation(
            "th-del",
            &profile,
            builder,
            "fix module",
            vec!["crates/orbyn-core/src/crew/mod.rs".to_owned()],
            1,
        )
        .unwrap();
    assert!(!task_id.is_empty());
    assert_eq!(snap.state, BotSessionState::Queued);
    assert_eq!(bots.len(), 1);
    assert_eq!(
        bots[0].owned_paths,
        vec!["crates/orbyn-core/src/crew/mod.rs"]
    );
    assert!(matches!(
        svc.close_substantial_work("th-del"),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));
    assert_eq!(svc.active_bots("th-del").len(), 1);
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.state, ThreadChannelState::Dispatched);

    // Transition builder to Executing and populate live fields, then enqueue another task
    // to verify summary_from_config preserves existing live fields.
    let acq = sched.try_acquire("th-del", "builder", 4).unwrap();
    svc.sync_bot_acquiring("th-del", "builder", &acq);
    let exec = sched.grant_execution("th-del", "builder").unwrap();
    svc.sync_bot_executing(
        "th-del",
        "builder",
        &exec,
        "child-th-1",
        Some("/wt/b".to_owned()),
        vec!["crates/orbyn-core/src/crew/mod.rs".to_owned()],
        None,
    );
    svc.record_bot_context_percent("th-del", "builder", Some(55));
    let (_, _, bots2) = svc
        .dispatch_bot_delegation(
            "th-del",
            &profile,
            builder,
            "second queued task",
            vec!["other.rs".to_owned()],
            0,
        )
        .unwrap();
    assert_eq!(bots2[0].worker_thread_id.as_deref(), Some("child-th-1"));
    assert_eq!(bots2[0].worktree.as_deref(), Some("/wt/b"));
    assert_eq!(bots2[0].context_percent, Some(55));
    assert_eq!(
        bots2[0].owned_paths,
        vec!["crates/orbyn-core/src/crew/mod.rs"]
    );

    // Retired session is rejected
    sched.register_dormant("th-ret", "proj-1", "reviewer");
    sched.retire_session("th-ret", "reviewer").unwrap();
    let err = svc
        .dispatch_bot_delegation("th-ret", &profile, reviewer, "review", vec![], 0)
        .unwrap_err();
    assert!(err.to_string().contains("retired"));
}

#[test]
fn delegation_origin_and_batch_id_distinguish_human_mentions_cos_and_sub_bots() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let builder = profile.roster.iter().find(|b| b.id == "builder").unwrap();
    let reviewer = profile.roster.iter().find(|b| b.id == "reviewer").unwrap();

    svc.post("th-orig", &post_req("@builder fix"), &profile, &global)
        .unwrap();
    let mut drawer = post_req("check diff");
    drawer.target_bot_id = Some("reviewer".to_owned());
    svc.post("th-orig", &drawer, &profile, &global).unwrap();

    let builder_items = sched.queued_items("th-orig", "builder");
    assert_eq!(builder_items.len(), 1);
    assert_eq!(builder_items[0].origin, DelegationOrigin::Human);
    assert_eq!(builder_items[0].batch_run_id, None);

    let reviewer_items = sched.queued_items("th-orig", "reviewer");
    assert_eq!(reviewer_items.len(), 1);
    assert_eq!(reviewer_items[0].origin, DelegationOrigin::Human);
    assert_eq!(reviewer_items[0].batch_run_id, None);

    svc.dispatch_bot_delegation_with_origin(
        "th-cos-orig",
        &profile,
        builder,
        "implement feature",
        vec!["src/**".to_owned()],
        0,
        DelegationOrigin::ChiefOfStaff,
        Some("run-parent-1".to_owned()),
    )
    .unwrap();
    let cos_items = sched.queued_items("th-cos-orig", "builder");
    assert_eq!(cos_items.len(), 1);
    assert_eq!(cos_items[0].origin, DelegationOrigin::ChiefOfStaff);
    assert_eq!(cos_items[0].batch_run_id.as_deref(), Some("run-parent-1"));

    svc.dispatch_bot_delegation_with_origin(
        "th-cos-orig",
        &profile,
        reviewer,
        "verify patch",
        Vec::new(),
        1,
        DelegationOrigin::Bot {
            bot_id: "builder".to_owned(),
        },
        None,
    )
    .unwrap();
    let sub_items = sched.queued_items("th-cos-orig", "reviewer");
    assert_eq!(sub_items.len(), 1);
    assert_eq!(
        sub_items[0].origin,
        DelegationOrigin::Bot {
            bot_id: "builder".to_owned()
        }
    );
    assert_eq!(sub_items[0].batch_run_id, None);

    let legacy_json = serde_json::json!({
        "task_id": "t-legacy",
        "thread_id": "th-legacy",
        "project_id": "p-1",
        "bot_id": "builder",
        "prompt": "old task",
        "cursor": 0,
        "enqueued_at": "2026-12-01T00:00:00Z"
    });
    let decoded: BotQueueItem = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(decoded.origin, DelegationOrigin::Human);
    assert_eq!(decoded.batch_run_id, None);
}

#[test]
fn non_isolated_bots_with_owned_paths_are_marked_writers_for_single_write_lease() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(Arc::clone(&sched));
    let mut profile = ready_profile();
    let tester = CrewBotConfig {
        id: "tester".to_owned(),
        name: "Tester".to_owned(),
        role: CrewBotRole::Tester,
        face_shape: BotFaceShape::Diamond,
        face_style: Default::default(),
        face_color: "#F59E0B".to_owned(),
        provider: "claude".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let custom = CrewBotConfig {
        id: "custom".to_owned(),
        name: "Custom".to_owned(),
        role: CrewBotRole::Custom,
        face_shape: BotFaceShape::Pill,
        face_style: Default::default(),
        face_color: "#EC4899".to_owned(),
        provider: "claude".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    profile.roster.push(tester.clone());
    profile.roster.push(custom.clone());

    svc.dispatch_bot_delegation(
        "th-lease",
        &profile,
        &tester,
        "add tests",
        vec!["crates/orbyn-core/src/**".to_owned()],
        0,
    )
    .unwrap();
    let tester_items = sched.queued_items("th-lease", "tester");
    assert!(tester_items[0].is_writer);

    sched.try_acquire("th-lease", "tester", 4).unwrap();
    sched.grant_execution("th-lease", "tester").unwrap();

    // Non-isolated custom bot with overlapping owned_paths must also be marked is_writer = true
    // and blocked by SingleWriteLease against the active tester bot.
    svc.dispatch_bot_delegation(
        "th-lease",
        &profile,
        &custom,
        "refactor crew",
        vec!["crates/orbyn-core/src/crew/**".to_owned()],
        0,
    )
    .unwrap();
    let custom_items = sched.queued_items("th-lease", "custom");
    assert!(custom_items[0].is_writer);
    sched.try_acquire("th-lease", "custom", 4).unwrap();
    let err = sched.grant_execution("th-lease", "custom").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"), "{err}");
}

#[test]
fn chief_entry_is_excluded_from_mentions_everyone_and_direct_target() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let mut profile = ready_profile();
    profile.roster.insert(
        0,
        CrewBotConfig {
            id: "chief".to_owned(),
            name: "Chief of Staff".to_owned(),
            role: CrewBotRole::Architect,
            face_shape: BotFaceShape::Diamond,
            face_style: Default::default(),
            face_color: "#F59E0B".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::High,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        },
    );
    let global = CrewGlobalSettings::default();

    // @chief routes directly to CoSDirect without spawning a child bot session.
    let chief_decision = svc
        .post(
            "th-chief-mention",
            &post_req("@chief plan this"),
            &profile,
            &global,
        )
        .unwrap();
    assert_eq!(chief_decision.target, ThreadRouteTarget::CoSDirect);
    assert!(svc.active_bots("th-chief-mention").is_empty());
    assert!(sched.snapshot("th-chief-mention", "chief").is_none());

    // @everyone dispatches only specialist bots, never chief.
    let everyone = svc
        .post(
            "th-everyone",
            &post_req("@everyone check this"),
            &profile,
            &global,
        )
        .unwrap();
    match everyone.target {
        ThreadRouteTarget::Everyone { bot_ids } => {
            assert!(!bot_ids.iter().any(|id| id == "chief"), "{bot_ids:?}");
            assert!(bot_ids.iter().any(|id| id == "builder"), "{bot_ids:?}");
        }
        other => panic!("expected Everyone target, got {other:?}"),
    }
    assert!(sched.snapshot("th-everyone", "chief").is_none());

    // Explicit target_bot_id = "chief" is rejected.
    let mut direct_chief = post_req("hello");
    direct_chief.target_bot_id = Some("chief".to_owned());
    assert!(matches!(
        svc.post("th-chief-direct", &direct_chief, &profile, &global),
        Err(CoreError::Invalid(ref msg)) if msg.contains("not enabled or not found")
    ));
}
