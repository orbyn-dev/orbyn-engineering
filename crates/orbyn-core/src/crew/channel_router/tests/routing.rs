use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
    CrewThreadMode, ProjectCrewProfileState, ThreadChannelState, ThreadRouteTarget,
};

use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::ThreadChannelService;
use crate::error::CoreError;

use super::{post_req, ready_profile};

#[test]
fn setup_gate_blocks_stale_or_unconfigured_unless_run_solo_once() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched);
    let global = CrewGlobalSettings::default();

    let mut stale = ready_profile();
    stale.state = ProjectCrewProfileState::Stale;
    stale.stale_reasons = vec!["bot 'Builder' provider 'codex' is signed out".to_owned()];

    let decision = svc
        .post("th-1", &post_req("Implement auth"), &stale, &global)
        .unwrap();
    assert_eq!(decision.state, ThreadChannelState::SetupGate);
    assert_eq!(decision.target, ThreadRouteTarget::SetupGate);
    assert_eq!(decision.llm_routing_calls, 0);
    assert_eq!(decision.stale_reasons.len(), 1);

    let mut solo_once = post_req("Implement auth");
    solo_once.run_solo_once = true;
    let decision = svc.post("th-1", &solo_once, &stale, &global).unwrap();
    assert_eq!(decision.state, ThreadChannelState::CoSDirect);
    assert_eq!(decision.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(decision.llm_routing_calls, 0);
}

#[test]
fn deterministic_first_routes_single_and_multi_mentions_everyone_reply_and_continue() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    // Single @Name
    let d = svc
        .post("th-1", &post_req("@reviewer check this"), &profile, &global)
        .unwrap();
    assert_eq!(d.llm_routing_calls, 0);
    assert_eq!(d.state, ThreadChannelState::Dispatched);
    assert_eq!(
        d.target,
        ThreadRouteTarget::DirectBot {
            bot_id: "reviewer".to_owned()
        }
    );
    assert_eq!(d.delegated_bots[0].thread_id, "th-1");

    // Multiple @Name mentions in one message
    let d_multi = svc
        .post(
            "th-multi",
            &post_req("@builder and @designer align on the header"),
            &profile,
            &global,
        )
        .unwrap();
    assert_eq!(d_multi.llm_routing_calls, 0);
    assert_eq!(
        d_multi.target,
        ThreadRouteTarget::DirectBots {
            bot_ids: vec!["builder".to_owned(), "designer".to_owned()]
        }
    );

    // @everyone
    let d = svc
        .post("th-2", &post_req("@everyone sync up"), &profile, &global)
        .unwrap();
    assert_eq!(d.llm_routing_calls, 0);
    assert_eq!(
        d.target,
        ThreadRouteTarget::Everyone {
            bot_ids: vec![
                "builder".to_owned(),
                "reviewer".to_owned(),
                "designer".to_owned()
            ]
        }
    );

    // Unknown reply_to_task_id -> NotFound (never falls back to first bot!)
    let mut bad_reply = post_req("follow up");
    bad_reply.reply_to_task_id = Some("nonexistent-task".to_owned());
    assert!(matches!(
        svc.post("th-2", &bad_reply, &profile, &global),
        Err(CoreError::NotFound(_))
    ));

    // Valid reply_to_task_id -> ReplyToTask (0 LLM calls)
    let task_id = d
        .delegated_bots
        .iter()
        .find(|b| b.bot_id == "builder")
        .unwrap()
        .active_task_id
        .clone()
        .unwrap();
    let mut reply = post_req("please also update docs");
    reply.reply_to_task_id = Some(task_id.clone());
    let d_reply = svc.post("th-2", &reply, &profile, &global).unwrap();
    assert_eq!(d_reply.llm_routing_calls, 0);
    assert!(matches!(
        d_reply.target,
        ThreadRouteTarget::ReplyToTask { .. }
    ));

    // Sync pause + "continue" with BotDrainScheduler
    sched.try_acquire("th-2", "builder", 4).unwrap();
    sched.grant_execution("th-2", "builder").unwrap();
    svc.pause_bot_task("th-2", "builder", &task_id, "Paused".to_owned(), None, None)
        .unwrap();
    assert_eq!(
        sched.snapshot("th-2", "builder").unwrap().state,
        BotSessionState::Paused
    );
    let d_cont = svc
        .post("th-2", &post_req("  Continue! "), &profile, &global)
        .unwrap();
    assert_eq!(d_cont.llm_routing_calls, 0);
    assert!(matches!(d_cont.target, ThreadRouteTarget::Continue { .. }));
    let cont_snap = sched.snapshot("th-2", "builder").unwrap();
    assert_eq!(cont_snap.state, BotSessionState::Queued);
    assert_eq!(cont_snap.queued_task_ids.first(), Some(&task_id));

    // stop_all releases scheduler state back to Dormant
    svc.stop_all("th-2");
    assert_eq!(
        sched.snapshot("th-2", "builder").unwrap().state,
        BotSessionState::Dormant
    );
}

#[test]
fn thread_mode_tracks_effective_and_run_solo_once_modes() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched);
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    assert_eq!(svc.thread_mode("th-mode"), None);

    let mut req = post_req("What is this repo?");
    req.mode = Some(CrewThreadMode::Solo);
    svc.post("th-mode", &req, &profile, &global).unwrap();
    assert_eq!(svc.thread_mode("th-mode"), Some(CrewThreadMode::Solo));

    let mut team_req = post_req("@reviewer inspect");
    team_req.mode = Some(CrewThreadMode::Team);
    svc.post("th-mode", &team_req, &profile, &global).unwrap();
    assert_eq!(svc.thread_mode("th-mode"), Some(CrewThreadMode::Team));

    let mut stale = ready_profile();
    stale.state = ProjectCrewProfileState::Stale;
    let mut solo_once = post_req("Help quickly");
    solo_once.mode = Some(CrewThreadMode::Team);
    solo_once.run_solo_once = true;
    svc.post("th-solo-once", &solo_once, &stale, &global)
        .unwrap();
    assert_eq!(svc.thread_mode("th-solo-once"), Some(CrewThreadMode::Solo));
}

#[test]
fn solo_accepts_an_empty_message_while_team_still_requires_text() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched);
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    let mut solo = post_req("");
    solo.mode = Some(CrewThreadMode::Solo);
    let decision = svc.post("th-empty-solo", &solo, &profile, &global).unwrap();
    assert_eq!(decision.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(svc.thread_mode("th-empty-solo"), Some(CrewThreadMode::Solo));

    let team = post_req("   ");
    let err = svc
        .post("th-empty-team", &team, &profile, &global)
        .unwrap_err();
    assert!(err.to_string().contains("must not be empty"), "{err:?}");
}

#[test]
fn target_bot_id_routes_without_mention_rejects_unknown_or_disabled_and_resumes_bot_continue() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let mut profile = ready_profile();
    profile.roster[2].enabled = false;
    let global = CrewGlobalSettings::default();

    // Plain text without @mention routes directly by id with 0 LLM calls.
    let mut by_id = post_req("apply the patch directly");
    by_id.target_bot_id = Some("builder".to_owned());
    let d_id = svc.post("th-target", &by_id, &profile, &global).unwrap();
    assert_eq!(d_id.llm_routing_calls, 0);
    assert_eq!(d_id.state, ThreadChannelState::Dispatched);
    assert_eq!(
        d_id.target,
        ThreadRouteTarget::DirectBot {
            bot_id: "builder".to_owned()
        }
    );

    // Case-insensitive bot name also routes directly without @mention.
    let mut by_name = post_req("please audit the change");
    by_name.target_bot_id = Some("rEvIeWeR".to_owned());
    let d_name = svc.post("th-target", &by_name, &profile, &global).unwrap();
    assert_eq!(d_name.llm_routing_calls, 0);
    assert_eq!(
        d_name.target,
        ThreadRouteTarget::DirectBot {
            bot_id: "reviewer".to_owned()
        }
    );

    // Unknown or disabled target_bot_id returns CoreError::Invalid.
    let mut unknown = post_req("hello");
    unknown.target_bot_id = Some("ghost".to_owned());
    assert!(matches!(
        svc.post("th-target", &unknown, &profile, &global),
        Err(CoreError::Invalid(_))
    ));

    let mut disabled = post_req("hello");
    disabled.target_bot_id = Some("designer".to_owned());
    assert!(matches!(
        svc.post("th-target", &disabled, &profile, &global),
        Err(CoreError::Invalid(_))
    ));

    // When target bot is NOT paused, "continue" dispatches directly (DirectBot).
    let mut cont_unpaused = post_req("continue");
    cont_unpaused.target_bot_id = Some("builder".to_owned());
    let d_direct = svc
        .post("th-target", &cont_unpaused, &profile, &global)
        .unwrap();
    assert_eq!(d_direct.llm_routing_calls, 0);
    assert_eq!(
        d_direct.target,
        ThreadRouteTarget::DirectBot {
            bot_id: "builder".to_owned()
        }
    );

    // Pause both builder and reviewer; target_bot_id="builder" + "continue" resumes builder's task.
    let builder_task = d_id
        .delegated_bots
        .iter()
        .find(|b| b.bot_id == "builder")
        .unwrap()
        .active_task_id
        .clone()
        .unwrap();
    let reviewer_task = d_name
        .delegated_bots
        .iter()
        .find(|b| b.bot_id == "reviewer")
        .unwrap()
        .active_task_id
        .clone()
        .unwrap();
    sched.try_acquire("th-target", "builder", 4).unwrap();
    sched.grant_execution("th-target", "builder").unwrap();
    svc.pause_bot_task(
        "th-target",
        "builder",
        &builder_task,
        "Paused".to_owned(),
        None,
        None,
    )
    .unwrap();
    sched.try_acquire("th-target", "reviewer", 4).unwrap();
    sched.grant_execution("th-target", "reviewer").unwrap();
    svc.pause_bot_task(
        "th-target",
        "reviewer",
        &reviewer_task,
        "Paused".to_owned(),
        None,
        None,
    )
    .unwrap();

    let mut cont_builder = post_req("  continue! ");
    cont_builder.target_bot_id = Some("Builder".to_owned());
    let d_resume = svc
        .post("th-target", &cont_builder, &profile, &global)
        .unwrap();
    assert_eq!(d_resume.llm_routing_calls, 0);
    assert_eq!(
        d_resume.target,
        ThreadRouteTarget::Continue {
            task_id: builder_task.clone(),
            bot_id: "builder".to_owned(),
        }
    );
    let resume_snap = sched.snapshot("th-target", "builder").unwrap();
    assert_eq!(resume_snap.state, BotSessionState::Queued);
    assert_eq!(resume_snap.queued_task_ids.first(), Some(&builder_task));
    assert_eq!(
        sched.snapshot("th-target", "reviewer").unwrap().state,
        BotSessionState::Paused
    );
}

#[test]
fn plain_prompts_and_unpaused_continue_route_to_cos_direct_without_spawning_builder() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    let mut substantial = post_req("Refactor the entire subsystem across crates");
    substantial.estimated_files = Some(5);
    substantial.requires_new_test = true;

    for (idx, req) in [
        post_req("Proceed"),
        post_req("retry this"),
        post_req("continue"),
        substantial,
    ]
    .iter()
    .enumerate()
    {
        let th = format!("th-cos-{idx}");
        let decision = svc.post(&th, req, &profile, &global).unwrap();
        assert_eq!(
            decision.state,
            ThreadChannelState::CoSDirect,
            "{decision:?}"
        );
        assert_eq!(
            decision.target,
            ThreadRouteTarget::CoSDirect,
            "{decision:?}"
        );
        assert!(decision.delegated_bots.is_empty(), "{decision:?}");
        assert!(svc.active_bots(&th).is_empty());
        assert!(sched.snapshot(&th, "builder").is_none());
    }
}

#[test]
fn multi_word_mentions_and_reply_to_task_priority_route_deterministically() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let mut profile = ready_profile();
    profile.roster.push(CrewBotConfig {
        id: "qa-lead".to_owned(),
        name: "QA Lead".to_owned(),
        role: CrewBotRole::Tester,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#F59E0B".to_owned(),
        provider: "claude".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    });
    profile.roster.push(CrewBotConfig {
        id: "ui-bot".to_owned(),
        name: "UI Designer".to_owned(),
        role: CrewBotRole::Designer,
        face_shape: BotFaceShape::Circle,
        face_style: Default::default(),
        face_color: "#EC4899".to_owned(),
        provider: "claude".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    });
    let global = CrewGlobalSettings::default();

    // Full multi-word name, quoted name, compact name, and first-word match.
    for prompt in [
        "@QA Lead verify the login flow",
        "@\"QA Lead\" verify the login flow",
        "@QALead verify the login flow",
        "@QA verify the login flow",
    ] {
        let d = svc
            .post("th-mw", &post_req(prompt), &profile, &global)
            .unwrap();
        assert_eq!(d.llm_routing_calls, 0);
        assert_eq!(
            d.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "qa-lead".to_owned()
            },
            "failed for prompt: {prompt}"
        );
    }

    // File path & email must NOT trigger bot mentions.
    let file_ref = svc
        .post(
            "th-file",
            &post_req("Please read @README.md and email dev@qa.com"),
            &profile,
            &global,
        )
        .unwrap();
    assert_eq!(file_ref.target, ThreadRouteTarget::CoSDirect);

    // reply_to_task_id takes precedence over target_bot_id AND works alongside context blocks.
    let initial = svc
        .post(
            "th-reply",
            &post_req("@builder implement feature"),
            &profile,
            &global,
        )
        .unwrap();
    let task_id = initial.delegated_bots[0].active_task_id.clone().unwrap();
    let mut both = post_req("Context: file src/lib.rs\n\nAlso add unit tests");
    both.reply_to_task_id = Some(task_id.clone());
    both.target_bot_id = Some("builder".to_owned());
    let d_both = svc.post("th-reply", &both, &profile, &global).unwrap();
    assert_eq!(d_both.llm_routing_calls, 0);
    assert_eq!(
        d_both.target,
        ThreadRouteTarget::ReplyToTask {
            task_id: task_id.clone(),
            bot_id: "builder".to_owned(),
        }
    );

    // Stale reply_to_task_id with explicit target_bot_id falls through cleanly to DirectBot.
    let mut fallback = post_req("follow up after restart");
    fallback.reply_to_task_id = Some("task-old-pre-restart".to_owned());
    fallback.target_bot_id = Some("builder".to_owned());
    let d_fb = svc.post("th-reply", &fallback, &profile, &global).unwrap();
    assert_eq!(
        d_fb.target,
        ThreadRouteTarget::DirectBot {
            bot_id: "builder".to_owned()
        }
    );

    // Pausing a bot and sending a new non-continue @mention unblocks and queues immediately.
    sched.try_acquire("th-reply", "builder", 4).unwrap();
    sched.grant_execution("th-reply", "builder").unwrap();
    svc.pause_bot_task(
        "th-reply",
        "builder",
        &task_id,
        "Stopped".to_owned(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        sched.snapshot("th-reply", "builder").unwrap().state,
        BotSessionState::Paused
    );
    svc.post(
        "th-reply",
        &post_req("@builder switch to bugfix"),
        &profile,
        &global,
    )
    .unwrap();
    assert_eq!(
        sched.snapshot("th-reply", "builder").unwrap().state,
        BotSessionState::Queued
    );
}

#[test]
fn run_solo_once_routes_to_cos_direct_without_dispatching_bots_when_profile_ready() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    let mut req = post_req("@builder implement this solo");
    req.mode = Some(CrewThreadMode::Team);
    req.run_solo_once = true;
    let decision = svc.post("th-solo-ready", &req, &profile, &global).unwrap();
    assert_eq!(decision.state, ThreadChannelState::CoSDirect);
    assert_eq!(decision.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(svc.thread_mode("th-solo-ready"), Some(CrewThreadMode::Solo));
    assert!(sched.snapshot("th-solo-ready", "builder").is_none());
}
