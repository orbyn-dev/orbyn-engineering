use std::sync::Arc;

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewGlobalSettings, DelegationOrigin, ThreadChannelState,
    ThreadRouteTarget,
};

use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::{MAX_REVIEW_ROUNDS, ReviewVerdict, ThreadChannelService};
use crate::error::CoreError;
use crate::util::new_id;

use super::{post_req, ready_profile};

#[test]
fn independent_review_gate_enforces_direct_builder_role_and_bounded_rounds_and_preserves_state() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched);
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();

    // Direct @builder dispatch MUST still enforce IndependentReviewGate!
    let d = svc
        .post(
            "th-direct",
            &post_req("@builder implement OAuth"),
            &profile,
            &global,
        )
        .unwrap();
    let builder_task = d.delegated_bots[0].active_task_id.clone().unwrap();
    assert!(matches!(
        svc.close_substantial_work("th-direct"),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));

    // Posting a question while Dispatched must NOT overwrite Dispatched state!
    let q = svc
        .post(
            "th-direct",
            &post_req("What is the ETA?"),
            &profile,
            &global,
        )
        .unwrap();
    assert_eq!(q.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(q.state, ThreadChannelState::Dispatched);

    // Substantial prompts without deterministic @mention still route to CoSDirect
    let mut big_q = post_req("Can you refactor the entire auth layer?");
    big_q.estimated_files = Some(5);
    let d_big = svc.post("th-big", &big_q, &profile, &global).unwrap();
    assert_eq!(d_big.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(d_big.state, ThreadChannelState::CoSDirect);
    assert!(d_big.delegated_bots.is_empty());

    // Report builder task -> Reviewing
    assert_eq!(
        svc.report_builder_task("th-direct", &builder_task, "builder-child", None)
            .unwrap(),
        ThreadChannelState::Reviewing
    );

    // Designer (non-Reviewer role) CANNOT approve review!
    assert!(matches!(
        svc.record_review_verdict(
            "th-direct",
            &svc.review_scope("th-direct").unwrap().0,
            "designer",
            ReviewVerdict::Approve
        ),
        Err(CoreError::Invalid(ref msg)) if msg.contains("not a Reviewer")
    ));

    // Bounded review rounds: 3 RequestChanges succeed, 4th is refused (escalate to human)
    for _ in 0..MAX_REVIEW_ROUNDS {
        assert_eq!(
            svc.record_review_verdict(
                "th-direct",
                &svc.review_scope("th-direct").unwrap().0,
                "reviewer",
                ReviewVerdict::RequestChanges
            )
            .unwrap(),
            ThreadChannelState::Dispatched
        );
        assert_eq!(
            svc.report_builder_task("th-direct", &builder_task, "builder-child", None)
                .unwrap(),
            ThreadChannelState::Reviewing
        );
    }
    let err = svc
        .record_review_verdict(
            "th-direct",
            &svc.review_scope("th-direct").unwrap().0,
            "reviewer",
            ReviewVerdict::RequestChanges,
        )
        .unwrap_err();
    assert!(err.to_string().contains("bounded review limit"));

    // Approval alone cannot close the batch. Missing proof releases the slot
    // but leaves the independent gate closed to a false success.
    assert_eq!(
        svc.record_review_verdict(
            "th-direct",
            &svc.review_scope("th-direct").unwrap().0,
            "reviewer",
            ReviewVerdict::Approve
        )
        .unwrap(),
        ThreadChannelState::Verifying
    );
    let id = svc.review_scope("th-direct").unwrap().0;
    svc.settle_unverified("th-direct", &id);
    assert_eq!(svc.thread_bots("th-direct").state, ThreadChannelState::Idle);
    assert!(matches!(
        svc.close_substantial_work("th-direct"),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));
    svc.post("th-direct", &post_req("@reviewer retry"), &profile, &global)
        .unwrap();
    assert_eq!(
        svc.thread_bots("th-direct").state,
        ThreadChannelState::Reviewing
    );
    assert!(matches!(
        svc.record_review_verdict("th-direct", "stale", "reviewer", ReviewVerdict::Approve),
        Err(CoreError::Invalid(ref msg)) if msg.contains("stale")
    ));
}

#[test]
fn goal_steps_never_open_an_ordinary_team_review_batch() {
    let scheduler = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(scheduler.clone());
    let profile = ready_profile();
    let thread = "goal-review";
    for bot in &profile.roster[..2] {
        let (task, _, _) = svc
            .dispatch_bot_delegation_with_id(
                new_id(),
                thread,
                &profile,
                bot,
                "goal step",
                vec![],
                0,
                DelegationOrigin::ChiefOfStaff,
                None,
                true,
                None,
            )
            .unwrap();
        scheduler.try_acquire(thread, &bot.id, 4).unwrap();
        scheduler.grant_execution(thread, &bot.id).unwrap();
        let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
        svc.sync_bot_finished(thread, &bot.id, &snap, "Done".into(), None, None);
        assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
        assert!(matches!(
            svc.report_builder_task(thread, &task, "child", None),
            Err(CoreError::Invalid(ref msg)) if msg.contains("cannot report builder task")
        ));
        assert!(svc.review_scope(thread).is_none());
    }
}

#[test]
fn failed_last_parallel_builder_releases_the_batch_without_approving_survivors() {
    let scheduler = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(scheduler.clone());
    let mut profile = ready_profile();
    let mut second = profile.roster[0].clone();
    second.id = "second".into();
    profile.roster.push(second.clone());
    let first = &profile.roster[0];
    let thread = "parallel-failure";
    let (a, _, _) = svc
        .dispatch_bot_delegation(thread, &profile, first, "a", vec![], 0)
        .unwrap();
    let (b, _, _) = svc
        .dispatch_bot_delegation(thread, &profile, &second, "b", vec![], 0)
        .unwrap();
    for (bot, id) in [(first, &a), (&second, &b)] {
        scheduler.try_acquire(thread, &bot.id, 4).unwrap();
        scheduler.grant_execution(thread, &bot.id).unwrap();
        let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
        svc.sync_bot_finished(thread, &bot.id, &snap, "Ended".into(), None, None);
        if id == &a {
            svc.report_builder_task(thread, id, "first-child", None)
                .unwrap();
            assert!(svc.review_scope(thread).is_none());
        } else {
            svc.mark_task_failed(thread, id);
        }
    }
    assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
    assert_eq!(svc.review_scope(thread).unwrap().1, vec!["first-child"]);
    assert!(matches!(
        svc.close_substantial_work(thread),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));
}

#[test]
fn cancelled_review_and_tester_completion_never_supply_a_checks_result() {
    let scheduler = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(scheduler.clone());
    let mut profile = ready_profile();
    let mut tester = profile.roster[1].clone();
    tester.id = "tester".into();
    tester.role = CrewBotRole::Tester;
    profile.roster.push(tester.clone());
    let builder = &profile.roster[0];
    let reviewer = &profile.roster[1];
    let thread = "review-cancellation";
    let dispatch = |bot: &CrewBotConfig| {
        let (task, _, _) = svc
            .dispatch_bot_delegation(thread, &profile, bot, "check", vec![], 0)
            .unwrap();
        scheduler.try_acquire(thread, &bot.id, 4).unwrap();
        scheduler.grant_execution(thread, &bot.id).unwrap();
        task
    };
    let complete = |bot: &CrewBotConfig| {
        let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
        svc.sync_bot_finished(
            thread,
            &bot.id,
            &snap,
            "Done".into(),
            Some("checks failed".into()),
            None,
        );
    };
    let builder_task = dispatch(builder);
    complete(builder);
    svc.report_builder_task(thread, &builder_task, "child", None)
        .unwrap();
    let original = svc.review_scope(thread).unwrap().0;
    let reviewer_task = dispatch(reviewer);
    svc.pause_bot_task(
        thread,
        &reviewer.id,
        &reviewer_task,
        "Stopped".into(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
    assert!(matches!(
        svc.close_substantial_work(thread),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));

    dispatch(reviewer);
    complete(reviewer);
    svc.record_review_verdict(thread, &original, &reviewer.id, ReviewVerdict::Approve)
        .unwrap();
    dispatch(&tester);
    complete(&tester);
    assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Verifying);
    assert!(matches!(
        svc.close_substantial_work(thread),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));

    let fix = dispatch(builder);
    complete(builder);
    svc.report_builder_task(thread, &fix, "child", None)
        .unwrap();
    let fresh = svc.review_scope(thread).unwrap().0;
    assert_ne!(original, fresh);
    svc.settle_unverified(thread, &original);
    assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Reviewing);
    assert!(matches!(
        svc.record_review_verdict(thread, &original, &reviewer.id, ReviewVerdict::Approve),
        Err(CoreError::Invalid(ref msg)) if msg.contains("stale")
    ));
    assert!(matches!(
        svc.close_substantial_work(thread),
        Err(CoreError::Invalid(ref msg)) if msg.contains("IndependentReviewGate")
    ));
}

#[test]
fn report_builder_task_overwrites_stale_report_when_task_is_redispatched() {
    let sched = Arc::new(BotDrainScheduler::new());
    let svc = ThreadChannelService::new(sched.clone());
    let profile = ready_profile();
    let global = CrewGlobalSettings::default();
    let thread = "th-redispatch-report";

    let mut req = post_req("@builder implement feature");
    req.estimated_files = Some(2);
    svc.post(thread, &req, &profile, &global).unwrap();
    let task_id = svc
        .thread_bots(thread)
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .unwrap()
        .active_task_id
        .unwrap();
    sched.try_acquire(thread, "builder", 4).unwrap();
    sched.grant_execution(thread, "builder").unwrap();
    let snap = sched.complete_turn(thread, "builder").unwrap();
    svc.sync_bot_finished(thread, "builder", &snap, "Done".into(), None, None);
    svc.report_builder_task(thread, &task_id, "child-1", None)
        .unwrap();
    assert_eq!(svc.review_scope(thread).unwrap().1, vec!["child-1"]);

    // Re-dispatch the same builder task via `reply_to_task_id` and report a new child thread.
    let mut reply = post_req("follow-up fix");
    reply.reply_to_task_id = Some(task_id.clone());
    svc.post(thread, &reply, &profile, &global).unwrap();
    sched.try_acquire(thread, "builder", 4).unwrap();
    sched.grant_execution(thread, "builder").unwrap();
    let snap2 = sched.complete_turn(thread, "builder").unwrap();
    svc.sync_bot_finished(thread, "builder", &snap2, "Done".into(), None, None);
    svc.report_builder_task(thread, &task_id, "child-2", None)
        .unwrap();
    assert_eq!(svc.review_scope(thread).unwrap().1, vec!["child-2"]);
}
