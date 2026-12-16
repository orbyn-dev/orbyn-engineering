use std::sync::Arc;

use orbyn_contracts::{
    BotFaceStyle, BotSessionState, BotToolCallKind, CrewGlobalSettings, ProjectCrewProfile,
    ThreadChannelState,
};
use tokio::sync::broadcast;

use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;

use super::{post_req, ready_profile};

#[test]
fn live_sync_tool_call_tracking_cap_and_context_percent_work() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let mut rx = svc.subscribe();
    let profile = ready_profile();
    let reviewer = &profile.roster[1];

    svc.dispatch_bot_delegation("th-live", &profile, reviewer, "audit", vec![], 0)
        .unwrap();
    let _ = rx.try_recv().unwrap();

    let acq = sched.try_acquire("th-live", "reviewer", 4).unwrap();
    svc.sync_bot_acquiring("th-live", "reviewer", &acq);
    let _ = rx.try_recv().unwrap();

    let exec = sched.grant_execution("th-live", "reviewer").unwrap();
    svc.sync_bot_executing(
        "th-live",
        "reviewer",
        &exec,
        "child-rev",
        None,
        vec![],
        None,
    );
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.bots[0].status_label, "Working");
    assert_eq!(ev.bots[0].worker_thread_id.as_deref(), Some("child-rev"));

    // Push 14 tool calls -> capped to latest 12
    for idx in 0..14 {
        let name = match idx % 3 {
            0 => "read_file",
            1 => "edit_file",
            _ => "cargo_test",
        };
        svc.record_bot_tool_start("th-live", "reviewer", &format!("c-{idx}"), name);
        let _ = rx.try_recv().unwrap();
    }
    let bots = svc.thread_bots("th-live").bots;
    assert_eq!(bots[0].active_tool_calls.len(), 12);
    assert_eq!(bots[0].active_tool_calls[0].id, "c-2");
    assert_eq!(bots[0].active_tool_calls[11].id, "c-13");
    assert_eq!(bots[0].active_tool_calls[11].kind, BotToolCallKind::Edit);
    assert_eq!(bots[0].active_tool_calls[10].kind, BotToolCallKind::Read);
    assert_eq!(bots[0].active_tool_calls[9].kind, BotToolCallKind::Run);
    assert_eq!(bots[0].status_label, "Working · edit_file");

    // Approval wait + restore
    svc.sync_bot_approval("th-live", "reviewer", true);
    let _ = rx.try_recv().unwrap();
    assert_eq!(
        svc.thread_bots("th-live").bots[0].status_label,
        "Waiting on approval"
    );
    svc.sync_bot_approval("th-live", "reviewer", false);
    let _ = rx.try_recv().unwrap();
    assert_eq!(
        svc.thread_bots("th-live").bots[0].status_label,
        "Working · edit_file"
    );

    // Ending latest running tool falls back to previous running tool
    svc.record_bot_tool_end("th-live", "reviewer", "c-13");
    let _ = rx.try_recv().unwrap();
    assert_eq!(
        svc.thread_bots("th-live").bots[0].status_label,
        "Working · read_file"
    );

    // Context percent clamps to 100 and suppresses no-op emissions
    svc.record_bot_context_percent("th-live", "reviewer", Some(120));
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.bots[0].context_percent, Some(100));
    svc.record_bot_context_percent("th-live", "reviewer", Some(100));
    assert!(matches!(
        rx.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));

    // Finish read-only turn -> clears running tool calls and transitions Dispatched -> Idle
    let done = sched.complete_turn("th-live", "reviewer").unwrap();
    svc.sync_bot_finished(
        "th-live",
        "reviewer",
        &done,
        "Done".to_owned(),
        Some("All clean".to_owned()),
        None,
    );
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.state, ThreadChannelState::Idle);
    assert_eq!(ev.bots[0].worker_thread_id.as_deref(), Some("child-rev"));
    assert!(ev.bots[0].active_tool_calls.iter().all(|tc| !tc.running));
    assert_eq!(ev.bots[0].last_summary.as_deref(), Some("All clean"));
    assert!(svc.active_bots("th-live").is_empty());
}

#[test]
fn sync_bot_finished_and_stop_all_clear_owned_paths_tool_calls_and_task_id() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let reviewer = &profile.roster[1];
    let builder = &profile.roster[0];

    svc.dispatch_bot_delegation(
        "th-clean",
        &profile,
        reviewer,
        "inspect",
        vec!["crates/a.rs".to_owned()],
        0,
    )
    .unwrap();
    let acq = sched.try_acquire("th-clean", "reviewer", 4).unwrap();
    svc.sync_bot_acquiring("th-clean", "reviewer", &acq);
    let exec = sched.grant_execution("th-clean", "reviewer").unwrap();
    svc.sync_bot_executing(
        "th-clean",
        "reviewer",
        &exec,
        "child-1",
        None,
        vec!["crates/a.rs".to_owned()],
        None,
    );
    for i in 0..5 {
        svc.record_bot_tool_start("th-clean", "reviewer", &format!("tc-{i}"), "read_file");
    }
    let done = sched.complete_turn("th-clean", "reviewer").unwrap();
    svc.sync_bot_finished(
        "th-clean",
        "reviewer",
        &done,
        "Done".to_owned(),
        Some("Clean".to_owned()),
        None,
    );
    let after = svc.thread_bots("th-clean");
    assert_eq!(after.state, ThreadChannelState::Idle);
    let rev = &after.bots[0];
    assert!(rev.owned_paths.is_empty(), "stale owned_paths must clear");
    assert!(
        rev.active_tool_calls.is_empty(),
        "stale active_tool_calls must clear on finish"
    );
    assert!(rev.active_task_id.is_none());

    // stop_all clears active_task_id, owned_paths, active_tool_calls, and review latches.
    svc.dispatch_bot_delegation(
        "th-clean",
        &profile,
        builder,
        "edit",
        vec!["crates/b.rs".to_owned()],
        0,
    )
    .unwrap();
    let acq = sched.try_acquire("th-clean", "builder", 4).unwrap();
    svc.sync_bot_acquiring("th-clean", "builder", &acq);
    let exec = sched.grant_execution("th-clean", "builder").unwrap();
    svc.sync_bot_executing(
        "th-clean",
        "builder",
        &exec,
        "child-2",
        Some("/wt/b".to_owned()),
        vec!["crates/b.rs".to_owned()],
        None,
    );
    svc.record_bot_tool_start("th-clean", "builder", "tc-edit", "edit_file");

    assert_eq!(svc.stop_all("th-clean"), ThreadChannelState::Idle);
    let stopped = svc.thread_bots("th-clean");
    assert_eq!(stopped.state, ThreadChannelState::Idle);
    for bot in &stopped.bots {
        assert_eq!(bot.state, BotSessionState::Dormant);
        assert!(bot.active_task_id.is_none(), "{bot:?}");
        assert!(bot.owned_paths.is_empty(), "{bot:?}");
        assert!(bot.active_tool_calls.is_empty(), "{bot:?}");
        assert_eq!(bot.queue_depth, 0);
    }
}

#[test]
fn on_project_profile_ready_transitions_only_matching_setup_gate_threads() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched);
    let global = CrewGlobalSettings::default();
    let unconf_p1 = ProjectCrewProfile::unconfigured("proj-1");
    let unconf_p2 = ProjectCrewProfile::unconfigured("proj-2");

    svc.post("th-a", &post_req("hi"), &unconf_p1, &global)
        .unwrap();
    svc.post("th-b", &post_req("hi"), &unconf_p1, &global)
        .unwrap();
    let mut req_p2 = post_req("hi");
    req_p2.project_id = "proj-2".to_owned();
    svc.post("th-c", &req_p2, &unconf_p2, &global).unwrap();

    let transitioned = svc.on_project_profile_ready("proj-1");
    assert_eq!(transitioned.len(), 2);
    assert_eq!(svc.thread_bots("th-a").state, ThreadChannelState::Routing);
    assert_eq!(svc.thread_bots("th-b").state, ThreadChannelState::Routing);
    assert_eq!(svc.thread_bots("th-c").state, ThreadChannelState::SetupGate);
}

#[test]
fn retire_thread_stops_active_queued_and_paused_sessions_before_retiring() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    // Dispatch builder (Executing), reviewer (Paused), and designer (Queued).
    svc.post(
        "th-retire-active",
        &post_req("@builder work"),
        &profile,
        &global,
    )
    .unwrap();
    sched.try_acquire("th-retire-active", "builder", 4).unwrap();
    let exec_snap = sched
        .grant_execution("th-retire-active", "builder")
        .unwrap();
    svc.sync_bot_executing(
        "th-retire-active",
        "builder",
        &exec_snap,
        "child-builder",
        Some("/tmp/wt-builder".to_owned()),
        vec!["src/**".to_owned()],
        None,
    );

    let rev_decision = svc
        .post(
            "th-retire-active",
            &post_req("@reviewer check"),
            &profile,
            &global,
        )
        .unwrap();
    let rev_task = rev_decision
        .delegated_bots
        .iter()
        .find(|b| b.bot_id == "reviewer")
        .and_then(|b| b.active_task_id.clone())
        .unwrap();
    sched
        .try_acquire("th-retire-active", "reviewer", 4)
        .unwrap();
    sched
        .grant_execution("th-retire-active", "reviewer")
        .unwrap();
    svc.pause_bot_task(
        "th-retire-active",
        "reviewer",
        &rev_task,
        "Paused".to_owned(),
        None,
        None,
    )
    .unwrap();

    svc.post(
        "th-retire-active",
        &post_req("@designer mock"),
        &profile,
        &global,
    )
    .unwrap();

    assert_eq!(
        sched.snapshot("th-retire-active", "builder").unwrap().state,
        BotSessionState::Executing
    );
    assert_eq!(
        sched
            .snapshot("th-retire-active", "reviewer")
            .unwrap()
            .state,
        BotSessionState::Paused
    );
    assert_eq!(
        sched
            .snapshot("th-retire-active", "designer")
            .unwrap()
            .state,
        BotSessionState::Queued
    );

    let retired = svc.retire_thread("th-retire-active");
    assert!(svc.active_bots("th-retire-active").is_empty());
    assert!(
        retired
            .iter()
            .any(|(id, wt)| id == "builder" && wt.as_deref() == Some("/tmp/wt-builder")),
        "expected builder worktree in retired list: {retired:?}"
    );
    for bot_id in ["builder", "reviewer", "designer"] {
        let snap = sched.snapshot("th-retire-active", bot_id).unwrap();
        assert_eq!(
            snap.state,
            BotSessionState::Retired,
            "bot {bot_id} should be Retired after retire_thread, got {:?}",
            snap.state
        );
        assert_eq!(snap.queue_depth, 0);
    }
}

#[test]
fn summary_from_config_preserves_all_bot_face_styles() {
    let all_styles = [
        BotFaceStyle::Mochi,
        BotFaceStyle::BabyBoss,
        BotFaceStyle::PeekABoo,
        BotFaceStyle::CapBaby,
        BotFaceStyle::CoffeeHoodie,
        BotFaceStyle::Doodle,
        BotFaceStyle::Pixel,
        BotFaceStyle::Ahoge,
    ];
    for (idx, style) in all_styles.into_iter().enumerate() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let mut profile = ready_profile();
        profile.roster[0].face_style = style;
        let thread_id = format!("th-style-{idx}");
        let (_, _, bots) = svc
            .dispatch_bot_delegation(
                &thread_id,
                &profile,
                &profile.roster[0],
                "check style",
                vec![],
                0,
            )
            .unwrap();
        let builder = bots.iter().find(|b| b.bot_id == "builder").unwrap();
        assert_eq!(builder.face_style, style);
    }
}
