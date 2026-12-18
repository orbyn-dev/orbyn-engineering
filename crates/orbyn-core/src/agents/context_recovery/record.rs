//! Core-only `context.recovery` observations for compaction routes (Order 3 Slice 1).
//!
//! Records are service-attested: the pump drops provider copies, values carry closed snake_case
//! codes and redacted IDs/timestamps only (no prompts, summaries, payloads or free text). They are
//! written through the existing run-event path while a run is active, or the thread-event path for
//! an admission refusal or a stale observation. No new store table is created.

use orbyn_contracts::{AgUiEvent, Thread};
use serde_json::{Value, json};

use crate::error::Result;
use crate::store::Store;
use crate::util::{now, sha256_hex};

use super::route::{CompactionOwner, CompactionRoute};
use super::{UNSUPPORTED_COMPACT_MESSAGE, UNSUPPORTED_KIRO_COMPACT_MESSAGE};

pub const EVENT: &str = "context.recovery";
pub const SCHEMA: u32 = 1;

/// Closed event codes. Unknown wire text fails parsing; later slices add their own codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryCode {
    OwnerSelected,
    NativeCompacted,
    NativeCompactionFailed,
    HostCompactionFailed,
    ManualCompactionRecorded,
    ManualCompactionFailed,
    UnsupportedRoute,
    StaleGeneration,
    NativeReconciled,
    CheckpointSaved,
    CheckpointUnavailable,
    RestartInterrupted,
    RestartReconciled,
    ReplayUnsafe,
    WriteOutcomeUnknown,
    GrantRevoked,
    PrivateHistoryNotRestored,
    RequiredSourceUnavailable,
    Stopped,
}

impl RecoveryCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OwnerSelected => "owner_selected",
            Self::NativeCompacted => "native_compacted",
            Self::NativeCompactionFailed => "native_compaction_failed",
            Self::HostCompactionFailed => "host_compaction_failed",
            Self::ManualCompactionRecorded => "manual_compaction_recorded",
            Self::ManualCompactionFailed => "manual_compaction_failed",
            Self::UnsupportedRoute => "unsupported_route",
            Self::StaleGeneration => "stale_generation",
            Self::NativeReconciled => "native_reconciled",
            Self::CheckpointSaved => "checkpoint_saved",
            Self::CheckpointUnavailable => "checkpoint_unavailable",
            Self::RestartInterrupted => "restart_interrupted",
            Self::RestartReconciled => "restart_reconciled",
            Self::ReplayUnsafe => "replay_unsafe",
            Self::WriteOutcomeUnknown => "write_outcome_unknown",
            Self::GrantRevoked => "grant_revoked",
            Self::PrivateHistoryNotRestored => "private_history_not_restored",
            Self::RequiredSourceUnavailable => "required_source_unavailable",
            Self::Stopped => "stopped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "owner_selected" => Some(Self::OwnerSelected),
            "native_compacted" => Some(Self::NativeCompacted),
            "native_compaction_failed" => Some(Self::NativeCompactionFailed),
            "host_compaction_failed" => Some(Self::HostCompactionFailed),
            "manual_compaction_recorded" => Some(Self::ManualCompactionRecorded),
            "manual_compaction_failed" => Some(Self::ManualCompactionFailed),
            "unsupported_route" => Some(Self::UnsupportedRoute),
            "stale_generation" => Some(Self::StaleGeneration),
            "native_reconciled" => Some(Self::NativeReconciled),
            "checkpoint_saved" => Some(Self::CheckpointSaved),
            "checkpoint_unavailable" => Some(Self::CheckpointUnavailable),
            "restart_interrupted" => Some(Self::RestartInterrupted),
            "restart_reconciled" => Some(Self::RestartReconciled),
            "replay_unsafe" => Some(Self::ReplayUnsafe),
            "write_outcome_unknown" => Some(Self::WriteOutcomeUnknown),
            "grant_revoked" => Some(Self::GrantRevoked),
            "private_history_not_restored" => Some(Self::PrivateHistoryNotRestored),
            "required_source_unavailable" => Some(Self::RequiredSourceUnavailable),
            "stopped" => Some(Self::Stopped),
            _ => None,
        }
    }
}

/// Who the record attributes the observation to: the route owner or an explicit manual request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerLabel {
    Native,
    Host,
    Manual,
    Unsupported,
}

impl OwnerLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Host => "host",
            Self::Manual => "manual",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "native" => Some(Self::Native),
            "host" => Some(Self::Host),
            "manual" => Some(Self::Manual),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }
}

pub(crate) fn owner_label_for(code: RecoveryCode, route: &CompactionRoute) -> OwnerLabel {
    match code {
        RecoveryCode::ManualCompactionRecorded | RecoveryCode::ManualCompactionFailed => {
            OwnerLabel::Manual
        }
        RecoveryCode::UnsupportedRoute => OwnerLabel::Unsupported,
        _ => match route.owner {
            CompactionOwner::NativeAuto => OwnerLabel::Native,
            CompactionOwner::HostTriggered => OwnerLabel::Host,
            CompactionOwner::Unsupported => OwnerLabel::Unsupported,
        },
    }
}

/// One record being built. `run` is absent for thread-level refusals and stale observations.
pub struct Observation<'a> {
    pub thread: &'a str,
    pub run: Option<&'a str>,
    pub generation: &'a str,
    pub episode: Option<&'a str>,
    pub route: &'a CompactionRoute,
    pub owner: OwnerLabel,
    pub code: RecoveryCode,
    pub compaction: u8,
}

/// A parsed record. Unknown codes, owners, route owners or out-of-range attempts fail parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryRecord {
    pub thread: String,
    pub run: Option<String>,
    pub generation: String,
    pub episode: Option<String>,
    pub route_owner: CompactionOwner,
    pub route_version: String,
    pub owner: OwnerLabel,
    pub code: RecoveryCode,
    pub after_compaction: bool,
    pub compaction: u8,
    pub retry: u8,
    pub at: String,
    pub checkpoint_id: Option<String>,
    pub required_restored: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalOutcome {
    Recorded(Option<String>),
    Duplicate,
    Stale,
}

fn version_field(route: &CompactionRoute) -> String {
    route.version.chars().take(80).collect()
}

pub fn payload(observation: &Observation<'_>) -> Value {
    json!({
        "schema": SCHEMA,
        "thread": observation.thread,
        "run": observation.run,
        "generation": observation.generation,
        "episode": observation.episode,
        "routeOwner": observation.route.owner.as_str(),
        "routeVersion": version_field(observation.route),
        "owner": observation.owner.as_str(),
        "code": observation.code.as_str(),
        "afterCompaction": matches!(
            observation.code,
            RecoveryCode::NativeCompacted
                | RecoveryCode::NativeReconciled
                | RecoveryCode::RequiredSourceUnavailable
        ),
        "attempt": {"compaction": observation.compaction, "retry": 0},
        "at": now(),
    })
}

/// Parse one record strictly. Unknown codes or closed values return `None`.
pub fn parse_record(value: &Value) -> Option<RecoveryRecord> {
    let object = value.as_object()?;
    if object.get("schema").and_then(Value::as_u64) != Some(u64::from(SCHEMA)) {
        return None;
    }
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
    let code = RecoveryCode::parse(&text("code")?)?;
    let route_owner = CompactionOwner::parse(&text("routeOwner")?)?;
    let owner = OwnerLabel::parse(&text("owner")?)?;
    let thread = text("thread")?;
    let generation = text("generation")?;
    if thread.is_empty() || generation.is_empty() {
        return None;
    }
    let run = match object.get("run") {
        None | Some(Value::Null) => None,
        Some(Value::String(run)) if !run.is_empty() => Some(run.clone()),
        Some(_) => return None,
    };
    let episode = match object.get("episode") {
        None | Some(Value::Null) => None,
        Some(Value::String(episode))
            if episode.starts_with("compaction:") && episode.len() > "compaction:".len() =>
        {
            Some(episode.clone())
        }
        Some(_) => return None,
    };
    let after_compaction = object.get("afterCompaction").and_then(Value::as_bool)?;
    let attempt = object.get("attempt")?.as_object()?;
    let compaction = attempt.get("compaction").and_then(Value::as_u64)?;
    let retry = attempt.get("retry").and_then(Value::as_u64)?;
    if compaction > 1 || retry > 0 {
        return None;
    }
    let route_version = text("routeVersion")?;
    if route_version.is_empty() || route_version.chars().count() > 80 {
        return None;
    }
    let at = text("at")?;
    if at.is_empty() {
        return None;
    }
    let checkpoint_id = match object.get("checkpointId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if valid_checkpoint_id(id) => Some(id.clone()),
        Some(_) => return None,
    };
    let required_restored = match object.get("requiredRestored") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 12 => items
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|name| required_name(name))
                    .map(str::to_owned)
            })
            .collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };
    Some(RecoveryRecord {
        thread,
        run,
        generation,
        episode,
        route_owner,
        route_version,
        owner,
        code,
        after_compaction,
        compaction: compaction as u8,
        retry: retry as u8,
        at,
        checkpoint_id,
        required_restored,
    })
}

fn valid_checkpoint_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
}

fn required_name(name: &str) -> bool {
    matches!(
        name,
        "instructions" | "brief" | "orbyn_context" | "worker_plan" | "recorded_context"
    )
}

/// Remembers the previous terminal observation to collapse duplicate native events for one
/// episode. A new `context.compacting` opens the next episode; without one, the same provider
/// compaction id or an identical terminal payload is treated as a duplicate. Memory only.
#[derive(Default)]
pub struct RecoveryTracker {
    last: Option<SeenEpisode>,
}

struct SeenEpisode {
    provider_id: Option<String>,
    signature: String,
}

impl RecoveryTracker {
    pub fn on_compacting(&mut self) {
        self.last = None;
    }

    /// Returns true when this terminal event duplicates the current episode.
    pub fn terminal(&mut self, provider_id: Option<&str>, value: &Value) -> bool {
        let provider_id = provider_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let signature = sha256_hex(serde_json::to_string(value).unwrap_or_default().as_bytes());
        if let Some(seen) = &self.last {
            let duplicate = match (seen.provider_id.as_deref(), provider_id.as_deref()) {
                (Some(seen), Some(now)) => seen == now,
                (None, None) => seen.signature == signature,
                _ => false,
            };
            if duplicate {
                return true;
            }
        }
        self.last = Some(SeenEpisode {
            provider_id,
            signature,
        });
        false
    }
}

/// Map a failed provider or synthetic compaction terminal to its closed code. An unsupported-route
/// refusal (generic ACP or Kiro's old-version text) wins; an explicit manual request is
/// `manual_compaction_failed`; otherwise the route's declared owner decides.
pub fn failure_code(route: &CompactionRoute, value: &Value, manual_request: bool) -> RecoveryCode {
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if message == UNSUPPORTED_COMPACT_MESSAGE || message == UNSUPPORTED_KIRO_COMPACT_MESSAGE {
        return RecoveryCode::UnsupportedRoute;
    }
    let manual = value
        .get("trigger")
        .and_then(Value::as_str)
        .map_or(manual_request, |trigger| trigger == "manual");
    if manual {
        RecoveryCode::ManualCompactionFailed
    } else if route.owner == CompactionOwner::HostTriggered {
        RecoveryCode::HostCompactionFailed
    } else {
        RecoveryCode::NativeCompactionFailed
    }
}

/// Escape a generation component so `:` and `%` cannot make two engines or sessions alias.
fn escape_generation(value: &str) -> String {
    value.replace('%', "%25").replace(':', "%3A")
}

/// The generation key: the thread is implicit in the event scope; the engine and session (or the
/// run while no session is known, or the thread for an admission-only refusal) are included.
/// Engine switch/fallback clears `engine_session` (set_run_handoff), so a new generation starts.
pub fn generation_for(
    engine: &str,
    thread_id: &str,
    session: Option<&str>,
    run_id: Option<&str>,
) -> String {
    let engine = escape_generation(if engine.is_empty() { "unknown" } else { engine });
    match session.filter(|session| !session.is_empty()) {
        Some(session) => format!("session:{engine}:{}", escape_generation(session)),
        None => match run_id {
            Some(run) => format!("fresh:{engine}:{}", escape_generation(run)),
            None => format!("thread:{engine}:{}", escape_generation(thread_id)),
        },
    }
}

/// The current generation for a thread: its saved session (with engine), else the run's provisional
/// key, else a thread-level key for an admission refusal.
pub fn current_generation(store: &Store, thread_id: &str, run_id: Option<&str>) -> String {
    let engine = store
        .thread(thread_id)
        .map(|thread| thread.engine)
        .unwrap_or_default();
    let session = store
        .engine_session(thread_id)
        .ok()
        .flatten()
        .filter(|session| !session.is_empty());
    generation_for(&engine, thread_id, session.as_deref(), run_id)
}

pub(crate) fn latest_record(store: &Store, thread_id: &str) -> Option<RecoveryRecord> {
    store
        .latest_custom_event(Some(thread_id), EVENT, None)
        .ok()
        .flatten()
        .and_then(|(_, value)| parse_record(&value))
}

pub(crate) fn append(
    store: &Store,
    thread_id: &str,
    run_id: Option<&str>,
    value: Value,
) -> Result<()> {
    match run_id {
        Some(run_id) => store
            .append_run_event(
                run_id,
                &AgUiEvent::Custom {
                    name: EVENT.into(),
                    value,
                },
            )
            .map(|_| ()),
        None => store.note_thread_event(thread_id, EVENT, value),
    }
}

/// Write `owner_selected` only when the latest record for this thread is another generation.
pub fn ensure_owner_selected(
    store: &Store,
    thread: &Thread,
    run_id: Option<&str>,
    generation: &str,
    route: &CompactionRoute,
) -> Result<bool> {
    // Route identity decides whether this generation already has its owner record. Do not compare
    // the latest record's `owner` label: manual_compaction_recorded / manual_compaction_failed
    // carry `Manual`, and comparing that with the route's owner label would write a second
    // owner_selected after every manual record for the same generation and route.
    if latest_record(store, &thread.id).is_some_and(|record| {
        record.generation == generation
            && record.route_owner == route.owner
            && record.route_version == version_field(route)
    }) {
        return Ok(false);
    }
    let value = payload(&Observation {
        thread: &thread.id,
        run: run_id,
        generation,
        episode: None,
        route,
        owner: owner_label_for(RecoveryCode::OwnerSelected, route),
        code: RecoveryCode::OwnerSelected,
        compaction: 0,
    });
    append(store, &thread.id, run_id, value)?;
    Ok(true)
}

/// At run start, select the owner only when the generation is already known.
pub fn observe_start(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    route: &CompactionRoute,
) -> Result<()> {
    if store
        .engine_session(&thread.id)
        .ok()
        .flatten()
        .is_some_and(|session| !session.is_empty())
    {
        let generation = current_generation(store, &thread.id, Some(run_id));
        ensure_owner_selected(store, thread, Some(run_id), &generation, route)?;
    }
    Ok(())
}

/// After `EngineEvent::Session` stores the session, select the owner for that generation.
pub fn observe_session(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    route: &CompactionRoute,
) -> Result<()> {
    let generation = current_generation(store, &thread.id, Some(run_id));
    ensure_owner_selected(store, thread, Some(run_id), &generation, route)?;
    Ok(())
}

/// Record an explicit manual `/compact` request (or a refusal if a route bypassed admission).
pub fn record_manual(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    route: &CompactionRoute,
) -> Result<()> {
    let generation = current_generation(store, &thread.id, Some(run_id));
    ensure_owner_selected(store, thread, Some(run_id), &generation, route)?;
    let (code, owner) = if route.refuses_compact() {
        (RecoveryCode::UnsupportedRoute, OwnerLabel::Unsupported)
    } else {
        (RecoveryCode::ManualCompactionRecorded, OwnerLabel::Manual)
    };
    let value = payload(&Observation {
        thread: &thread.id,
        run: Some(run_id),
        generation: &generation,
        episode: None,
        route,
        owner,
        code,
        compaction: 0,
    });
    append(store, &thread.id, Some(run_id), value)
}

/// Record a refusal before dispatch. No run is active, so the record is thread-level.
pub fn record_unsupported(store: &Store, thread: &Thread, route: &CompactionRoute) -> Result<()> {
    let generation = current_generation(store, &thread.id, None);
    ensure_owner_selected(store, thread, None, &generation, route)?;
    let value = payload(&Observation {
        thread: &thread.id,
        run: None,
        generation: &generation,
        episode: None,
        route,
        owner: OwnerLabel::Unsupported,
        code: RecoveryCode::UnsupportedRoute,
        compaction: 0,
    });
    append(store, &thread.id, None, value)
}

/// Observe a native terminal compaction event. Duplicates for one episode collapse; a generation
/// that is no longer current becomes a thread-level `stale_generation` record instead.
#[allow(clippy::too_many_arguments)]
pub fn observe_terminal(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    observed_generation: &str,
    route: &CompactionRoute,
    tracker: &mut RecoveryTracker,
    code: RecoveryCode,
    event_seq: i64,
    payload_value: &Value,
) -> Result<TerminalOutcome> {
    let current = current_generation(store, &thread.id, Some(run_id));
    if current != observed_generation {
        let value = payload(&Observation {
            thread: &thread.id,
            run: None,
            generation: observed_generation,
            episode: None,
            route,
            owner: owner_label_for(RecoveryCode::StaleGeneration, route),
            code: RecoveryCode::StaleGeneration,
            compaction: 0,
        });
        append(store, &thread.id, None, value)?;
        return Ok(TerminalOutcome::Stale);
    }
    ensure_owner_selected(store, thread, Some(run_id), &current, route)?;
    let provider_id = payload_value
        .get("compactionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if tracker.terminal(provider_id, payload_value) {
        return Ok(TerminalOutcome::Duplicate);
    }
    let terminal = matches!(
        code,
        RecoveryCode::NativeCompacted
            | RecoveryCode::NativeCompactionFailed
            | RecoveryCode::HostCompactionFailed
            | RecoveryCode::ManualCompactionFailed
    );
    let episode = terminal.then(|| format!("compaction:{event_seq}"));
    let value = payload(&Observation {
        thread: &thread.id,
        run: Some(run_id),
        generation: &current,
        episode: episode.as_deref(),
        route,
        owner: owner_label_for(code, route),
        code,
        compaction: u8::from(terminal),
    });
    append(store, &thread.id, Some(run_id), value)?;
    Ok(TerminalOutcome::Recorded(episode))
}

#[cfg(test)]
mod tests;
