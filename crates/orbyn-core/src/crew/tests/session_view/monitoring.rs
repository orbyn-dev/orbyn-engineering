//! Pure F3/F4/F5 monitoring tests: write overlap, redistribution eligibility and lost-plan
//! classification over synthetic events and board state.

use std::collections::BTreeSet;

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewGoalAttempt, ThreadEvent,
};
use serde_json::json;

use super::super::replay::board;
use crate::crew::session_view::{
    PlanHealth, WriteScope, classify_worker_plan, eligible_work, overlapping_writes,
};

fn scope<'a>(
    owner: &'a str,
    task: &'a str,
    step: Option<&'a str>,
    declared: &[&str],
    observed: &[&str],
) -> WriteScope<'a> {
    WriteScope {
        owner,
        step_id: step,
        task_id: task,
        bot_id: owner,
        worker_thread_id: None,
        declared: declared.iter().map(|p| (*p).to_owned()).collect(),
        observed: observed.iter().map(|p| (*p).to_owned()).collect(),
    }
}

#[test]
fn competing_writes_are_reported_but_reviewers_and_disjoint_scopes_are_not() {
    // Two writers declaring overlapping scopes conflict; the reason names a path pair.
    let writers = [
        scope("U2", "t-a", Some("T-controls"), &["src/controls"], &[]),
        scope(
            "U3",
            "t-b",
            Some("T-docs"),
            &["src/controls/dialog.ts"],
            &[],
        ),
    ];
    let conflicts = overlapping_writes(&writers);
    assert_eq!(conflicts.len(), 1);
    assert_eq!((conflicts[0].first, conflicts[0].second), (0, 1));
    assert!(conflicts[0].path.contains("src/controls"));

    // A reviewer (no declared write, no observed change) reading the same paths is not a conflict.
    let with_reviewer = [
        scope("U2", "t-a", Some("T-controls"), &["src/controls"], &[]),
        scope("U4", "t-r", Some("T-review"), &[], &[]),
    ];
    assert!(overlapping_writes(&with_reviewer).is_empty());

    // Disjoint writers do not conflict; a similar research worker changes nothing.
    let disjoint = [
        scope("U2", "t-a", Some("T-controls"), &["src/controls"], &[]),
        scope("U3", "t-b", Some("T-docs"), &["src/docs"], &[]),
        scope("research", "t-res", None, &[], &[]),
    ];
    assert!(overlapping_writes(&disjoint).is_empty());

    // Observed changed files count: a file changed by one writer inside another's declared scope,
    // or the same observed file changed by both, is a competing write.
    let observed_into_declared = [
        scope("U2", "t-a", Some("T-controls"), &["src/controls"], &[]),
        scope(
            "U3",
            "t-b",
            Some("T-docs"),
            &[],
            &["src/controls/dialog.ts"],
        ),
    ];
    let conflicts = overlapping_writes(&observed_into_declared);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].path, "src/controls/dialog.ts");

    let same_observed = [
        scope("U2", "t-a", Some("T-controls"), &[], &["src/shared.ts"]),
        scope("U3", "t-b", Some("T-docs"), &[], &["src/shared.ts"]),
    ];
    assert_eq!(overlapping_writes(&same_observed).len(), 1);
}

pub(super) fn bot(
    id: &str,
    name: &str,
    role: CrewBotRole,
    provider: &str,
    enabled: bool,
) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".to_owned(),
        provider: provider.to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled,
    }
}

fn attempt(step: &str, state: &str, superseded: bool) -> CrewGoalAttempt {
    CrewGoalAttempt {
        task_id: format!("task-{step}"),
        step_id: step.into(),
        attempt_number: None,
        bot_id: "U2".into(),
        bot_name: "U2".into(),
        reason: "Owns it.".into(),
        wait_reason: None,
        provider: None,
        model: None,
        effort: None,
        state: state.into(),
        queued_at: "2026-12-16T10:00:00Z".into(),
        started_at: None,
        ended_at: None,
        evidence: None,
        superseded_at: superseded.then(|| "2026-12-16T10:05:00Z".into()),
        writer_head: None,
    }
}

fn roster() -> Vec<CrewBotConfig> {
    vec![
        bot("builder", "Builder", CrewBotRole::Builder, "alpha", true),
        bot("reviewer", "Reviewer", CrewBotRole::Reviewer, "codex", true),
        bot("tester", "Tester", CrewBotRole::Tester, "codex", true),
        bot("off", "Off Builder", CrewBotRole::Builder, "alpha", false),
    ]
}

fn live_bots(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn redistribution_lists_only_unclaimed_ready_steps_with_an_idle_capable_bot() {
    let plan = board();
    let roster = roster();
    let empty = BTreeSet::new();

    // Fresh board: the three dependency-ready work steps can move to the idle Builder while
    // check/review steps wait behind them. A disabled builder is never offered.
    let ready = eligible_work(&plan, &[], "active", &roster, &empty, &empty, 4);
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-controls", "T-docs", "T-fixtures"]);
    let controls = &ready[0];
    assert_eq!(
        (controls.bot_id.as_str(), controls.bot_name.as_str()),
        ("builder", "Builder")
    );
    assert!(controls.waiting.contains(&"T-integrate".to_owned()));
    assert!(controls.waiting.contains(&"T-verify".to_owned()));

    // After controls, docs and fixtures pass: only the two newly unlocked steps are eligible,
    // and the review step goes to the Codex Reviewer, not a Builder.
    let passed = vec![
        attempt("T-controls", "succeeded", false),
        attempt("T-docs", "succeeded", false),
        attempt("T-fixtures", "succeeded", false),
    ];
    let ready = eligible_work(&plan, &passed, "active", &roster, &empty, &empty, 4);
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-a11y", "T-review"]);
    assert_eq!(ready[0].bot_id, "builder");
    assert_eq!(ready[1].bot_id, "reviewer");
    // T-integrate waits for both, so it is never offered while they are unpassed.
    assert!(!ids.contains(&"T-integrate"));

    // A live attempt on one step does not offer that step again; a sibling step it does not
    // affect (the review) can still move to its idle reviewer.
    let live = vec![
        passed[0].clone(),
        passed[1].clone(),
        passed[2].clone(),
        attempt("T-a11y", "running", false),
    ];
    let ready = eligible_work(
        &plan,
        &live,
        "active",
        &roster,
        &live_bots(&["U2"]),
        &empty,
        4,
    );
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-review"]);

    // Only one slot free with one live attempt: no move can reduce wait time now.
    assert!(
        eligible_work(
            &plan,
            &live,
            "active",
            &roster,
            &live_bots(&["U2"]),
            &empty,
            1
        )
        .is_empty()
    );

    // A busy Builder leaves the work step to wait; a busy Reviewer leaves the review to wait.
    let ready = eligible_work(
        &plan,
        &passed,
        "active",
        &roster,
        &live_bots(&["builder"]),
        &empty,
        4,
    );
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-review"]);
    let ready = eligible_work(
        &plan,
        &passed,
        "active",
        &roster,
        &empty,
        &live_bots(&["reviewer"]),
        4,
    );
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-a11y"]);

    // Only an active approved plan can redistribute; a paused goal offers nothing.
    assert!(eligible_work(&plan, &passed, "paused", &roster, &empty, &empty, 4).is_empty());

    // Check and review need a Codex verifier; a non-Codex reviewer is not capable.
    let mut no_codex = roster.clone();
    no_codex[1].provider = "alpha".into();
    let ready = eligible_work(&plan, &passed, "active", &no_codex, &empty, &empty, 4);
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-a11y"]);

    // A late result from a superseded attempt never counts as a current pass: T-review stays
    // unpassed, so its prerequisite T-integrate is not offered.
    let mut stale = passed.clone();
    stale.push(attempt("T-review", "succeeded", true));
    let ready = eligible_work(&plan, &stale, "active", &roster, &empty, &empty, 4);
    let ids: Vec<&str> = ready.iter().map(|r| r.step_id.as_str()).collect();
    assert_eq!(ids, vec!["T-a11y", "T-review"]);
}

fn at(seq: i64, ts: &str, event: AgUiEvent) -> ThreadEvent {
    ThreadEvent {
        seq,
        thread_id: "worker".into(),
        run_id: Some("run-1".into()),
        ts: ts.into(),
        event,
    }
}

fn plan(seq: i64, ts: &str, content: serde_json::Value) -> ThreadEvent {
    at(
        seq,
        ts,
        AgUiEvent::ActivitySnapshot {
            message_id: "plan-1".into(),
            activity_type: "plan".into(),
            content,
            replace: Some(true),
        },
    )
}

fn compacted(seq: i64, ts: &str, name: &str) -> ThreadEvent {
    at(
        seq,
        ts,
        AgUiEvent::Custom {
            name: name.into(),
            value: json!({ "compactionId": "cmp-1" }),
        },
    )
}

fn tool_end(seq: i64, ts: &str) -> ThreadEvent {
    at(
        seq,
        ts,
        AgUiEvent::ToolCallEnd {
            tool_call_id: format!("tc-{seq}"),
        },
    )
}

#[test]
fn plan_health_distinguishes_unavailable_intact_edited_lost_and_pending() {
    let before = json!({ "steps": [
        { "title": "Check focus order", "status": "in_progress" },
        { "title": "Run keyboard fixture", "status": "pending" },
        { "title": "Write notes", "status": "completed" }
    ] });
    let edited = json!({ "steps": [
        { "title": "Check focus order", "status": "in_progress" },
        { "title": "Write notes", "status": "completed" }
    ] });

    // No plan reported at all: telemetry is unavailable, never called lost.
    assert_eq!(classify_worker_plan(&[]), PlanHealth::Unavailable);
    // No completed compaction: the plan is intact.
    let intact = [plan(1, "2026-12-16T10:00:00Z", before.clone())];
    assert_eq!(classify_worker_plan(&intact), PlanHealth::Intact);
    // A failed compaction is not a checkpoint.
    let failed = [
        plan(1, "2026-12-16T10:00:00Z", before.clone()),
        compacted(2, "2026-12-16T10:01:00Z", "context.compaction_failed"),
        tool_end(3, "2026-12-16T10:02:00Z"),
    ];
    assert_eq!(classify_worker_plan(&failed), PlanHealth::Intact);

    // Plan existed before compaction, worker made progress after, no plan came back: confirmed loss.
    let lost = [
        plan(1, "2026-12-16T10:00:00Z", before.clone()),
        compacted(2, "2026-12-16T10:01:00Z", "context.compacting"),
        compacted(3, "2026-12-16T10:01:05Z", "context.compacted"),
        tool_end(4, "2026-12-16T10:02:00Z"),
    ];
    assert_eq!(
        classify_worker_plan(&lost),
        PlanHealth::Lost {
            unfinished: Some(2)
        }
    );
    // Just compacted, only heartbeats after: not called lost yet.
    let pending = [
        plan(1, "2026-12-16T10:00:00Z", before.clone()),
        compacted(2, "2026-12-16T10:01:00Z", "context.compacted"),
        at(
            3,
            "2026-12-16T10:02:00Z",
            AgUiEvent::Custom {
                name: "tool.heartbeat".into(),
                value: json!({}),
            },
        ),
    ];
    assert_eq!(classify_worker_plan(&pending), PlanHealth::Unknown);

    // The worker reported its plan again unchanged: intact.
    let again = [
        plan(1, "2026-12-16T10:00:00Z", before.clone()),
        compacted(2, "2026-12-16T10:01:00Z", "context.compacted"),
        plan(3, "2026-12-16T10:02:00Z", before.clone()),
    ];
    assert_eq!(classify_worker_plan(&again), PlanHealth::Intact);

    // The worker reported a different plan after compaction: an intentional edit, not loss.
    let changed = [
        plan(1, "2026-12-16T10:00:00Z", before.clone()),
        compacted(2, "2026-12-16T10:01:00Z", "context.compacted"),
        plan(3, "2026-12-16T10:02:00Z", edited),
    ];
    assert_eq!(classify_worker_plan(&changed), PlanHealth::Edited);

    // A plan first reported after the compaction is intact; a plan with no parseable items is
    // still a loss, with no invented count.
    let after_only = [
        compacted(1, "2026-12-16T10:00:00Z", "context.compacted"),
        plan(2, "2026-12-16T10:01:00Z", before),
    ];
    assert_eq!(classify_worker_plan(&after_only), PlanHealth::Intact);
    let opaque = [
        plan(1, "2026-12-16T10:00:00Z", json!({ "steps": [] })),
        compacted(2, "2026-12-16T10:01:00Z", "context.compacted"),
        tool_end(3, "2026-12-16T10:02:00Z"),
    ];
    assert_eq!(
        classify_worker_plan(&opaque),
        PlanHealth::Lost { unfinished: None }
    );
}
