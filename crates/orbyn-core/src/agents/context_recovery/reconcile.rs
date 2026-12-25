//! Order 3 Slice 2: recovery records for replacement points, native reconciliation, route parity
//! and the closed read model. Everything here is event-only: no new store table or migration.

use orbyn_contracts::{AgUiEvent, Thread, ThreadEvent};
use serde_json::{Value, json};

use crate::error::Result;
use crate::store::Store;
use crate::util::sha256_hex;

use super::record::{
    self, Observation, OwnerLabel, RecoveryCode, RecoveryRecord, current_generation,
    ensure_owner_selected, generation_for, latest_record, owner_label_for, parse_record,
};
use super::route::{CompactionOwner, CompactionRoute};

/// The closed reason stored on a restart checkpoint. Never free text.
pub const RESTART_INTERRUPTED_REASON: &str = "restart_interrupted";
/// The closed reason stored when a pending selection cannot be auto-restored after a restart.
pub const PRIVATE_HISTORY_NOTE: &str = "private_history_not_restored";

/// Extra fields on a recovery record. All are optional; absent fields stay out of the payload.
#[derive(Default)]
pub struct RecoveryExtras<'a> {
    pub episode: Option<&'a str>,
    pub checkpoint_id: Option<&'a str>,
    pub required_restored: &'a [String],
    pub handoff_digest: Option<&'a str>,
    /// When set, records the route change (`from` -> `to`) on the record.
    pub route_change: Option<(&'a CompactionRoute, &'a CompactionRoute)>,
    pub after_compaction: Option<bool>,
    /// Explicit attempt counter (`0` or `1`); defaults to `0`.
    pub compaction: Option<u8>,
    /// Skip `owner_selected`; used when the record is about another provider candidate, not
    /// this thread's own generation.
    pub skip_owner_selected: bool,
}

/// Append one recovery record. `run` selects the run-event path while a run is active; `None`
/// writes through the validated thread-event path for startup or handoff reconciliation.
#[allow(clippy::too_many_arguments)]
pub fn write_recovery(
    store: &Store,
    thread: &Thread,
    run: Option<&str>,
    route: &CompactionRoute,
    generation: &str,
    code: RecoveryCode,
    extras: &RecoveryExtras<'_>,
) -> Result<()> {
    if !extras.skip_owner_selected {
        ensure_owner_selected(store, thread, run, generation, route)?;
    }
    let value = build_record(thread, run, route, generation, code, extras);
    record::append(store, &thread.id, run, value)
}

fn build_record(
    thread: &Thread,
    run: Option<&str>,
    route: &CompactionRoute,
    generation: &str,
    code: RecoveryCode,
    extras: &RecoveryExtras<'_>,
) -> Value {
    let mut value = record::payload(&Observation {
        thread: &thread.id,
        run,
        generation,
        episode: extras.episode,
        route,
        owner: owner_label_for(code, route),
        code,
        compaction: extras.compaction.unwrap_or(0),
    });
    if let Some(after) = extras.after_compaction {
        value["afterCompaction"] = json!(after);
    }
    if let Some(id) = extras.checkpoint_id {
        value["checkpointId"] = json!(id);
    }
    if !extras.required_restored.is_empty() {
        value["requiredRestored"] = json!(extras.required_restored);
    }
    if let Some(digest) = extras.handoff_digest {
        value["handoffDigest"] = json!(digest);
    }
    if let Some((from, to)) = extras.route_change {
        value["routeChange"] = json!({
            "fromOwner": from.owner.as_str(),
            "fromVersion": from.version,
            "toOwner": to.owner.as_str(),
            "toVersion": to.version,
        });
    }
    value
}

/// Latest completed compaction episode (`compaction:<seq>`) on a thread, if any.
pub fn latest_episode(store: &Store, thread_id: &str) -> Option<String> {
    // The observed episode is the terminal event Slice 1 recorded; a later duplicate provider row
    // is not a new episode. Recovery records are read filtered and paged, and the fallback uses
    // the newest compacted row, so neither depends on the first 5,000 thread events.
    if let Some(episode) = store_records(store, thread_id)
        .into_iter()
        .rev()
        .find_map(|record| record.episode)
    {
        return Some(episode);
    }
    store
        .latest_custom_event_row(thread_id, "context.compacted")
        .ok()
        .flatten()
        .map(|row| format!("compaction:{}", row.seq))
}

/// All parseable recovery records on a thread in event order, propagating store read errors.
pub(super) fn try_store_records(store: &Store, thread_id: &str) -> Result<Vec<RecoveryRecord>> {
    const PAGE: u32 = 1_000;
    let mut records = Vec::new();
    let mut after = 0;
    loop {
        let page = store.custom_events_after(thread_id, super::record::EVENT, after, PAGE)?;
        let Some(last) = page.last().map(|row| row.seq) else {
            return Ok(records);
        };
        for row in &page {
            if let AgUiEvent::Custom { name, value } = &row.event
                && name == super::record::EVENT
                && let Some(record) = parse_record(value)
            {
                records.push(record);
            }
        }
        after = last;
        if (page.len() as u32) < PAGE {
            return Ok(records);
        }
    }
}

/// All parseable recovery records on a thread in event order, read filtered and paged
/// (`Store::custom_events_after`), so a record beyond the first 5,000 thread events still counts.
/// Unlike `read_records`, this does not cap the list: generation counters and episode lookup need
/// every recovery record of the thread, and recovery records are sparse custom events.
pub fn store_records(store: &Store, thread_id: &str) -> Vec<RecoveryRecord> {
    match try_store_records(store, thread_id) {
        Ok(records) => records,
        Err(error) => {
            tracing::warn!(%error, thread = %thread_id, "could not read recovery records");
            Vec::new()
        }
    }
}

/// Record a durable handoff checkpoint (solo/lead path; no bot/task row is invented).
pub fn record_handoff_saved(
    store: &Store,
    thread: &Thread,
    run: Option<&str>,
    route: &CompactionRoute,
    handoff: &str,
    route_change: Option<(&CompactionRoute, &CompactionRoute)>,
) -> Result<()> {
    let generation = match run {
        // A reset run carries a handoff and no engine session: its next session is fresh.
        Some(run) => generation_for(&thread.engine, &thread.id, None, Some(run)),
        None => current_generation(store, &thread.id, None)?,
    };
    let digest = sha256_hex(handoff.as_bytes());
    let episode = latest_episode(store, &thread.id);
    write_recovery(
        store,
        thread,
        run,
        route,
        &generation,
        RecoveryCode::CheckpointSaved,
        &RecoveryExtras {
            episode: episode.as_deref(),
            handoff_digest: Some(&digest),
            route_change,
            ..Default::default()
        },
    )
}

/// Record `checkpoint_saved` for a Crew task checkpoint that was just written.
pub fn record_worker_checkpoint_saved(
    store: &Store,
    child: &Thread,
    run: Option<&str>,
    route: &CompactionRoute,
    checkpoint_id: &str,
) -> Result<()> {
    let generation = current_generation(store, &child.id, run)?;
    let episode = latest_episode(store, &child.id);
    // A failed/interrupted run is already closed when the checkpoint is written, so the
    // observation is thread-level (a run-event append would require an active run).
    write_recovery(
        store,
        child,
        None,
        route,
        &generation,
        RecoveryCode::CheckpointSaved,
        &RecoveryExtras {
            episode: episode.as_deref(),
            checkpoint_id: Some(checkpoint_id),
            ..Default::default()
        },
    )
}

/// Record the next-run reconciliation of a completed native compaction episode. The required
/// sources come from the existing `context.injection` record; unavailable ones are named in a
/// separate closed record rather than fabricated.
pub fn record_native_reconciliation(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    route: &CompactionRoute,
    injection: &Value,
    previous: Option<&Value>,
) -> Result<()> {
    let Some(episode) = latest_episode(store, &thread.id) else {
        return Ok(());
    };
    let generation = current_generation(store, &thread.id, Some(run_id))?;
    let required = required_restored(injection);
    write_recovery(
        store,
        thread,
        Some(run_id),
        route,
        &generation,
        RecoveryCode::NativeReconciled,
        &RecoveryExtras {
            episode: Some(&episode),
            required_restored: &required,
            after_compaction: Some(true),
            ..Default::default()
        },
    )?;
    let unavailable = required_sources_unavailable(injection, previous);
    if !unavailable.is_empty() {
        write_recovery(
            store,
            thread,
            Some(run_id),
            route,
            &generation,
            RecoveryCode::RequiredSourceUnavailable,
            &RecoveryExtras {
                episode: Some(&episode),
                required_restored: &unavailable,
                after_compaction: Some(true),
                skip_owner_selected: true,
                ..Default::default()
            },
        )?;
    }
    Ok(())
}

fn required_restored(injection: &Value) -> Vec<String> {
    injection
        .pointer("/restore/required_restored")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|name| {
                    matches!(
                        *name,
                        "instructions"
                            | "brief"
                            | "orbyn_context"
                            | "worker_plan"
                            | "recorded_context"
                    )
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Required sources the after-compaction run could not honestly re-resolve. Conservative:
/// instructions count as unavailable only when they were available before and are not now;
/// brief, context or selected recorded context are unavailable when required but not sent.
pub fn required_sources_unavailable(injection: &Value, previous: Option<&Value>) -> Vec<String> {
    let required = required_restored(injection);
    let sources = injection
        .get("sources")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has = |pred: &dyn Fn(&Value) -> bool| sources.iter().any(pred);
    let mut unavailable = Vec::new();
    let previous_instructions = previous.is_some_and(|value| {
        value
            .pointer("/instructions/state")
            .and_then(Value::as_array)
            .is_some_and(|states| {
                states.iter().any(|state| {
                    matches!(
                        state.get("evidence").and_then(Value::as_str),
                        Some("available" | "included_by_orbyn")
                    )
                })
            })
    });
    for name in required {
        let missing = match name.as_str() {
            "instructions" => {
                let now = has(&|source| {
                    source.get("kind").and_then(Value::as_str) == Some("instruction")
                        && source.get("state").and_then(Value::as_str) == Some("available")
                });
                previous_instructions && !now
            }
            "brief" => !has(&|source| source.get("kind").and_then(Value::as_str) == Some("brief")),
            "orbyn_context" => !has(&|source| {
                source.get("name").and_then(Value::as_str) == Some("orbyn_context")
                    && source.get("included").and_then(Value::as_bool) == Some(true)
            }),
            "worker_plan" => {
                !has(&|source| source.get("kind").and_then(Value::as_str) == Some("restored_plan"))
            }
            "recorded_context" => {
                !has(&|source| source.get("kind").and_then(Value::as_str) == Some("restored_item"))
            }
            _ => false,
        };
        if missing {
            unavailable.push(name);
        }
    }
    unavailable
}

/// A route change drops compaction capability when the source could compact natively or through
/// the host and the target route is Unsupported.
pub fn drops_compaction_capability(from: &CompactionRoute, to: &CompactionRoute) -> bool {
    (from.manual || from.auto) && !(to.manual || to.auto)
}

/// Latest injection task id recorded on a worker thread, when durable facts exist.
pub fn latest_injection_task(store: &Store, thread_id: &str) -> Option<String> {
    // Filtered and paged: the newest non-empty task may sit beyond the first 5,000 events, and
    // several injection rows may share a thread (a later row without a task does not erase it).
    let mut task = None;
    let mut after = 0;
    loop {
        let page = store
            .custom_events_after(thread_id, "context.injection", after, 1_000)
            .ok()?;
        let Some(last) = page.last().map(|row| row.seq) else {
            return task;
        };
        for row in &page {
            if let AgUiEvent::Custom { value, .. } = &row.event
                && let Some(found) = value
                    .get("task")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|found| !found.is_empty())
            {
                task = Some(found.to_owned());
            }
        }
        after = last;
    }
}

/// Closed read-model summary of the latest parseable recovery record on a thread. Unknown codes
/// fail parsing and are skipped, never displayed as free text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverySummary {
    pub code: RecoveryCode,
    pub owner: OwnerLabel,
    pub route_owner: CompactionOwner,
    pub route_version: String,
    pub generation: String,
    pub episode: Option<String>,
    pub checkpoint_id: Option<String>,
    pub required_restored: Vec<String>,
    pub at: String,
}

impl From<RecoveryRecord> for RecoverySummary {
    fn from(record: RecoveryRecord) -> Self {
        Self {
            code: record.code,
            owner: record.owner,
            route_owner: record.route_owner,
            route_version: record.route_version,
            generation: record.generation,
            episode: record.episode,
            checkpoint_id: record.checkpoint_id,
            required_restored: record.required_restored,
            at: record.at,
        }
    }
}

/// Parse the newest recovery record in a bounded event slice.
pub fn read_summary(events: &[ThreadEvent]) -> Option<RecoverySummary> {
    read_records(events).pop().map(RecoverySummary::from)
}

/// Parse recent recovery records in event order (at most the newest 32 records).
pub fn read_records(events: &[ThreadEvent]) -> Vec<RecoveryRecord> {
    let mut records: Vec<RecoveryRecord> = events
        .iter()
        .rev()
        .filter_map(|row| match &row.event {
            AgUiEvent::Custom { name, value } if name == super::record::EVENT => {
                parse_record(value)
            }
            _ => None,
        })
        .take(32)
        .collect();
    records.reverse();
    records
}

/// Whether a recovery summary is an interrupted/paused worker state a person should see.
pub fn is_paused_recovery(code: RecoveryCode) -> bool {
    matches!(
        code,
        RecoveryCode::RestartInterrupted
            | RecoveryCode::CheckpointSaved
            | RecoveryCode::CheckpointUnavailable
            | RecoveryCode::ReplayUnsafe
            | RecoveryCode::WriteOutcomeUnknown
            | RecoveryCode::GrantRevoked
            | RecoveryCode::PrivateHistoryNotRestored
            | RecoveryCode::Stopped
    )
}

/// Latest owner label recorded for a thread generation, used to check one-owner arbitration.
pub fn generation_owner(store: &Store, thread_id: &str, generation: &str) -> Option<OwnerLabel> {
    store_records(store, thread_id)
        .into_iter()
        .rev()
        .find(|record| {
            record.generation == generation && record.code == RecoveryCode::OwnerSelected
        })
        .map(|record| record.owner)
}

/// Returns the latest recovery summary recorded for `thread_id`, if any.
pub fn latest_recovery(store: &Store, thread_id: &str) -> Option<RecoverySummary> {
    latest_record(store, thread_id).map(RecoverySummary::from)
}
