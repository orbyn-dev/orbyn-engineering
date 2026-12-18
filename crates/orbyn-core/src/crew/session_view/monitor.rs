//! Progress, repeated-call and quiet/stall monitoring over worker events.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{AgUiEvent, ThreadEvent};

use super::workers::non_empty;
use crate::crew::stall::{
    ToolOutcomeClass, bounded_tool_name, classify_tool_outcome,
    failure_episode_key as compute_failure_episode_key, outcome_from_outcome_value,
    stall_fingerprint,
};
use crate::util::parse_time;

/// The review points for a quiet or possibly stalled worker. Never a cancellation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QuietPolicy {
    pub quiet_secs: i64,
    pub stall_secs: i64,
}

impl Default for QuietPolicy {
    fn default() -> Self {
        Self {
            quiet_secs: 5 * 60,
            stall_secs: 15 * 60,
        }
    }
}

/// Consecutive identical calls that trigger an escalating `repeat_calls` notice: a gentle review
/// point, a repeated-call warning, then a loop warning. These mirror the pinned DeepSeek
/// `repeat-tool-reminder` defaults `[3, 5, 8]`; Orbyn has no engine prompt injection, so the
/// escalation is carried by the Chief-facing notice copy instead of an injected reminder.
pub(crate) const REPEAT_TRIAL_THRESHOLDS: [usize; 3] = [3, 5, 8];

/// Orbyn's polling tools: waits and status reads that observe changing state. A successful call of
/// one of these ends the repeat chain without counting, like the pinned DeepSeek
/// `restartCountAfter` patterns, so waiting for a long thread or preview is not reported as a
/// repeated-call loop. Failed calls and calls with no reported `tool.outcome` still count.
///
/// The list is Orbyn's own worker-visible MCP tools (`orbyn_engineering` server, bare or with an
/// MCP namespace prefix such as `mcp__orbyn_engineering__`). Orbyn exposes no worker tool that
/// reads background job output: background jobs arrive as `background.task.*` events and the
/// session view, not a tool call. Engine-native background-output readers are not listed because
/// their names are not part of Orbyn's contract and are not observed uniformly across engines.
pub(crate) const POLLING_TOOLS: &[&str] = &[
    "orbyn_thread_wait",
    "orbyn_preview_wait_for",
    "orbyn_task_status",
    "orbyn_preview_status",
    "orbyn_pending_requests",
    "orbyn_queue_list",
];

/// Whether a tool call is one of Orbyn's polling calls, bare or namespaced by an engine's MCP
/// server prefix (for example `mcp__orbyn_engineering__orbyn_thread_wait`).
fn is_polling_tool(name: &str) -> bool {
    POLLING_TOOLS.iter().any(|tool| {
        name == *tool
            || name.strip_suffix(tool).is_some_and(|prefix| {
                prefix.ends_with("__") || prefix.ends_with('.') || prefix.ends_with('/')
            })
    })
}

/// Whether a tool call is the Crew worker's `crew_report`, bare or namespaced by an MCP prefix.
fn is_report_tool(name: &str) -> bool {
    name == "crew_report"
        || name.strip_suffix("crew_report").is_some_and(|prefix| {
            prefix.ends_with("__") || prefix.ends_with('.') || prefix.ends_with('/')
        })
}

/// Canonical JSON with object keys sorted at every level and no insignificant whitespace, so key
/// order and formatting never split one repeated-call chain.
fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            let members: Vec<String> = entries
                .into_iter()
                .map(|(key, value)| {
                    let encoded = serde_json::to_string(key).unwrap_or_default();
                    format!("{encoded}:{}", canonical_json(value))
                })
                .collect();
            format!("{{{}}}", members.join(","))
        }
        serde_json::Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", items.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// The full canonical arguments used as the repeat-chain identity. JSON arguments are compared
/// parsed and key-sorted; arguments that are not JSON compare with whitespace collapsed. The
/// string is never truncated because the chain key must stay exact, and the notice never quotes
/// arguments so there is no preview to cap.
fn canonical_arguments(raw: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(value) => canonical_json(&value),
        Err(_) => raw.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// What a worker's event history says about activity, progress and repeated calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgressScan {
    /// The timestamp of the newest event of any kind.
    pub last_activity: Option<i64>,
    /// The timestamp of the newest meaningful progress: a distinct tool call, a changed plan, a
    /// text end, a run boundary, a non-noise custom event, or a background job ending.
    pub last_progress: Option<i64>,
    /// Event sequence of the newest meaningful progress (including run boundaries and custom
    /// events, excluding outcome metadata). Together with the attempt start it names one quiet/stall
    /// episode: a checkpoint request dedupes within it and new progress re-arms a new one.
    pub last_progress_seq: Option<i64>,
    /// Newest event sequence that can acknowledge a checkpoint request: a distinct tool call, a
    /// changed plan, a worker text/report end or a background job end. Bare run boundaries, user
    /// prompt ends and tool outcomes do not acknowledge, so a stop, error, cancellation or the
    /// ask's own prompt is never an answer.
    pub ack_progress_seq: Option<i64>,
    /// Newest report event sequence: a non-user text end or a `crew_report` tool call.
    pub ack_report_seq: Option<i64>,
    /// The longest run of consecutive identical counted tool calls in the history.
    pub repeat_peak: usize,
    /// The current run of consecutive identical counted tool calls at the end of the history. A
    /// different tool or arguments, or a successful polling call, resets it.
    pub repeat_streak: usize,
    /// The tool of the current run once `repeat_streak` reaches the first repeat threshold.
    pub repeat_tool: Option<String>,
    /// Background jobs still running on this thread.
    pub running_jobs: usize,
    /// Increments on every existing meaningful-progress event (not on polling success, background
    /// progress/heartbeat, outcome metadata or run noise).
    pub progress_generation: u64,
    /// Consecutive identical failed fingerprints at the current progress generation.
    pub failure_streak: usize,
    /// Fingerprint of the newest finalized counted call; bounded digest only, never raw input.
    pub fingerprint: Option<String>,
    /// Durable episode key for the current failed fingerprint at the current generation:
    /// sha256(attempt id + fingerprint + progress generation). None unless the newest call failed.
    pub failure_episode_key: Option<String>,
    /// ToolCallStart events without a terminal ToolCallEnd/ToolCallResult.
    pub open_tool_calls: usize,
    /// Outcome class of the newest finalized counted call.
    pub last_tool_outcome: ToolOutcomeClass,
    /// The newest finalized counted call was a successful polling wait; no failure episode and no
    /// quiet/stall pause while it remains the latest activity. Not progress.
    pub polling_wait_active: bool,
}

/// Record one meaningful-progress event: advance its timestamp/sequence, bump progress generation
/// and close any failure episode. Polling success, outcome metadata and background progress do not
/// call this.
fn mark_progress(scan: &mut ProgressScan, ts: Option<i64>, seq: i64, ack: bool, report: bool) {
    scan.last_progress = scan.last_progress.max(ts);
    scan.last_progress_seq = Some(seq);
    if ack {
        scan.ack_progress_seq = Some(seq);
    }
    if report {
        scan.ack_report_seq = Some(seq);
    }
    scan.progress_generation += 1;
    scan.polling_wait_active = false;
    scan.failure_streak = 0;
    scan.failure_episode_key = None;
}

/// A worker's progress folded from its thread events. Repeated identical normalized tool calls
/// count as activity but not as progress; `ToolCallEnd` and `ToolCallResult` for one call count
/// once. Identity is the tool name plus its full canonical arguments. A polling call with a
/// reported successful `tool.outcome` ends the chain without counting and is not progress; a
/// failed or unreported poll counts like any other call.
pub(crate) fn scan_progress(events: &[ThreadEvent]) -> ProgressScan {
    scan_progress_for(events, "")
}

/// scan_progress with the attempt id used in the durable failure-episode key. The raw arguments
/// are never stored: only bounded fingerprints and outcome classes leave scan_progress_for.
pub(crate) fn scan_progress_for(events: &[ThreadEvent], attempt_id: &str) -> ProgressScan {
    let mut scan = ProgressScan::default();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut args: BTreeMap<String, String> = BTreeMap::new();
    let mut finalized: BTreeSet<String> = BTreeSet::new();
    let mut last_identity: Option<String> = None;
    let mut streak: usize = 0;
    let mut last_plan: Option<String> = None;
    let mut running_jobs: BTreeSet<String> = BTreeSet::new();
    let mut user_messages: BTreeSet<String> = BTreeSet::new();
    let successful: BTreeSet<String> = events
        .iter()
        .filter_map(|row| match &row.event {
            AgUiEvent::Custom { name, value }
                if name == "tool.outcome" && value["outcome"].as_str() == Some("success") =>
            {
                non_empty(value["toolCallId"].as_str()).map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    let mut explicit_outcomes: BTreeMap<String, ToolOutcomeClass> = BTreeMap::new();
    let mut exit_codes: BTreeMap<String, i64> = BTreeMap::new();
    let mut result_contents: BTreeMap<String, String> = BTreeMap::new();
    for row in events {
        match &row.event {
            AgUiEvent::Custom { name, value } if name == "tool.outcome" => {
                if let Some(id) = non_empty(value["toolCallId"].as_str()) {
                    explicit_outcomes.insert(id.to_owned(), outcome_from_outcome_value(value));
                }
            }
            AgUiEvent::Custom { name, value } if name == "tool.finished" => {
                if let Some(id) = non_empty(value["toolCallId"].as_str())
                    && let Some(code) = value["exitCode"].as_i64()
                {
                    exit_codes.insert(id.to_owned(), code);
                }
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                result_contents.insert(tool_call_id.clone(), content.clone());
            }
            _ => {}
        }
    }
    for row in events {
        let ts = parse_time(&row.ts);
        if ts.is_some() {
            scan.last_activity = scan.last_activity.max(ts);
        }
        match &row.event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                names.insert(tool_call_id.clone(), tool_call_name.clone());
                args.entry(tool_call_id.clone()).or_default();
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                args.entry(tool_call_id.clone())
                    .or_default()
                    .push_str(delta);
            }
            AgUiEvent::ToolCallEnd { tool_call_id }
            | AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                if !finalized.insert(tool_call_id.clone()) {
                    continue;
                }
                let name = names.get(tool_call_id).cloned().unwrap_or_default();
                let report_call = is_report_tool(&name);
                let raw = args.get(tool_call_id).cloned().unwrap_or_default();
                let outcome = classify_tool_outcome(
                    explicit_outcomes.get(tool_call_id).copied(),
                    exit_codes.get(tool_call_id).copied(),
                    result_contents.get(tool_call_id).map(String::as_str),
                );
                let fingerprint = stall_fingerprint(&name, &raw, outcome);
                let previous_outcome = scan.last_tool_outcome;
                let previous_fingerprint = scan.fingerprint.clone();
                scan.last_tool_outcome = outcome;
                if is_polling_tool(&name) && successful.contains(tool_call_id) {
                    // A successful wait or status poll ends the chain without counting; waiting is
                    // activity, not progress, and it closes any failure episode.
                    last_identity = None;
                    streak = 0;
                    scan.repeat_streak = 0;
                    scan.repeat_tool = None;
                    scan.failure_streak = 0;
                    scan.failure_episode_key = None;
                    scan.polling_wait_active = true;
                    scan.fingerprint = Some(fingerprint);
                    continue;
                }
                scan.polling_wait_active = false;
                let identity = format!("{name}|{}", canonical_arguments(&raw));
                if last_identity.as_deref() == Some(identity.as_str()) {
                    streak += 1;
                } else {
                    last_identity = Some(identity);
                    streak = 1;
                }
                scan.repeat_peak = scan.repeat_peak.max(streak);
                scan.repeat_streak = streak;
                scan.repeat_tool =
                    (streak >= REPEAT_TRIAL_THRESHOLDS[0]).then_some(bounded_tool_name(&name));
                if streak <= 1 {
                    mark_progress(&mut scan, ts, row.seq, true, report_call);
                }
                let repeated_failure = outcome == ToolOutcomeClass::Failed
                    && scan.failure_streak > 0
                    && previous_fingerprint.as_deref() == Some(fingerprint.as_str())
                    && previous_outcome == ToolOutcomeClass::Failed;
                if outcome == ToolOutcomeClass::Failed {
                    scan.failure_streak = if repeated_failure {
                        scan.failure_streak + 1
                    } else {
                        1
                    };
                    scan.failure_episode_key = Some(compute_failure_episode_key(
                        attempt_id,
                        &fingerprint,
                        scan.progress_generation,
                    ));
                } else {
                    scan.failure_streak = 0;
                    scan.failure_episode_key = None;
                }
                scan.fingerprint = Some(fingerprint);
            }
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => {
                let text = content.to_string();
                if last_plan.as_deref() != Some(text.as_str()) {
                    last_plan = Some(text);
                    mark_progress(&mut scan, ts, row.seq, true, false);
                }
            }
            AgUiEvent::TextMessageStart { message_id, role }
                if role.eq_ignore_ascii_case("user") =>
            {
                user_messages.insert(message_id.clone());
            }
            AgUiEvent::TextMessageEnd { message_id } => {
                let report = !user_messages.contains(message_id);
                mark_progress(&mut scan, ts, row.seq, report, report);
            }
            AgUiEvent::RunStarted { .. }
            | AgUiEvent::RunFinished { .. }
            | AgUiEvent::RunError { .. } => {
                mark_progress(&mut scan, ts, row.seq, false, false);
            }
            AgUiEvent::Custom { name, value } => match name.as_str() {
                "background.task.started" => {
                    if let Some(id) = non_empty(value["taskId"].as_str()) {
                        running_jobs.insert(id.to_owned());
                    }
                }
                "background.task.ended" => {
                    if let Some(id) = non_empty(value["taskId"].as_str()) {
                        running_jobs.remove(id);
                    }
                    mark_progress(&mut scan, ts, row.seq, true, false);
                }
                "background.task.progress" | "tool.heartbeat" | "context.compacting" => {}
                "tool.outcome" | "tool.finished" => {
                    // Outcome metadata belongs to the call whose End/Result already marks
                    // progress; it never advances progress generation (so a failure streak can
                    // reach 3/8), and a successful polling call's metadata is not progress either.
                    let id = non_empty(value["toolCallId"].as_str());
                    let polling_tool = id.is_some_and(|id| {
                        names
                            .get(id)
                            .map(String::as_str)
                            .is_some_and(is_polling_tool)
                    });
                    let polling_success = polling_tool
                        && match name.as_str() {
                            "tool.outcome" => value["outcome"].as_str() == Some("success"),
                            "tool.finished" => value["exitCode"].as_i64() == Some(0),
                            _ => false,
                        };
                    if !polling_success {
                        scan.last_progress = scan.last_progress.max(ts);
                    }
                }
                _ => {
                    mark_progress(&mut scan, ts, row.seq, false, false);
                }
            },
            _ => {}
        }
    }
    scan.running_jobs = running_jobs.len();
    scan.open_tool_calls = names.keys().filter(|id| !finalized.contains(*id)).count();
    scan
}

/// The monitoring notice a worker's progress warrants, if any. A current repeat run is reported
/// once as `repeat_calls` with escalating copy: gentle at 3, repeated at 5 and a loop warning at
/// 8 (`REPEAT_TRIAL_THRESHOLDS`); a different tool or arguments, or a successful polling call,
/// resets it. Otherwise elapsed silence crosses the quiet and possible-stall review points.
/// Nothing here cancels or retries work.
pub(crate) fn notice_of_progress(
    scan: &ProgressScan,
    last_progress: i64,
    now: i64,
    policy: QuietPolicy,
) -> Option<(&'static str, String)> {
    if scan.repeat_streak >= REPEAT_TRIAL_THRESHOLDS[0] {
        let tool = scan.repeat_tool.as_deref().unwrap_or("a tool call");
        let count = scan.repeat_streak;
        let reason = if count >= REPEAT_TRIAL_THRESHOLDS[2] {
            format!(
                "Loop warning: {tool} was called {count} times in a row with identical arguments and is not making progress; stop repeating it and use a different approach."
            )
        } else if count >= REPEAT_TRIAL_THRESHOLDS[1] {
            format!(
                "Repeated identical {tool} calls ({count}) are still making no progress; use the previous result or different arguments."
            )
        } else {
            format!("Repeated identical {tool} calls ({count}) are activity without progress.")
        };
        return Some(("repeat_calls", reason));
    }
    let idle = now.saturating_sub(last_progress).max(0);
    let minutes = idle / 60;
    if idle >= policy.stall_secs {
        return Some((
            "possible_stall",
            format!("No meaningful result, changed artifact or check progress for {minutes} min."),
        ));
    }
    if idle >= policy.quiet_secs {
        return Some((
            "stuck_quiet",
            format!("No meaningful result, changed artifact or check progress for {minutes} min."),
        ));
    }
    None
}
/// What a worker's own local plan looks like around its latest completed compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanHealth {
    /// The engine reported no local plan at all: context telemetry is unavailable, not lost.
    Unavailable,
    /// The last plan survived the latest compaction unchanged, or no completed compaction exists.
    Intact,
    /// The worker reported a different plan after the compaction: an intentional edit.
    Edited,
    /// A plan existed before the latest completed compaction, the worker made progress after it,
    /// and no plan was reported again. Confirmed loss (the worker's own plan, never the Chief's).
    Lost { unfinished: Option<usize> },
    /// Compaction settled but the worker has not shown further progress yet; not called lost.
    Unknown,
}

fn plan_item_statuses(content: &serde_json::Value) -> Vec<Option<String>> {
    let raw = content
        .as_array()
        .or_else(|| content.get("steps").and_then(serde_json::Value::as_array))
        .or_else(|| content.get("entries").and_then(serde_json::Value::as_array))
        .or_else(|| content.get("items").and_then(serde_json::Value::as_array));
    let Some(items) = raw else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if item.is_string() {
                return Some(None);
            }
            let text = item
                .get("title")
                .or_else(|| item.get("text"))
                .or_else(|| item.get("content"))
                .or_else(|| item.get("description"))
                .and_then(serde_json::Value::as_str);
            text.map(|_| {
                item.get("status")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
        })
        .collect()
}

fn unfinished_items(content: &serde_json::Value) -> Option<usize> {
    let statuses = plan_item_statuses(content);
    if statuses.is_empty() {
        return None;
    }
    Some(
        statuses
            .iter()
            .filter(|status| {
                !matches!(
                    status.as_deref().map(str::to_ascii_lowercase).as_deref(),
                    Some("completed" | "done" | "cancelled" | "canceled" | "skipped")
                )
            })
            .count(),
    )
}

/// Whether an event after a compaction shows the worker moved on: a distinct tool result/end, a
/// text end, a run boundary, a plan snapshot, a background job ending, or another meaningful event.
fn progress_event(event: &AgUiEvent) -> bool {
    match event {
        AgUiEvent::ToolCallEnd { .. }
        | AgUiEvent::ToolCallResult { .. }
        | AgUiEvent::TextMessageEnd { .. }
        | AgUiEvent::ActivitySnapshot { .. }
        | AgUiEvent::RunStarted { .. }
        | AgUiEvent::RunFinished { .. }
        | AgUiEvent::RunError { .. } => true,
        AgUiEvent::Custom { name, .. } => !matches!(
            name.as_str(),
            "tool.heartbeat"
                | "background.task.progress"
                | "context.compacting"
                | "context.compacted"
        ),
        _ => false,
    }
}

/// Classify a worker's own plan around its latest completed `context.compacted` checkpoint.
/// Only the worker's own plan snapshots count; the Chief's checklist, an injected context record
/// or a retried tool output is never treated as the worker's plan.
pub(crate) fn classify_worker_plan(events: &[ThreadEvent]) -> PlanHealth {
    let mut plans: Vec<(usize, serde_json::Value)> = Vec::new();
    let mut last_compaction: Option<usize> = None;
    for (index, row) in events.iter().enumerate() {
        match &row.event {
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => {
                // Every plan snapshot is kept: a re-reported identical plan after a compaction
                // proves the plan survived, even though the content matches the older snapshot.
                plans.push((index, content.clone()));
            }
            AgUiEvent::Custom { name, .. } if name == "context.compacted" => {
                last_compaction = Some(index);
            }
            _ => {}
        }
    }
    if plans.is_empty() {
        return PlanHealth::Unavailable;
    }
    let Some(compaction) = last_compaction else {
        return PlanHealth::Intact;
    };
    let before = plans.iter().rev().find(|(index, _)| *index < compaction);
    let after = plans.iter().rev().find(|(index, _)| *index > compaction);
    match (before, after) {
        (Some((_, old)), Some((_, new))) => {
            if old == new {
                PlanHealth::Intact
            } else {
                PlanHealth::Edited
            }
        }
        (None, Some(_)) => PlanHealth::Intact,
        (Some((_, old)), None) => {
            if events
                .iter()
                .skip(compaction + 1)
                .any(|row| progress_event(&row.event))
            {
                PlanHealth::Lost {
                    unfinished: unfinished_items(old),
                }
            } else {
                PlanHealth::Unknown
            }
        }
        (None, None) => PlanHealth::Unknown,
    }
}
