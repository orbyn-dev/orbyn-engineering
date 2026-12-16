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
