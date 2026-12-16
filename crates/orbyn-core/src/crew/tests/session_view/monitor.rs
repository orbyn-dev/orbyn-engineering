//! Progress-based quiet/stall and repeated-call tests for the session view.

use orbyn_contracts::{AgUiEvent, ThreadEvent};
use serde_json::json;

use crate::crew::session_view::{ProgressScan, QuietPolicy, notice_of_progress, scan_progress};

fn event(seq: i64, ts: &str, payload: AgUiEvent) -> ThreadEvent {
    ThreadEvent {
        seq,
        thread_id: "worker".into(),
        run_id: Some("run-1".into()),
        ts: ts.into(),
        event: payload,
    }
}

fn tool_events(prefix: &str, name: &str, args: &str, count: usize) -> Vec<AgUiEvent> {
    let mut events = Vec::new();
    for n in 0..count {
        let id = format!("{prefix}-{n}");
        let ts = format!("2026-12-16T10:00:0{n}Z");
        let _ = ts;
        events.push(AgUiEvent::ToolCallStart {
            tool_call_id: id.clone(),
            tool_call_name: name.into(),
        });
        events.push(AgUiEvent::ToolCallArgs {
            tool_call_id: id.clone(),
            delta: args.into(),
        });
        events.push(AgUiEvent::ToolCallEnd { tool_call_id: id });
    }
    events
}

fn at(seq: i64, second: &str, payload: AgUiEvent) -> ThreadEvent {
    event(seq, &format!("2026-12-16T10:00:{second}Z"), payload)
}

#[test]
fn repeated_identical_calls_are_activity_without_progress_and_quiet_is_not_a_cancel() {
    // Three identical Grep calls: activity keeps rising, progress stays at the first call, and
    // the loop is reported once as repeat_calls rather than as quiet.
    let events: Vec<ThreadEvent> = tool_events("g", "Grep", "{\"pattern\":\"focus\"}", 3)
        .into_iter()
        .enumerate()
        .map(|(n, event)| at(n as i64 + 1, &format!("0{n}"), event))
        .collect();
    let scan = scan_progress(&events);
    assert_eq!(scan.repeat_peak, 3);
    assert_eq!(scan.repeat_tool.as_deref(), Some("Grep"));
    // Progress is the first call's End; the later identical calls add activity only.
    let first_end = crate::util::parse_time("2026-12-16T10:00:02Z").unwrap();
    assert_eq!(scan.last_progress, Some(first_end));
    assert_eq!(
        scan.last_activity,
        Some(crate::util::parse_time("2026-12-16T10:00:08Z").unwrap())
    );
    let policy = QuietPolicy::default();
    let notice =
        notice_of_progress(&scan, first_end, first_end + 10 * 60, policy).expect("a loop notice");
    assert_eq!(notice.0, "repeat_calls");
    assert!(notice.1.contains("Grep") && notice.1.contains("3"));

    // A distinct call is progress; a healthy worker is quiet only after the review points.
    let events: Vec<ThreadEvent> = tool_events("a", "Read", "{\"path\":\"a\"}", 1)
        .into_iter()
        .chain(tool_events("b", "Grep", "{\"pattern\":\"b\"}", 1))
        .enumerate()
        .map(|(n, event)| at(n as i64 + 1, &format!("0{n}"), event))
        .collect();
    let scan = scan_progress(&events);
    assert_eq!(scan.repeat_peak, 1);
    let last = scan.last_progress.unwrap();
    assert_eq!(
        notice_of_progress(&scan, last, last + 60, policy).map(|(code, _)| code),
        None
    );
    assert_eq!(
        notice_of_progress(&scan, last, last + 5 * 60, policy).map(|(code, _)| code),
        Some("stuck_quiet")
    );
    assert_eq!(
        notice_of_progress(&scan, last, last + 15 * 60, policy).map(|(code, _)| code),
        Some("possible_stall")
    );
    // The thresholds are configurable review points; nothing here cancels the worker.
    let custom = QuietPolicy {
        quiet_secs: 60,
        stall_secs: 120,
    };
    assert_eq!(
        notice_of_progress(&scan, last, last + 61, custom).map(|(code, _)| code),
        Some("stuck_quiet")
    );
    assert_eq!(
        notice_of_progress(&scan, last, last + 121, custom).map(|(code, _)| code),
        Some("possible_stall")
    );

    // One call's End and Result finalize once: a normal single call is not a repeat.
    let single = vec![
        at(
            1,
            "01",
            AgUiEvent::ToolCallStart {
                tool_call_id: "one".into(),
                tool_call_name: "Read".into(),
            },
        ),
        at(
            2,
            "02",
            AgUiEvent::ToolCallEnd {
                tool_call_id: "one".into(),
            },
        ),
        at(
            3,
            "03",
            AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "one".into(),
                content: "ok".into(),
                role: None,
            },
        ),
    ];
    assert_eq!(scan_progress(&single).repeat_peak, 1);

    // A running background job is counted so the caller can exempt a healthy long job.
    let jobs = vec![
        at(
            1,
            "10",
            AgUiEvent::Custom {
                name: "background.task.started".into(),
                value: json!({ "taskId": "bg-1", "kind": "shell", "command": "cargo test" }),
            },
        ),
        at(
            2,
            "11",
            AgUiEvent::Custom {
                name: "background.task.progress".into(),
                value: json!({ "taskId": "bg-1", "elapsedSecs": 90 }),
            },
        ),
    ];
    let scan: ProgressScan = scan_progress(&jobs);
    assert_eq!(scan.running_jobs, 1);
    assert_eq!(scan.repeat_peak, 0);
}

fn call(seq: i64, second: &str, id: &str, name: &str, args: &str) -> Vec<ThreadEvent> {
    vec![
        at(
            seq,
            second,
            AgUiEvent::ToolCallStart {
                tool_call_id: id.into(),
                tool_call_name: name.into(),
            },
        ),
        at(
            seq + 1,
            second,
            AgUiEvent::ToolCallArgs {
                tool_call_id: id.into(),
                delta: args.into(),
            },
        ),
        at(
            seq + 2,
            second,
            AgUiEvent::ToolCallEnd {
                tool_call_id: id.into(),
            },
        ),
    ]
}

fn outcome(seq: i64, second: &str, id: &str, result: &str) -> ThreadEvent {
    at(
        seq,
        second,
        AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({ "toolCallId": id, "outcome": result }),
        },
    )
}

fn repeated(
    prefix: &str,
    name: &str,
    args: &str,
    count: usize,
    start_seq: i64,
    start_second: usize,
) -> Vec<ThreadEvent> {
    let mut events = Vec::new();
    for n in 0..count {
        let id = format!("{prefix}-{n}");
        let second = format!("{:02}", start_second + n);
        events.extend(call(start_seq + (n as i64) * 3, &second, &id, name, args));
    }
    events
}

fn notice_for(events: &[ThreadEvent]) -> Option<(&'static str, String)> {
    let scan = scan_progress(events);
    let last = scan.last_progress.unwrap_or(0);
    notice_of_progress(&scan, last, last + 60, QuietPolicy::default())
}

#[test]
fn repeated_calls_escalate_at_three_five_and_eight_and_reset_on_a_different_call() {
    for (count, marker, absent) in [
        (
            3usize,
            "activity without progress",
            "still making no progress",
        ),
        (4, "activity without progress", "still making no progress"),
        (5, "still making no progress", "Loop warning"),
        (7, "still making no progress", "Loop warning"),
        (8, "Loop warning", "activity without progress"),
        (9, "Loop warning", "still making no progress"),
    ] {
        let events = repeated("g", "Grep", "{\"pattern\":\"focus\"}", count, 1, 0);
        let scan = scan_progress(&events);
        assert_eq!(scan.repeat_streak, count);
        assert_eq!(scan.repeat_peak, count);
        assert_eq!(scan.repeat_tool.as_deref(), Some("Grep"));
        let (code, reason) = notice_for(&events).expect("a repeat_calls notice");
        assert_eq!(code, "repeat_calls");
        assert!(reason.contains("Grep"), "count {count}: {reason}");
        assert!(
            reason.contains(&count.to_string()),
            "count {count}: {reason}"
        );
        assert!(reason.contains(marker), "count {count}: {reason}");
        assert!(!reason.contains(absent), "count {count}: {reason}");
    }

    // Same JSON arguments in another key order or spacing are one chain; new arguments reset it.
    let mut events = call(
        1,
        "01",
        "c1",
        "Grep",
        "{\"pattern\":\"focus\",\"path\":\"src\"}",
    );
    events.extend(call(
        4,
        "02",
        "c2",
        "Grep",
        "{\"path\": \"src\", \"pattern\": \"focus\"}",
    ));
    events.extend(call(
        7,
        "03",
        "c3",
        "Grep",
        "{\"path\":\"src\",\"pattern\":\"focus\"}",
    ));
    let scan = scan_progress(&events);
    assert_eq!(scan.repeat_streak, 3);
    assert!(notice_for(&events).is_some(), "key order is canonical");

    let mut reset = events.clone();
    reset.extend(call(
        10,
        "04",
        "c4",
        "Grep",
        "{\"path\":\"src\",\"pattern\":\"other\"}",
    ));
    reset.extend(call(
        13,
        "05",
        "c5",
        "Grep",
        "{\"path\":\"src\",\"pattern\":\"other\"}",
    ));
    let scan = scan_progress(&reset);
    assert_eq!(
        scan.repeat_streak, 2,
        "different arguments start a new chain"
    );
    assert_eq!(scan.repeat_peak, 3, "the earlier peak stays in history");
    assert!(
        notice_for(&reset).is_none(),
        "a reset chain is no longer a loop"
    );

    // A different tool resets the chain and clears the repeat notice.
    let mut tool_reset = repeated("g", "Grep", "{\"pattern\":\"focus\"}", 8, 1, 0);
    tool_reset.extend(call(30, "30", "r1", "Read", "{\"path\":\"a\"}"));
    let scan = scan_progress(&tool_reset);
    assert_eq!(scan.repeat_streak, 1);
    assert_eq!(scan.repeat_peak, 8);
    assert_eq!(scan.repeat_tool, None);
    assert!(
        notice_for(&tool_reset).is_none(),
        "a different tool resets the chain"
    );
}

#[test]
fn successful_polling_calls_end_the_chain_while_failed_and_unconfirmed_polls_count() {
    // Three successful waits with identical arguments: no repeat, and waiting is not progress.
    let mut polls = Vec::new();
    for n in 0..3 {
        let id = format!("wait-{n}");
        let seq = 1 + n * 4;
        polls.extend(call(
            seq,
            &format!("0{n}"),
            &id,
            "orbyn_thread_wait",
            "{\"thread_id\":\"w1\",\"seconds\":40}",
        ));
        polls.push(outcome(seq + 3, &format!("1{n}"), &id, "success"));
    }
    let scan = scan_progress(&polls);
    assert_eq!(scan.repeat_streak, 0);
    assert_eq!(scan.repeat_peak, 0);
    assert_eq!(
        scan.last_progress, None,
        "a successful wait is activity, not progress"
    );
    assert_eq!(notice_for(&polls).map(|(code, _)| code), None);

    // The same tools behind the MCP server prefix are still polling tools.
    let mut prefixed = Vec::new();
    for n in 0..3 {
        let id = format!("pw-{n}");
        let seq = 1 + n * 4;
        prefixed.extend(call(
            seq,
            &format!("0{n}"),
            &id,
            "mcp__orbyn_engineering__orbyn_thread_wait",
            "{\"thread_id\":\"w1\"}",
        ));
        prefixed.push(outcome(seq + 3, &format!("1{n}"), &id, "success"));
    }
    assert_eq!(scan_progress(&prefixed).repeat_streak, 0);
    assert!(notice_for(&prefixed).is_none());

    // A successful poll between identical normal calls resets the chain: two Grep, one wait, two Grep.
    let mut mixed = call(1, "01", "g1", "Grep", "{\"pattern\":\"focus\"}");
    mixed.extend(call(4, "02", "g2", "Grep", "{\"pattern\":\"focus\"}"));
    mixed.extend(call(
        7,
        "03",
        "w-mid",
        "orbyn_thread_wait",
        "{\"thread_id\":\"w1\"}",
    ));
    mixed.push(outcome(10, "04", "w-mid", "success"));
    mixed.extend(call(11, "05", "g3", "Grep", "{\"pattern\":\"focus\"}"));
    mixed.extend(call(14, "06", "g4", "Grep", "{\"pattern\":\"focus\"}"));
    let scan = scan_progress(&mixed);
    assert_eq!(scan.repeat_streak, 2);
    assert_eq!(
        scan.repeat_peak, 2,
        "the successful poll ended the chain without counting"
    );
    assert!(notice_for(&mixed).is_none());
    // One more identical Grep reaches the gentle tier at three.
    mixed.extend(call(17, "07", "g5", "Grep", "{\"pattern\":\"focus\"}"));
    let (code, reason) = notice_for(&mixed).expect("gentle repeat after the poll");
    assert_eq!(code, "repeat_calls");
    assert!(reason.contains("Grep") && reason.contains("3"), "{reason}");

    // Failed polls count like any call: three identical failed waits are activity without progress.
    let mut failed = Vec::new();
    for n in 0..3 {
        let id = format!("fw-{n}");
        let seq = 1 + n * 4;
        failed.extend(call(
            seq,
            &format!("1{n}"),
            &id,
            "orbyn_thread_wait",
            "{\"thread_id\":\"w2\",\"seconds\":40}",
        ));
        failed.push(outcome(seq + 3, &format!("2{n}"), &id, "failure"));
    }
    let scan = scan_progress(&failed);
    assert_eq!(scan.repeat_streak, 3);
    assert_eq!(scan.repeat_peak, 3);
    let (code, reason) = notice_for(&failed).expect("failed polls count");
    assert_eq!(code, "repeat_calls");
    assert!(
        reason.contains("orbyn_thread_wait") && reason.contains("3"),
        "{reason}"
    );
    // A failed poll with different arguments starts a new chain.
    failed.extend(call(
        13,
        "30",
        "fw-b",
        "orbyn_thread_wait",
        "{\"thread_id\":\"w2\",\"seconds\":20}",
    ));
    failed.push(outcome(16, "31", "fw-b", "failure"));
    assert_eq!(scan_progress(&failed).repeat_streak, 1);
    assert!(notice_for(&failed).is_none());

    // A poll with no reported outcome is not proven successful and counts conservatively.
    let mut unconfirmed = Vec::new();
    for n in 0..3 {
        let seq = 1 + n * 3;
        unconfirmed.extend(call(
            seq,
            &format!("3{n}"),
            &format!("u-{n}"),
            "orbyn_preview_wait_for",
            "{\"tab_id\":\"t1\",\"selector\":\"#done\"}",
        ));
    }
    let scan = scan_progress(&unconfirmed);
    assert_eq!(scan.repeat_streak, 3);
    assert!(notice_for(&unconfirmed).is_some());
}
