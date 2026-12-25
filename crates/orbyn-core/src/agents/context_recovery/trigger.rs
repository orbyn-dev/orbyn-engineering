//! Order 3 Slice 3 pure policy: capacity/reserve/occupancy, the bounded host trigger, the
//! context-rejection classifier, retry-once decision and fallback route order.
//!
//! Nothing here triggers a run or writes storage: callers (`conversation/runs/recovery_trigger.rs`)
//! record the closed `context.recovery` codes and reuse the existing `/compact` admission path.
//!
//! Long threads are read from the run's own event window or from filtered, paged thread tail
//! queries (`Store::run_events_after`, `Store::custom_events_after`,
//! `Store::latest_custom_event_row`), never from a fixed first-5,000-events prefix.

use orbyn_contracts::{AgUiEvent, ModelInfo, ThreadEvent, ThreadUsage};

use crate::store::Store;

use super::reconcile::try_store_records;
use super::record::RecoveryCode;
use super::route::{CompactionOwner, CompactionRoute};

/// The explicit finite reserve for host-triggered compaction: `min(20% of capacity, 16,384
/// tokens)`. Owner: `orbyn-core` Order 3 Slice 3 (lead decision Q2; no percentage stages).
pub const HOST_TRIGGER_RESERVE_PERCENT: u64 = 20;
pub const HOST_TRIGGER_RESERVE_CAP_TOKENS: u64 = 16_384;

/// Effective capacity: the model declaration first, then the provider-reported usage window.
/// Never inferred from another model or from a covered-token estimate.
pub fn effective_capacity(model_window: Option<u64>, usage_window: Option<u64>) -> Option<u64> {
    model_window
        .filter(|value| *value > 0)
        .or(usage_window.filter(|value| *value > 0))
}

/// Resolve a thread's model window from the catalog. A named model must match an entry: when
/// `thread.model` names a model the catalog does not list, capacity is unknown rather than
/// borrowed from another model. Only a thread with no named model uses the catalog default (or
/// the first entry when no default is marked).
pub fn pick_model_window(models: &[ModelInfo], wanted: Option<&str>) -> Option<u64> {
    let model = match wanted {
        Some(id) => models
            .iter()
            .find(|model| model.id == id || model.label == id)?,
        None => models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| models.first())?,
    };
    model.context_window.filter(|value| *value > 0)
}

/// Reserve for one capacity: min(20% of capacity, 16,384 tokens).
pub fn reserve_for(capacity: u64) -> u64 {
    (capacity.saturating_mul(HOST_TRIGGER_RESERVE_PERCENT) / 100)
        .min(HOST_TRIGGER_RESERVE_CAP_TOKENS)
}

/// Trigger threshold = effective capacity - reserve.
pub fn threshold_for(capacity: u64) -> u64 {
    capacity.saturating_sub(reserve_for(capacity))
}

/// Fallback route preference: native -> host -> unsupported. Authorized policies still pick
/// among their ordered targets; this is the capability order when a reduced target is refused.
pub fn fallback_order_rank(route: &CompactionRoute) -> u8 {
    match route.owner {
        CompactionOwner::NativeAuto => 0,
        CompactionOwner::HostTriggered => 1,
        CompactionOwner::Unsupported => 2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostTriggerInputs {
    pub capacity: Option<u64>,
    pub occupancy: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostTriggerDecision {
    Trigger,
    Disabled,
    WrongOwner,
    ChannelBot,
    CapacityUnknown,
    OccupancyUnknown,
    ThresholdNotMet,
    AttemptSpent,
}

impl HostTriggerDecision {
    /// Closed reason code; `Trigger` has no refusal code.
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::Trigger => None,
            Self::Disabled => Some("disabled"),
            Self::WrongOwner => Some("wrong_owner"),
            Self::ChannelBot => Some("channel_bot"),
            Self::CapacityUnknown => Some("capacity_unknown"),
            Self::OccupancyUnknown => Some("occupancy_unknown"),
            Self::ThresholdNotMet => Some("threshold_not_met"),
            Self::AttemptSpent => Some("attempt_spent"),
        }
    }
}

/// Decide whether the boundary may host-trigger one compaction. Default OFF; only HostTriggered
/// routes that can compact manually; channel bots pause instead of host-triggering (Q4); unknown
/// capacity or occupancy never triggers; one automatic attempt per generation.
pub fn decide_host_trigger(
    route: &CompactionRoute,
    enabled: bool,
    channel_bot: bool,
    inputs: HostTriggerInputs,
    attempt_spent: bool,
) -> HostTriggerDecision {
    if route.owner != CompactionOwner::HostTriggered || !route.manual {
        return HostTriggerDecision::WrongOwner;
    }
    if !enabled {
        return HostTriggerDecision::Disabled;
    }
    if channel_bot {
        return HostTriggerDecision::ChannelBot;
    }
    if attempt_spent {
        return HostTriggerDecision::AttemptSpent;
    }
    let Some(capacity) = inputs.capacity else {
        return HostTriggerDecision::CapacityUnknown;
    };
    let Some(occupancy) = inputs.occupancy else {
        return HostTriggerDecision::OccupancyUnknown;
    };
    if occupancy < threshold_for(capacity) {
        return HostTriggerDecision::ThresholdNotMet;
    }
    HostTriggerDecision::Trigger
}

/// The latest occupancy reported by existing events. `context.compacted.afterTokens` wins when
/// it is newer than the newest `usage` event; a compaction with no `afterTokens` makes occupancy
/// stale/unknown until a newer usage arrives. `coveredTokens` is never read. Falls back to the
/// stored thread usage only when events carry no usage/compaction evidence.
pub fn read_occupancy(events: &[ThreadEvent], stored: Option<&ThreadUsage>) -> Option<u64> {
    let mut compacted: Option<(i64, Option<u64>)> = None;
    let mut usage: Option<(i64, Option<u64>)> = None;
    for row in events {
        match &row.event {
            AgUiEvent::Custom { name, value } if name == "context.compacted" => {
                compacted = Some((
                    row.seq,
                    value.get("afterTokens").and_then(serde_json::Value::as_u64),
                ));
            }
            AgUiEvent::Custom { name, value } if name == "usage" => {
                usage = Some((
                    row.seq,
                    value
                        .get("total_tokens")
                        .and_then(serde_json::Value::as_u64),
                ));
            }
            _ => {}
        }
    }
    occupancy_from_latest(compacted, usage, stored)
}

/// Pure occupancy from the latest `context.compacted` and `usage` readings, each as
/// `(seq, value)`; absent means no such event.
pub fn occupancy_from_latest(
    compacted: Option<(i64, Option<u64>)>,
    usage: Option<(i64, Option<u64>)>,
    stored: Option<&ThreadUsage>,
) -> Option<u64> {
    match (compacted, usage) {
        (Some((compacted_seq, after)), Some((usage_seq, total))) => {
            if compacted_seq > usage_seq {
                after
            } else {
                total
            }
        }
        (Some((_, after)), None) => after,
        (None, Some((_, total))) => total,
        (None, None) => stored.and_then(|usage| usage.total_tokens),
    }
}

/// Occupancy read from the newest usage/compaction rows of the whole thread, with no fixed
/// prefix bound. The descending primary-key lookups stop at the first match.
pub(crate) fn read_occupancy_from_store(
    store: &Store,
    thread_id: &str,
    stored: Option<&ThreadUsage>,
) -> Option<u64> {
    let compacted = store
        .latest_custom_event_row(thread_id, "context.compacted")
        .ok()
        .flatten()
        .and_then(|row| match &row.event {
            AgUiEvent::Custom { value, .. } => Some((
                row.seq,
                value.get("afterTokens").and_then(serde_json::Value::as_u64),
            )),
            _ => None,
        });
    let usage = store
        .latest_custom_event_row(thread_id, "usage")
        .ok()
        .flatten()
        .and_then(|row| match &row.event {
            AgUiEvent::Custom { value, .. } => Some((
                row.seq,
                value
                    .get("total_tokens")
                    .and_then(serde_json::Value::as_u64),
            )),
            _ => None,
        });
    occupancy_from_latest(compacted, usage, stored)
}

/// Closed context-rejection reasons. Unknown error text never classifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextRejection {
    ContextLengthExceeded,
    MaximumContextLength,
    PromptTooLong,
    ContextWindowExceeded,
}

impl ContextRejection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ContextLengthExceeded => "context_length_exceeded",
            Self::MaximumContextLength => "maximum_context_length",
            Self::PromptTooLong => "prompt_too_long",
            Self::ContextWindowExceeded => "context_window_exceeded",
        }
    }
}

/// Classify only provider context-length rejections. Auth, quota and rate-limit text stays
/// unclassified so their existing holds/fallback behavior is unchanged.
pub fn classify_context_rejection(message: &str, code: Option<&str>) -> Option<ContextRejection> {
    let text = message.to_ascii_lowercase();
    let code = code.unwrap_or_default().to_ascii_lowercase();
    if code.contains("context_length") {
        return Some(ContextRejection::ContextLengthExceeded);
    }
    if text.contains("maximum context length") || text.contains("max context length") {
        return Some(ContextRejection::MaximumContextLength);
    }
    if text.contains("prompt is too long") || text.contains("prompt too long") {
        return Some(ContextRejection::PromptTooLong);
    }
    if text.contains("context window")
        && (text.contains("exceed") || text.contains("too small") || text.contains("full"))
    {
        return Some(ContextRejection::ContextWindowExceeded);
    }
    if text.contains("context length") && (text.contains("exceed") || text.contains("too long")) {
        return Some(ContextRejection::ContextLengthExceeded);
    }
    None
}

/// The retry-once decision. A retry needs a proven safe replay, no action, one successful
/// reduction and no earlier retry. Any second rejection is exhausted; acted/unknown never retries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryDecision {
    Retry,
    Exhausted,
    Unsafe,
    NoReduction,
}

pub fn decide_retry(
    replay_safe: bool,
    turn_acted: bool,
    reduction_succeeded: bool,
    retry_used: bool,
) -> RetryDecision {
    if retry_used {
        return RetryDecision::Exhausted;
    }
    if !replay_safe || turn_acted {
        return RetryDecision::Unsafe;
    }
    if reduction_succeeded {
        RetryDecision::Retry
    } else {
        RetryDecision::NoReduction
    }
}

/// Whether one event is an action (a tool call or assistant text), which forbids retry. User
/// prompt/steer text is also stored as `TextMessageContent` with a `<run>:...:prompt` message
/// id; that is input, not an action, so it never counts.
pub fn event_acted(event: &AgUiEvent) -> bool {
    match event {
        AgUiEvent::ToolCallStart { .. }
        | AgUiEvent::ToolCallEnd { .. }
        | AgUiEvent::ToolCallResult { .. } => true,
        AgUiEvent::TextMessageContent { message_id, .. } => !message_id.ends_with(":prompt"),
        _ => false,
    }
}

/// Whether one event is a native compaction terminal.
pub fn event_native_reduction(event: &AgUiEvent) -> bool {
    matches!(event, AgUiEvent::Custom { name, .. } if name == "context.compacted")
}

/// Whether this run acted before failing (a tool call or assistant text), which forbids retry.
pub fn run_turn_acted(events: &[ThreadEvent], run_id: &str) -> bool {
    events
        .iter()
        .any(|row| row.run_id.as_deref() == Some(run_id) && event_acted(&row.event))
}

/// Whether a native compaction was observed inside this run.
pub fn run_had_native_reduction(events: &[ThreadEvent], run_id: &str) -> bool {
    events
        .iter()
        .any(|row| row.run_id.as_deref() == Some(run_id) && event_native_reduction(&row.event))
}

/// The two run-window facts a rejection decision needs, read by paging that run's own events
/// (`Store::run_events_after`). It never depends on the first 5,000 thread events, and it scans
/// the run's window to the end so a trailing RunError code is not lost once both facts are known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunRecoveryFacts {
    pub acted: bool,
    pub native_reduction: bool,
    /// The run's own RunError code, when it wrote one (the classifier uses it alongside the
    /// error text).
    pub error_code: Option<String>,
}

impl RunRecoveryFacts {
    fn observe(&mut self, event: &AgUiEvent) {
        self.acted |= event_acted(event);
        self.native_reduction |= event_native_reduction(event);
        if let AgUiEvent::RunError { code, .. } = event {
            self.error_code = code.clone();
        }
    }
}

/// Read the current run's acted / native-reduction facts from its own paged event window.
pub(crate) fn run_recovery_facts(store: &Store, thread_id: &str, run_id: &str) -> RunRecoveryFacts {
    const PAGE: u32 = 1_000;
    let mut facts = RunRecoveryFacts::default();
    let mut after = 0;
    loop {
        let page = match store.run_events_after(thread_id, run_id, after, PAGE) {
            Ok(page) => page,
            Err(error) => {
                tracing::warn!(
                    %error,
                    thread = %thread_id,
                    run = %run_id,
                    "could not read the run's event window; failing closed as acted"
                );
                facts.acted = true;
                return facts;
            }
        };
        let Some(last) = page.last().map(|row| row.seq) else {
            return facts;
        };
        for row in &page {
            facts.observe(&row.event);
        }
        after = last;
        // Scan to the run's end: its RunError row (the classifier's code evidence) sits last, so
        // stopping early once acted/native-reduction are known could lose it on a long run.
        if (page.len() as u32) < PAGE {
            return facts;
        }
    }
}

/// Whether this generation already used any automatic host trigger (requested or failed).
pub fn host_attempt_spent(store: &Store, thread_id: &str, generation: &str) -> bool {
    generation_has_code(store, thread_id, generation, |code| {
        matches!(
            code,
            RecoveryCode::HostCompactionRequested
                | RecoveryCode::HostCompactionCompleted
                | RecoveryCode::HostCompactionFailed
        )
    })
}

/// Whether this generation already used its one retry.
pub fn retry_used(store: &Store, thread_id: &str, generation: &str) -> bool {
    generation_has_code(store, thread_id, generation, |code| {
        code == RecoveryCode::RetryAllowed
    })
}

fn generation_has_code(
    store: &Store,
    thread_id: &str,
    generation: &str,
    predicate: impl Fn(RecoveryCode) -> bool,
) -> bool {
    // Recovery records are sparse custom events, read filtered and paged so an attempt or retry
    // beyond the first 5,000 thread events still counts in its generation. On store read error,
    // fail closed (treat as spent) so recovery never retries blindly.
    match try_store_records(store, thread_id) {
        Ok(records) => records
            .into_iter()
            .any(|record| record.generation == generation && predicate(record.code)),
        Err(error) => {
            tracing::warn!(
                %error,
                thread = %thread_id,
                generation,
                "could not read recovery records; failing closed"
            );
            true
        }
    }
}

/// In-memory record of one host-triggered compact run. The durable attempt marker is the
/// `host_compaction_requested` event; this map only carries the run id and any retry prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostTriggerRun {
    pub thread_id: String,
    pub generation: String,
}

/// A rejected run waiting for its one reduction before the single retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingRetry {
    pub generation: String,
    pub prompt: String,
}

/// A persisted channel-bot child thread (Crew @<bot> subagent). Run-end recovery must never
/// host-trigger, auto-continue or retry these outside channel tracking (Q4); the channel
/// runner's own failed-run checkpoint/pause path owns them.
pub fn is_channel_bot_child(thread: &orbyn_contracts::Thread) -> bool {
    thread
        .lifecycle
        .as_ref()
        .is_some_and(|lifecycle| lifecycle.relation.as_deref() == Some("subagent"))
        && thread.title.to_ascii_lowercase().starts_with("crew @")
}
