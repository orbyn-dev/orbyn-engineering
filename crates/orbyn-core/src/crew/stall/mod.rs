//! Order 4 Slice E1: bounded stall episodes for goal-attempt channel workers.
//!
//! Pure fingerprint/episode policy lives here; the runtime hook (event observation, bounded timer,
//! existing checkpoint request owner and one safe pause) is in runtime.rs. E1 is goal-attempt only:
//! non-goal workers keep their existing monitoring and E2 owns any wider scope. Nothing here reads
//! or emits raw tool arguments, secrets or answer-key-like content.

use serde_json::Value;

use crate::util::sha256_hex;

#[cfg(test)]
mod tests;

pub(crate) const MAX_STALL_EPISODES_PER_ATTEMPT: usize = 2;
pub(crate) const FAILURE_CHECKPOINT_STREAK: usize = 3;
pub(crate) const FAILURE_PAUSE_STREAK: usize = 8;
pub(crate) const STALL_GRACE_MAX_SECS: i64 = 300;
pub(crate) const MAX_FINGERPRINT_INPUT_BYTES: usize = 8 * 1024;
pub(crate) const EPISODE_REPEATED_FAILURE: &str = "repeated_failure";
pub(crate) const EPISODE_QUIET: &str = "stuck_quiet";
pub(crate) const EPISODE_STALL: &str = "possible_stall";
pub(crate) const CAUSE_REPEATED_FAILURE: &str = "repeated_failure";
pub(crate) const CAUSE_UNACKNOWLEDGED_STALL: &str = "unacknowledged_stall";
pub(crate) const CAUSE_WRITE_OUTCOME_UNKNOWN: &str = "write_outcome_unknown";

/// Outcome classes for a finalized tool call: only explicit success or exit code 0 is ok; only
/// explicit failure or a nonzero exit/error is failed; absent evidence is unknown, never a
/// confirmed failure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ToolOutcomeClass {
    Ok,
    Failed,
    #[default]
    Unknown,
}

impl ToolOutcomeClass {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

/// Classify one tool.outcome custom value. Explicit success is ok; explicit failure/failed/error
/// is failed; anything else is unknown.
pub(crate) fn outcome_from_outcome_value(value: &Value) -> ToolOutcomeClass {
    match value["outcome"].as_str() {
        Some("success") => ToolOutcomeClass::Ok,
        Some("failure" | "failed" | "error") => ToolOutcomeClass::Failed,
        _ => ToolOutcomeClass::Unknown,
    }
}

/// Classify a tool.finished / result exit code: zero is ok, nonzero is failed.
pub(crate) fn outcome_from_exit_code(code: i64) -> ToolOutcomeClass {
    if code == 0 {
        ToolOutcomeClass::Ok
    } else {
        ToolOutcomeClass::Failed
    }
}

/// Classify a ToolCallResult content carrying a JSON exit/error signal. Nonzero exitCode or
/// exit_code, isError true or a non-empty error is failed; exit code zero is ok; anything else is
/// unknown.
pub(crate) fn outcome_from_result_content(content: &str) -> ToolOutcomeClass {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(content) else {
        return ToolOutcomeClass::Unknown;
    };
    for key in ["exitCode", "exit_code"] {
        if let Some(code) = object.get(key).and_then(Value::as_i64) {
            return outcome_from_exit_code(code);
        }
    }
    if object.get("isError").and_then(Value::as_bool) == Some(true) {
        return ToolOutcomeClass::Failed;
    }
    if object
        .get("error")
        .is_some_and(|error| error.as_str().is_some_and(|text| !text.trim().is_empty()))
    {
        return ToolOutcomeClass::Failed;
    }
    ToolOutcomeClass::Unknown
}

/// Combine the explicit outcome signals for one call, strongest evidence first: tool.outcome, then
/// exit code, then result content. Absent evidence stays unknown.
pub(crate) fn classify_tool_outcome(
    explicit: Option<ToolOutcomeClass>,
    exit: Option<i64>,
    result_content: Option<&str>,
) -> ToolOutcomeClass {
    if let Some(class) = explicit {
        return class;
    }
    if let Some(code) = exit {
        return outcome_from_exit_code(code);
    }
    result_content
        .map(outcome_from_result_content)
        .unwrap_or(ToolOutcomeClass::Unknown)
}

fn canonical_value(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let members: Vec<String> = keys
                .iter()
                .map(|key| {
                    let encoded = serde_json::to_string(key).unwrap_or_default();
                    format!("{encoded}:{}", canonical_value(&object[*key]))
                })
                .collect();
            format!("{{{}}}", members.join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical_value).collect();
            format!("[{}]", items.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Normalize arguments for hashing only: canonical JSON (sorted keys, no insignificant
/// whitespace) or whitespace-collapsed text, then bounded to 8 KiB. The raw value is never stored
/// in ProgressScan, notices, rows, events, tracing or pause text.
pub(crate) fn normalized_input(raw: &str) -> String {
    let normalized = match serde_json::from_str::<Value>(raw) {
        Ok(value) => canonical_value(&value),
        Err(_) => raw.split_whitespace().collect::<Vec<_>>().join(" "),
    };
    clip_bytes(&normalized, MAX_FINGERPRINT_INPUT_BYTES)
}

fn clip_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Bounded, sanitized tool name: over 80 chars becomes tool_hash:<16 hex>. The raw name is never
/// included in a fingerprint input beyond this bound.
pub(crate) fn bounded_tool_name(name: &str) -> String {
    if name.chars().count() <= 80 {
        return name.to_owned();
    }
    let prefix = &sha256_hex(name.as_bytes())[..16];
    format!("tool_hash:{prefix}")
}

/// Stall fingerprint: sha256_hex("stall:v1\n" + bounded tool name + "\n" + normalized input + "\n"
/// + outcome class). Inputs stay bounded and the raw arguments never leave this function.
pub(crate) fn stall_fingerprint(name: &str, raw_args: &str, outcome: ToolOutcomeClass) -> String {
    let tool = bounded_tool_name(name);
    let input = normalized_input(raw_args);
    let payload = format!("stall:v1\n{tool}\n{input}\n{}", outcome.as_str());
    sha256_hex(payload.as_bytes())
}

/// Durable failure-episode key: sha256(task/attempt id + fingerprint + progress generation). The
/// existing crew_checkpoint_requests UNIQUE(task_id, episode_key) then gives one request per
/// episode.
pub(crate) fn failure_episode_key(attempt_id: &str, fingerprint: &str, generation: u64) -> String {
    let payload = format!("stall-episode:v1\n{attempt_id}\n{fingerprint}\n{generation}");
    sha256_hex(payload.as_bytes())
}

/// Quiet/stall episode key for automatic requests: sha256("stall-quiet:v1\n" + attempt id + "\n" +
/// progress generation). A new progress generation always names a new quiet episode.
pub(crate) fn quiet_episode_key(attempt_id: &str, progress_generation: u64) -> String {
    let payload = format!("stall-quiet:v1\n{attempt_id}\n{progress_generation}");
    format!("stall:{}", &sha256_hex(payload.as_bytes())[..32])
}

/// Inputs to the pure bounded-intervention decision. now is passed explicitly so tests are
/// deterministic; the runtime passes wall time or a timer deadline.
#[derive(Clone, Debug)]
pub(crate) struct StallInput {
    pub attempt_id: String,
    pub now: i64,
    pub quiet_secs: i64,
    pub stall_secs: i64,
    pub running_jobs: usize,
    pub open_tool_calls: usize,
    pub polling_wait: bool,
    pub has_approval_or_wait: bool,
    pub ci_delivery: bool,
    pub queued_or_acquiring: bool,
    pub last_progress: Option<i64>,
    pub progress_generation: u64,
    pub failure_streak: usize,
    pub last_outcome: ToolOutcomeClass,
    pub failure_episode_key: Option<String>,
    pub failure_tool: Option<String>,
    pub write_outcome_unknown: bool,
    pub episodes_used: usize,
    pub current_key: Option<String>,
    pub current_requested_at: Option<i64>,
    pub current_acked: bool,
    pub current_pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StallDecision {
    None,
    Checkpoint {
        episode_key: String,
        kind: &'static str,
        tool: Option<String>,
        count: usize,
    },
    Pause {
        cause: &'static str,
        episode_key: String,
        kind: &'static str,
        tool: Option<String>,
        count: usize,
    },
}

/// Decide the next bounded action for one goal attempt. Exempt waits return None. Repeated
/// deterministic failure at streak 3 asks once (or pauses when a third unresolved episode is
/// reached); the same unresolved failure pauses at streak 8 or after bounded grace. An
/// unacknowledged quiet/stall episode asks once at quiet_secs and pauses at stall_secs or after
/// bounded grace. An unknown write outcome turns a checkpoint/pause into the closed
/// write_outcome_unknown cause; nothing here retries, replays or starts work.
pub(crate) fn decide(input: &StallInput) -> StallDecision {
    if input.queued_or_acquiring
        || input.has_approval_or_wait
        || input.ci_delivery
        || input.running_jobs > 0
        || input.open_tool_calls > 0
        || input.polling_wait
    {
        return StallDecision::None;
    }
    let quiet_secs = input.quiet_secs.max(1);
    let stall_secs = input.stall_secs.max(quiet_secs);
    let grace = quiet_secs.min(STALL_GRACE_MAX_SECS);
    let failure_incident = input.last_outcome == ToolOutcomeClass::Failed
        && input.failure_streak >= FAILURE_CHECKPOINT_STREAK;
    if failure_incident {
        let Some(episode_key) = input.failure_episode_key.clone() else {
            return StallDecision::None;
        };
        let tool = input.failure_tool.clone();
        let count = input.failure_streak;
        let base_cause = if input.write_outcome_unknown {
            CAUSE_WRITE_OUTCOME_UNKNOWN
        } else {
            CAUSE_REPEATED_FAILURE
        };
        if input.current_key.as_deref() == Some(episode_key.as_str()) {
            if input.current_acked {
                return StallDecision::None;
            }
            if input.current_pending || input.current_requested_at.is_some() {
                let over_grace = input
                    .current_requested_at
                    .is_some_and(|at| input.now.saturating_sub(at) >= grace);
                if input.failure_streak >= FAILURE_PAUSE_STREAK || over_grace {
                    return StallDecision::Pause {
                        cause: base_cause,
                        episode_key,
                        kind: EPISODE_REPEATED_FAILURE,
                        tool,
                        count,
                    };
                }
                return StallDecision::None;
            }
        }
        if input.episodes_used >= MAX_STALL_EPISODES_PER_ATTEMPT || input.write_outcome_unknown {
            return StallDecision::Pause {
                cause: base_cause,
                episode_key,
                kind: EPISODE_REPEATED_FAILURE,
                tool,
                count,
            };
        }
        return StallDecision::Checkpoint {
            episode_key,
            kind: EPISODE_REPEATED_FAILURE,
            tool,
            count,
        };
    }
    let Some(last_progress) = input.last_progress else {
        return StallDecision::None;
    };
    let idle = input.now.saturating_sub(last_progress).max(0);
    if idle < quiet_secs {
        return StallDecision::None;
    }
    let kind = if idle >= stall_secs {
        EPISODE_STALL
    } else {
        EPISODE_QUIET
    };
    let episode_key = quiet_episode_key(&input.attempt_id, input.progress_generation);
    let base_cause = if input.write_outcome_unknown {
        CAUSE_WRITE_OUTCOME_UNKNOWN
    } else {
        CAUSE_UNACKNOWLEDGED_STALL
    };
    if input.current_key.as_deref() == Some(episode_key.as_str()) {
        if input.current_acked {
            return StallDecision::None;
        }
        if input.current_pending || input.current_requested_at.is_some() {
            let over_grace = input
                .current_requested_at
                .is_some_and(|at| input.now.saturating_sub(at) >= grace);
            if idle >= stall_secs || over_grace {
                return StallDecision::Pause {
                    cause: base_cause,
                    episode_key,
                    kind,
                    tool: None,
                    count: 1,
                };
            }
            return StallDecision::None;
        }
    }
    if input.episodes_used >= MAX_STALL_EPISODES_PER_ATTEMPT || input.write_outcome_unknown {
        return StallDecision::Pause {
            cause: base_cause,
            episode_key,
            kind,
            tool: None,
            count: 1,
        };
    }
    StallDecision::Checkpoint {
        episode_key,
        kind,
        tool: None,
        count: 1,
    }
}

/// Closed status labels for one stall pause.
pub(crate) fn pause_label(cause: &str) -> &'static str {
    match cause {
        CAUSE_REPEATED_FAILURE => "Stopped · repeated failure",
        CAUSE_UNACKNOWLEDGED_STALL => "Stopped · unacknowledged stall",
        CAUSE_WRITE_OUTCOME_UNKNOWN => "Stopped · write outcome unknown",
        _ => "Stopped · stalled",
    }
}

/// Closed, bounded pause summary: closed cause, tool name/count, episode key and next-person
/// action. Never includes raw arguments, prompts, secrets or provider text.
pub(crate) fn pause_summary(
    cause: &str,
    kind: &str,
    tool: Option<&str>,
    count: usize,
    episode_key: &str,
) -> String {
    let tool = tool
        .map(bounded_tool_name)
        .unwrap_or_else(|| "none".to_owned());
    let next = if cause == CAUSE_WRITE_OUTCOME_UNKNOWN {
        "reconcile prior effects before resuming; no automatic retry or replay."
    } else {
        "no automatic retry; resume after review."
    };
    let key = &episode_key[..episode_key.len().min(64)];
    format!("stall pause: {cause}; kind={kind}; tool={tool}; count={count}; episode={key}; {next}")
}

/// Work that is queued, acquiring a run slot or waiting on a write lease is exempt from stall
/// intervention: it is not yet a running attempt, and rollback/lease contention is owned by the
/// drain scheduler. Acquiring task states are included because the bot can hold an active entry
/// before execution starts.
pub(crate) fn is_queued_or_acquiring(attempt_state: &str, task_state: Option<&str>) -> bool {
    attempt_state != "running"
        || task_state.is_some_and(|state| {
            matches!(
                state,
                "queued" | "acquiring" | "claimed" | "pending" | "starting"
            )
        })
}

/// Whether one saved worker checkpoint is uncertain-write evidence for the current attempt/run.
/// Only a checkpoint on this worker thread with replay safety other than BeforeAccept counts, and
/// it must belong to the active run when there is one, otherwise be created at or after the
/// attempt started. Older rows from a previous run/attempt are stale and do not pause a clean
/// attempt; the durable replay row itself is never deleted or replayed here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn unknown_write_evidence(
    thread_matches: bool,
    replay_safety_before_accept: bool,
    checkpoint_run_id: &str,
    checkpoint_created_at: Option<i64>,
    active_run_id: Option<&str>,
    attempt_started_at: Option<i64>,
) -> bool {
    if !thread_matches || replay_safety_before_accept || checkpoint_run_id.is_empty() {
        return false;
    }
    match active_run_id {
        Some(run) => checkpoint_run_id == run,
        None => match (checkpoint_created_at, attempt_started_at) {
            (Some(created), Some(started)) => created >= started,
            _ => false,
        },
    }
}

pub(crate) mod runtime;
mod target;

pub(crate) use runtime::StallAttemptState;
pub(crate) use target::{clear_parent, clear_task, note_event};
