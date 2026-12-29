use super::*;

fn base(now: i64) -> StallInput {
    StallInput {
        attempt_id: "task-1".into(),
        now,
        quiet_secs: 300,
        stall_secs: 900,
        running_jobs: 0,
        open_tool_calls: 0,
        polling_wait: false,
        has_approval_or_wait: false,
        ci_delivery: false,
        queued_or_acquiring: false,
        last_progress: Some(1_000),
        progress_generation: 4,
        failure_streak: 0,
        last_outcome: ToolOutcomeClass::Unknown,
        failure_episode_key: None,
        failure_tool: None,
        write_outcome_unknown: false,
        episodes_used: 0,
        current_key: None,
        current_requested_at: None,
        current_acked: false,
        current_pending: false,
    }
}

fn failure_input(now: i64, streak: usize) -> StallInput {
    let mut input = base(now);
    input.last_progress = Some(now.saturating_sub(100));
    input.last_outcome = ToolOutcomeClass::Failed;
    input.failure_streak = streak;
    input.failure_episode_key = Some(failure_episode_key(
        &input.attempt_id,
        &stall_fingerprint("Bash", "{\"cmd\":\"cargo test\"}", ToolOutcomeClass::Failed),
        input.progress_generation,
    ));
    input.failure_tool = Some("Bash".into());
    input
}

fn quiet_key(input: &StallInput) -> String {
    quiet_episode_key(&input.attempt_id, input.progress_generation)
}

#[test]
fn fingerprint_is_outcome_aware_bounded_and_never_exposes_raw_input() {
    let canonical = stall_fingerprint(
        "Read",
        "{ \"path\": \"secret/answer-key.txt\", \"line\": 1 }",
        ToolOutcomeClass::Ok,
    );
    let reordered = stall_fingerprint(
        "Read",
        "{\"line\":1,\"path\":\"secret/answer-key.txt\"}",
        ToolOutcomeClass::Ok,
    );
    assert_eq!(
        canonical, reordered,
        "canonical JSON ignores key order and whitespace"
    );
    assert_eq!(canonical.len(), 64);
    assert!(!canonical.contains("answer-key"));
    assert!(!canonical.contains("secret"));
    assert_ne!(
        canonical,
        stall_fingerprint(
            "Read",
            "{\"path\":\"secret/answer-key.txt\",\"line\":1}",
            ToolOutcomeClass::Failed
        ),
        "outcome is part of the stall fingerprint"
    );
    assert_ne!(
        canonical,
        stall_fingerprint(
            "Grep",
            "{\"path\":\"secret/answer-key.txt\",\"line\":1}",
            ToolOutcomeClass::Ok
        )
    );
    let text_a = stall_fingerprint("Shell", "  echo   hello\nworld ", ToolOutcomeClass::Failed);
    let text_b = stall_fingerprint("Shell", "echo hello world", ToolOutcomeClass::Failed);
    assert_eq!(
        text_a, text_b,
        "non-JSON input compares with whitespace collapsed"
    );
    let long = "x".repeat(MAX_FINGERPRINT_INPUT_BYTES + 100);
    let bounded_a = stall_fingerprint("Shell", &long, ToolOutcomeClass::Failed);
    let bounded_b = stall_fingerprint("Shell", &format!("{long}tail"), ToolOutcomeClass::Failed);
    assert_eq!(bounded_a, bounded_b, "digest input is bounded to 8 KiB");
    let long_tool = "t".repeat(120);
    let hashed = stall_fingerprint(&long_tool, "a", ToolOutcomeClass::Ok);
    assert_eq!(hashed.len(), 64);
    assert_eq!(
        bounded_tool_name(&long_tool),
        format!("tool_hash:{}", &sha256_hex(long_tool.as_bytes())[..16])
    );
    let too_long = "t".repeat(81);
    assert!(bounded_tool_name(&too_long).starts_with("tool_hash:"));
    assert_eq!(bounded_tool_name("Bash"), "Bash");
}

#[test]
fn outcome_classification_only_counts_explicit_evidence() {
    assert_eq!(
        classify_tool_outcome(None, None, None),
        ToolOutcomeClass::Unknown
    );
    assert_eq!(
        classify_tool_outcome(None, None, Some("plain output")),
        ToolOutcomeClass::Unknown,
        "an absent outcome is unknown, never a failure"
    );
    assert_eq!(
        classify_tool_outcome(Some(ToolOutcomeClass::Failed), None, None),
        ToolOutcomeClass::Failed
    );
    assert_eq!(outcome_from_exit_code(0), ToolOutcomeClass::Ok);
    assert_eq!(outcome_from_exit_code(2), ToolOutcomeClass::Failed);
    assert_eq!(
        outcome_from_result_content("{\"exitCode\":1}"),
        ToolOutcomeClass::Failed
    );
    assert_eq!(
        outcome_from_result_content("{\"exit_code\":0}"),
        ToolOutcomeClass::Ok
    );
    assert_eq!(
        outcome_from_result_content("{\"isError\":true}"),
        ToolOutcomeClass::Failed
    );
    assert_eq!(
        outcome_from_result_content("{\"error\":\"boom\"}"),
        ToolOutcomeClass::Failed
    );
    assert_eq!(
        outcome_from_result_content("{\"ok\":false}"),
        ToolOutcomeClass::Unknown
    );
    assert_eq!(
        outcome_from_outcome_value(&serde_json::json!({"outcome": "success"})),
        ToolOutcomeClass::Ok
    );
    assert_eq!(
        outcome_from_outcome_value(&serde_json::json!({"outcome": "failure"})),
        ToolOutcomeClass::Failed
    );
    assert_eq!(
        outcome_from_outcome_value(&serde_json::json!({})),
        ToolOutcomeClass::Unknown
    );
    let key = failure_episode_key("task-1", "fp", 2);
    assert_eq!(key, failure_episode_key("task-1", "fp", 2));
    assert_ne!(key, failure_episode_key("task-2", "fp", 2));
    assert_ne!(key, failure_episode_key("task-1", "fp", 3));
}

#[test]
fn repeated_failure_asks_at_three_then_pauses_at_eight_or_bounded_grace() {
    let mut input = failure_input(1_000, 3);
    let key = input.failure_episode_key.clone().unwrap();
    let said = decide(&input);
    assert!(matches!(
        said,
        StallDecision::Checkpoint { kind, count: 3, ref tool, .. }
            if kind == EPISODE_REPEATED_FAILURE && tool.as_deref() == Some("Bash")
    ));
    assert_eq!(input.episodes_used, 0, "decide is pure");

    // Same episode, request pending: no second notice/request, no pause before stasis/grace.
    input.episodes_used = 1;
    input.current_key = Some(key.clone());
    input.current_pending = true;
    input.current_requested_at = Some(2_000);
    input.now = 2_000;
    input.failure_streak = 5;
    assert_eq!(decide(&input), StallDecision::None);
    input.failure_streak = 8;
    assert!(matches!(
        decide(&input),
        StallDecision::Pause { cause: CAUSE_REPEATED_FAILURE, kind, .. } if kind == EPISODE_REPEATED_FAILURE
    ));
    // Grace min(quiet_secs, 300) = 300; streak 5 still pauses at 300 seconds after the ask.
    input.failure_streak = 5;
    input.now = 2_299;
    assert_eq!(decide(&input), StallDecision::None);
    input.now = 2_300;
    assert!(matches!(
        decide(&input),
        StallDecision::Pause {
            cause: CAUSE_REPEATED_FAILURE,
            ..
        }
    ));
    // A quiet budget above 300 keeps grace capped at 300.
    input.quiet_secs = 900;
    input.now = 2_300;
    assert!(matches!(
        decide(&input),
        StallDecision::Pause {
            cause: CAUSE_REPEATED_FAILURE,
            ..
        }
    ));

    // An acknowledged episode closes; no pause.
    input.current_pending = false;
    input.current_acked = true;
    input.now = 9_999;
    assert_eq!(decide(&input), StallDecision::None);

    // A different episode after progress is a fresh failure episode: ask again (still under cap).
    let mut fresh = failure_input(5_000, 3);
    fresh.episodes_used = 1;
    fresh.current_key = Some("old-episode".into());
    fresh.current_pending = true;
    fresh.current_requested_at = Some(4_000);
    assert!(matches!(
        decide(&fresh),
        StallDecision::Checkpoint { kind, .. } if kind == EPISODE_REPEATED_FAILURE
    ));
    // A third unresolved episode pauses instead of asking again (MAX = 2).
    fresh.episodes_used = MAX_STALL_EPISODES_PER_ATTEMPT;
    fresh.now = 9_999;
    assert!(matches!(
        decide(&fresh),
        StallDecision::Pause {
            cause: CAUSE_REPEATED_FAILURE,
            ..
        }
    ));
}

#[test]
fn unknown_write_turns_the_intervention_into_write_outcome_unknown() {
    let mut input = failure_input(1_000, 3);
    input.write_outcome_unknown = true;
    assert!(matches!(
        decide(&input),
        StallDecision::Pause {
            cause: CAUSE_WRITE_OUTCOME_UNKNOWN,
            count: 3,
            ..
        }
    ));
    let mut quiet = base(1_000 + 300);
    quiet.write_outcome_unknown = true;
    assert!(matches!(
        decide(&quiet),
        StallDecision::Pause {
            cause: CAUSE_WRITE_OUTCOME_UNKNOWN,
            ..
        }
    ));
    let summary = pause_summary(
        CAUSE_WRITE_OUTCOME_UNKNOWN,
        EPISODE_REPEATED_FAILURE,
        Some("Bash"),
        3,
        "episode-key",
    );
    assert!(summary.contains("write_outcome_unknown"));
    assert!(summary.contains("no automatic retry or replay"));
    assert!(summary.contains("episode=episode-key"));
    assert_eq!(
        pause_label(CAUSE_WRITE_OUTCOME_UNKNOWN),
        "Stopped · write outcome unknown"
    );
}

#[test]
fn productive_iteration_outcome_change_and_async_waits_are_exempt() {
    // Below the failure threshold: no failure intervention.
    for streak in 0..3 {
        let mut input = failure_input(1_000, streak);
        input.last_outcome = ToolOutcomeClass::Failed;
        assert_eq!(decide(&input), StallDecision::None, "streak {streak}");
    }
    // Same command passes (outcome change) or an edit changes generation: failure episode resets.
    let mut passed = failure_input(4_000, 0);
    passed.last_outcome = ToolOutcomeClass::Ok;
    assert_eq!(decide(&passed), StallDecision::None);
    let mut edited = failure_input(4_000, 0);
    edited.progress_generation = 9;
    edited.last_progress = Some(4_000);
    edited.last_outcome = ToolOutcomeClass::Unknown;
    assert_eq!(decide(&edited), StallDecision::None);
    // Every valid asynchronous wait is exempt: running job, open call, successful poll,
    // approval/wait_reason, CI delivery, queued/acquiring work.
    let base_failure = failure_input(4_000, 8);
    let mut waits = vec![
        ("running_jobs", {
            let mut i = base_failure.clone();
            i.running_jobs = 1;
            i
        }),
        ("open_tool_calls", {
            let mut i = base_failure.clone();
            i.open_tool_calls = 1;
            i
        }),
        ("polling_wait", {
            let mut i = base_failure.clone();
            i.polling_wait = true;
            i
        }),
        ("approval_or_wait", {
            let mut i = base_failure.clone();
            i.has_approval_or_wait = true;
            i
        }),
        ("ci_delivery", {
            let mut i = base_failure.clone();
            i.ci_delivery = true;
            i
        }),
        ("queued", {
            let mut i = base_failure.clone();
            i.queued_or_acquiring = true;
            i
        }),
    ];
    for (label, input) in waits.drain(..) {
        assert_eq!(decide(&input), StallDecision::None, "{label}");
    }
    // A quiet worker with a running job, open call or successful polling wait never pauses.
    for mutate in [
        |input: &mut StallInput| input.running_jobs = 2,
        |input: &mut StallInput| input.open_tool_calls = 1,
        |input: &mut StallInput| input.polling_wait = true,
        |input: &mut StallInput| input.ci_delivery = true,
        |input: &mut StallInput| input.has_approval_or_wait = true,
    ] {
        let mut input = base(9_999);
        mutate(&mut input);
        assert_eq!(decide(&input), StallDecision::None);
    }
}

#[test]
fn quiet_stall_asks_once_then_pauses_at_stall_or_bounded_grace_and_ack_closes() {
    let mut input = base(1_000 + 300);
    let key = quiet_key(&input);
    assert!(matches!(
        decide(&input),
        StallDecision::Checkpoint { episode_key, kind: EPISODE_QUIET, .. } if episode_key == key
    ));
    input.current_key = Some(key.clone());
    input.current_pending = true;
    input.current_requested_at = Some(1_300);
    input.now = 1_500;
    assert_eq!(decide(&input), StallDecision::None);
    // Pauses at stall_secs (900 after the last progress).
    input.now = 1_000 + 900;
    assert!(matches!(
        decide(&input),
        StallDecision::Pause {
            cause: CAUSE_UNACKNOWLEDGED_STALL,
            kind: EPISODE_STALL,
            ..
        }
    ));
    // Or after bounded grace min(quiet_secs, 300) even before stall_secs.
    let mut early = base(1_900);
    early.quiet_secs = 300;
    early.stall_secs = 3_600;
    early.current_key = Some(quiet_key(&early));
    early.current_pending = true;
    early.current_requested_at = Some(1_900);
    early.now = 2_199;
    assert_eq!(decide(&early), StallDecision::None);
    early.now = 2_200;
    assert!(matches!(
        decide(&early),
        StallDecision::Pause {
            cause: CAUSE_UNACKNOWLEDGED_STALL,
            ..
        }
    ));
    // Acknowledged: closed, no pause.
    let mut acked = base(9_999);
    acked.current_key = Some(quiet_key(&acked));
    acked.current_acked = true;
    acked.now = 99_999;
    assert_eq!(decide(&acked), StallDecision::None);
    // Below quiet: no intervention.
    assert_eq!(decide(&base(1_299)), StallDecision::None);
    // Third unresolved episode pauses instead of asking.
    let mut third = base(2_000);
    third.episodes_used = MAX_STALL_EPISODES_PER_ATTEMPT;
    assert!(matches!(
        decide(&third),
        StallDecision::Pause {
            cause: CAUSE_UNACKNOWLEDGED_STALL,
            ..
        }
    ));
    // A newly progressed generation has a new quiet key and is asked, not paused.
    let mut progressed = base(2_000);
    progressed.progress_generation = 5;
    progressed.episodes_used = 1;
    progressed.current_key = Some(quiet_episode_key("task-1", 4));
    progressed.current_pending = true;
    progressed.current_requested_at = Some(1_999);
    progressed.now = 2_000;
    assert!(matches!(
        decide(&progressed),
        StallDecision::Checkpoint { .. }
    ));
    assert_ne!(
        quiet_episode_key("task-1", 4),
        quiet_episode_key("task-1", 5)
    );
    assert_ne!(
        quiet_episode_key("task-1", 4),
        quiet_episode_key("task-2", 4)
    );
}

#[test]
fn closed_causes_labels_and_summaries_are_bounded_and_never_include_arguments() {
    assert_eq!(
        pause_label(CAUSE_REPEATED_FAILURE),
        "Stopped · repeated failure"
    );
    assert_eq!(
        pause_label(CAUSE_UNACKNOWLEDGED_STALL),
        "Stopped · unacknowledged stall"
    );
    let summary = pause_summary(
        CAUSE_REPEATED_FAILURE,
        EPISODE_REPEATED_FAILURE,
        Some("Bash"),
        8,
        "abc",
    );
    assert!(summary.contains("stall pause: repeated_failure"));
    assert!(summary.contains("kind=repeated_failure"));
    assert!(summary.contains("tool=Bash"));
    assert!(summary.contains("count=8"));
    assert!(summary.contains("no automatic retry; resume after review"));
    assert!(summary.len() <= 260);
    let long_tool = "t".repeat(200);
    let long_summary = pause_summary(
        CAUSE_UNACKNOWLEDGED_STALL,
        EPISODE_STALL,
        Some(&long_tool),
        1,
        &"k".repeat(200),
    );
    assert!(long_summary.len() <= 260);
    assert!(long_summary.contains("tool=tool_hash:"));
    assert!(!long_summary.contains(&long_tool));
    assert!(!long_summary.contains(&"k".repeat(65)));
}

#[test]
fn queued_acquiring_and_unknown_write_helpers_are_scoped() {
    assert!(!is_queued_or_acquiring("running", None));
    assert!(!is_queued_or_acquiring("running", Some("running")));
    assert!(is_queued_or_acquiring("queued", None));
    assert!(is_queued_or_acquiring("acquiring", None));
    for state in ["queued", "acquiring", "claimed", "pending", "starting"] {
        assert!(is_queued_or_acquiring("running", Some(state)), "{state}");
    }
    assert!(!is_queued_or_acquiring("running", Some("executing")));

    // Unknown write evidence is scoped to the current run when one is live.
    assert!(unknown_write_evidence(
        true,
        false,
        "run-now",
        Some(1_000),
        Some("run-now"),
        Some(900)
    ));
    assert!(!unknown_write_evidence(
        true,
        false,
        "run-old",
        Some(1_000),
        Some("run-now"),
        Some(900)
    ));
    assert!(!unknown_write_evidence(
        true,
        true,
        "run-now",
        Some(1_000),
        Some("run-now"),
        Some(900)
    ));
    assert!(!unknown_write_evidence(
        false,
        false,
        "run-now",
        Some(1_000),
        Some("run-now"),
        Some(900)
    ));
    // With no live run (paused/fallback), only rows created at or after the attempt started count.
    assert!(unknown_write_evidence(
        true,
        false,
        "run-any",
        Some(1_000),
        None,
        Some(1_000)
    ));
    assert!(unknown_write_evidence(
        true,
        false,
        "run-any",
        Some(1_100),
        None,
        Some(1_000)
    ));
    assert!(!unknown_write_evidence(
        true,
        false,
        "run-any",
        Some(999),
        None,
        Some(1_000)
    ));
    assert!(!unknown_write_evidence(
        true,
        false,
        "run-any",
        None,
        None,
        Some(1_000)
    ));
    assert!(!unknown_write_evidence(
        true,
        false,
        "",
        Some(1_000),
        None,
        Some(1_000)
    ));
}

#[tokio::test]
async fn evaluate_skips_tick_on_thread_event_tail_store_error() {
    use crate::app::{Core, CoreConfig};
    use crate::crew::channel_runner::ActiveChannelBotRun;
    let dir = crate::testing::TempDir::new();
    let cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    let core = std::sync::Arc::new(Core::open(cfg).unwrap());
    let run = ActiveChannelBotRun {
        parent_thread_id: "parent-1".into(),
        project_id: "proj-1".into(),
        bot_id: "builder".into(),
        bot_name: "Builder".into(),
        role: orbyn_contracts::CrewBotRole::Builder,
        worktree_isolated: false,
        task_id: "task-1".into(),
        depth: 0,
        origin: orbyn_contracts::DelegationOrigin::ChiefOfStaff,
        batch_run_id: None,
        caller_thread_id: None,
        worktree: None,
        owned_paths: Vec::new(),
        engine: "alpha".into(),
        reports_subagents: false,
        native_subagents: Default::default(),
        waiting_approval: false,
        execution_policy: Default::default(),
        turn_budget: 0,
        turns_used: 0,
        step_count: 0,
    };
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .active_by_child
        .insert("worker-1".into(), run);
    let db = core.config.data_dir.join("orbyn.sqlite3");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE thread_events")
        .unwrap();
    assert!(!runtime::evaluate(&core, "worker-1", 10_000).await);
    assert!(
        !core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key("task-1")
    );
}
