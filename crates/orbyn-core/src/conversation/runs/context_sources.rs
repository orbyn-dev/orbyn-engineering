//! Context-source evidence per attempt.
//!
//! One service-attested context.injection event records what Orbyn assembled for an
//! attempt: instruction files resolved from the trusted checkout and the directories in
//! scope, the run context block, the prompt or worker brief digest, the selected skill
//! inventory, and provider confirmation. It carries only metadata (relative names,
//! origins, digests, byte counts, evidence levels); never file bodies, hidden prompts,
//! credentials or conversation content. The event is associated with the worker thread,
//! attempt (run id), Crew task when present and the attempt's start checkpoint.
//!
//! Evidence levels are distinct and never overclaimed:
//! available (discovered, readable, not included by Orbyn), selected (chosen for the
//! attempt), included by Orbyn (host placed it in the context or prompt), confirmed by
//! provider (a provider receipt exists; never set here) and unknown (for an opaque
//! provider-owned prompt).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::conversation::checkpoints::checkpoint_ref;
use crate::conversation::context::ContextProvenance;
use crate::crew::channel_runner::context_restore;
use crate::crew::plan_restore::injected_plan_restore;
use crate::crew::{
    MONITORING_EVENT, MONITORING_SOURCE, NO_SIDE_EFFECTS_NOTE, delegated_work_source_record,
};
use crate::error::Result;
use crate::project::instructions::{self, InjectedInstructions, InstructionReadState};
use crate::store::Store;
use crate::tools::skills_pin::RunSkills;
use crate::util::sha256_hex;

/// Longest Chief monitoring block accepted from run context; the delivered block is <= 2000 chars.
const MAX_MONITORING_BLOCK_CHARS: usize = 2_400;

/// The service-attested run event name. Provider events with this name are refused by
/// the run event writer.
pub const EVENT: &str = "context.injection";
pub(crate) mod provenance;
mod skills;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceLevel {
    Available,
    Selected,
    IncludedByOrbyn,
    /// Reserved for paths that receive an explicit provider receipt (none on this
    /// capture path; provider confirmation is reported as Unknown here).
    #[allow(dead_code)]
    ConfirmedByProvider,
    Unknown,
}

impl EvidenceLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Selected => "selected",
            Self::IncludedByOrbyn => "included_by_orbyn",
            Self::ConfirmedByProvider => "confirmed_by_provider",
            Self::Unknown => "unknown",
        }
    }

    /// Parses a recorded evidence level. Consumers validate records against these five
    /// levels rather than inventing another string.
    #[allow(dead_code)]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "available" => Some(Self::Available),
            "selected" => Some(Self::Selected),
            "included_by_orbyn" => Some(Self::IncludedByOrbyn),
            "confirmed_by_provider" => Some(Self::ConfirmedByProvider),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// What the host is about to assemble for one attempt.
pub struct Injection<'a> {
    /// Worker or person thread id.
    pub worker: &'a str,
    /// Attempt / run id.
    pub attempt: &'a str,
    /// Crew task id when this attempt works a Crew task.
    pub task: Option<&'a str>,
    pub engine: &'a str,
    /// "crew" for a delegated worker brief, "person" for a person's message.
    pub sender: &'a str,
    /// The trusted checkout the attempt's engine works in (a worktree when isolated).
    pub checkout: &'a Path,
    /// Owned paths, directories or globs that put nested directories in scope.
    pub scope_hints: &'a [String],
    /// The prompt or worker brief actually sent (only its digest and byte count are stored).
    pub brief: &'a str,
    /// The final Orbyn context block sent with the run (only its digest and size are stored).
    pub context: &'a str,
    /// False for a run kind that reaches the engine bare (for example /compact), so the
    /// record never claims the run context was included when the driver leaves it out.
    pub context_sent: bool,
    /// The pinned skill inventory for this attempt.
    pub skills: Option<&'a RunSkills>,
    /// Explicitly requested / required skill names (a chosen profile), when any.
    pub explicit_skills: Option<&'a [String]>,
    /// Instruction bodies Orbyn included in the run context for this engine family
    /// (None when the provider owns target instruction loading or the run is bare).
    pub injected: Option<&'a InjectedInstructions>,
}

fn state_map(entries: &[Value]) -> BTreeMap<String, Option<String>> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let version = entry
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned);
        map.insert(path.to_owned(), version);
    }
    map
}

fn previous_state(previous: Option<&Value>) -> Option<BTreeMap<String, Option<String>>> {
    let state = previous?.get("instructions")?.get("state")?.as_array()?;
    Some(state_map(state))
}

/// The last confirmed-complete instruction state from a previous record, so a removal
/// that happened while a scan was partial is still reported once the scan recovers.
fn previous_complete_state(previous: Option<&Value>) -> Option<BTreeMap<String, Option<String>>> {
    let instructions = previous?.get("instructions")?;
    if let Some(entries) = instructions.get("last_complete").and_then(Value::as_array) {
        return Some(state_map(entries));
    }
    if instructions.get("complete").and_then(Value::as_bool) == Some(true) {
        instructions
            .get("state")
            .and_then(Value::as_array)
            .map(|state| state_map(state))
    } else {
        None
    }
}

/// The delivered Chief monitoring block in run context: exact block text, declared count and time.
fn monitoring_block(context: &str) -> Option<(&str, usize, String)> {
    let start = context.find("<crew_monitoring_notices trust=\"data\"")?;
    let tail = &context[start..];
    let close = "</crew_monitoring_notices>";
    let end = tail.find(close)? + close.len();
    let block = &tail[..end];
    if block.chars().count() > MAX_MONITORING_BLOCK_CHARS {
        return None;
    }
    let header_end = block.find('>')?;
    let header = &block[..=header_end];
    let count = header_attribute(header, "count")?.parse::<usize>().ok()?;
    if count == 0 || count > 8 {
        return None;
    }
    let at = header_attribute(header, "at")?.to_owned();
    crate::util::parse_time(&at)?;
    Some((block, count, at))
}

fn header_attribute<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = header.find(&needle)? + needle.len();
    let rest = &header[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn record_text(value: Option<&str>, max: usize) -> Option<String> {
    let value = value?;
    let text = crate::crew::redact(value);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().take(max).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Record a delivered Chief monitoring block in the existing `context.injection` event. The
/// service-written `crew.monitoring` record must match the block digest and time, so a spoofed
/// block in repository instructions or a prompt never creates a delivery record.
fn monitoring_record(store: &Store, worker: &str, context: &str) -> Option<(Value, Value)> {
    let (block, count, at) = monitoring_block(context)?;
    let digest = sha256_hex(block.as_bytes());
    let (_, event) = store
        .latest_custom_event(Some(worker), MONITORING_EVENT, None)
        .ok()
        .flatten()?;
    if event.get("schema").and_then(Value::as_u64) != Some(1)
        || event.get("block_digest").and_then(Value::as_str) != Some(digest.as_str())
        || event.get("at").and_then(Value::as_str) != Some(at.as_str())
    {
        return None;
    }
    let rows = event.get("delivered").and_then(Value::as_array)?;
    if rows.len() != count {
        return None;
    }
    let mut delivered = Vec::new();
    for row in rows.iter().take(8) {
        let code = record_text(row.get("code").and_then(Value::as_str), 60)?;
        let title = record_text(row.get("title").and_then(Value::as_str), 160)?;
        let reason = record_text(row.get("reason").and_then(Value::as_str), 240)?;
        let observed_at = record_text(row.get("observed_at").and_then(Value::as_str), 40)?;
        delivered.push(json!({
            "code": code,
            "title": title,
            "reason": reason,
            "observed_at": observed_at,
        }));
    }
    if delivered.is_empty() {
        return None;
    }
    let note = NO_SIDE_EFFECTS_NOTE;
    let source = json!({
        "kind": "monitoring",
        "name": MONITORING_SOURCE,
        "origin": "orbyn",
        "version": digest,
        "bytes": block.len(),
        "count": delivered.len(),
        "evidence": EvidenceLevel::IncludedByOrbyn.as_str(),
        "included": true,
        "note": note,
    });
    let monitoring = json!({
        "schema": 1,
        "at": at,
        "count": delivered.len(),
        "delivered": delivered,
        "no_side_effects": true,
        "note": note,
    });
    Some((source, monitoring))
}

/// Build the context-injection record from the current store history and the attempt's
/// inputs. Reading the previous record lets the event report instruction files added,
/// changed, removed or omitted since this worker's last attempt, without treating a
/// partial read as a deletion.
pub fn build(store: &Store, input: &Injection<'_>) -> Result<Value> {
    build_with_provenance(store, input, None)
}

/// Build the `context.injection` record (`schema: 1`), optionally attaching
/// metadata-only contributor provenance without altering schema compatibility.
pub fn build_with_provenance(
    store: &Store,
    input: &Injection<'_>,
    provenance: Option<&ContextProvenance>,
) -> Result<Value> {
    let previous_event = store.latest_custom_event(Some(input.worker), EVENT, None)?;
    let previous_value = previous_event.map(|(_, value)| value);
    let previous_seq = store.latest_custom_event_seq(input.worker, EVENT)?;
    let compacted_seq = store.latest_custom_event_seq(input.worker, "context.compacted")?;
    let after_compaction =
        compacted_seq.is_some_and(|seq| previous_seq.is_none_or(|prev| seq > prev));
    let previous_map = previous_state(previous_value.as_ref());
    let previous_complete = previous_complete_state(previous_value.as_ref());
    let previous_state_array = previous_value
        .as_ref()
        .and_then(|value| value.pointer("/instructions/state"))
        .and_then(Value::as_array)
        .cloned();
    let previous_complete_array = previous_value
        .as_ref()
        .and_then(|value| value.pointer("/instructions/last_complete"))
        .and_then(Value::as_array)
        .cloned();

    let discovery = instructions::discover(input.checkout, input.scope_hints);
    let injected_included = |path: &str| {
        input
            .injected
            .is_some_and(|injected| injected.included.iter().any(|included| included == path))
    };
    let injected_omitted = |path: &str| {
        input.injected.and_then(|injected| {
            injected
                .omitted
                .iter()
                .find(|(omitted, _)| omitted == path)
                .map(|(_, reason)| *reason)
        })
    };
    let current_versions: BTreeMap<&str, Option<&str>> = discovery
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.digest.as_deref()))
        .collect();

    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    match &previous_map {
        Some(previous) => {
            for file in &discovery.files {
                let Some(version) = file.digest.as_deref() else {
                    continue;
                };
                if injected_omitted(&file.path).is_some() {
                    continue;
                }
                match previous.get(&file.path) {
                    Some(Some(old)) if old != version => changed.push(file.path.clone()),
                    Some(Some(_)) => {}
                    // A file that previously failed to read is now available: it changed
                    // from omitted to available, not from delivered.
                    Some(None) => changed.push(file.path.clone()),
                    None => added.push(file.path.clone()),
                }
            }
            // A removal is confirmed only by a complete scan; while the scan is partial,
            // absence is not deletion. Once the scan recovers, compare against the last
            // confirmed-complete state so a removal that happened while partial is shown.
            if discovery.complete
                && let Some(baseline) = &previous_complete
            {
                for path in baseline.keys() {
                    if !current_versions.contains_key(path.as_str()) {
                        removed.push(path.clone());
                    }
                }
            }
        }
        None => {
            for file in &discovery.files {
                if file.state == InstructionReadState::Available
                    && injected_omitted(&file.path).is_none()
                {
                    added.push(file.path.clone());
                }
            }
        }
    }
    added.sort();
    changed.sort();
    removed.sort();

    let mut state = Vec::new();
    let mut sources = Vec::new();
    for file in &discovery.files {
        let available = file.state == InstructionReadState::Available;
        let omitted_for_injection = injected_omitted(&file.path);
        let included = injected_included(&file.path);
        let evidence = if included {
            EvidenceLevel::IncludedByOrbyn.as_str()
        } else if available {
            EvidenceLevel::Available.as_str()
        } else {
            EvidenceLevel::Unknown.as_str()
        };
        state.push(json!({
            "path": file.path,
            "scope": file.scope,
            "version": file.digest,
            "evidence": evidence,
        }));
        let mut source = json!({
            "kind": "instruction",
            "name": file.path.rsplit('/').next().unwrap_or(&file.path),
            "origin": "checkout",
            "scope": file.scope,
            "path": file.path,
            "version": file.digest,
            "bytes": file.bytes,
            "evidence": evidence,
            "state": if available { "available" } else { "omitted" },
        });
        if input.injected.is_some() {
            source["included"] = json!(included);
        }
        if let Some(reason) = file.reason.or(omitted_for_injection) {
            source["reason"] = json!(reason);
        }
        if let Some(previous) = previous_map.as_ref().and_then(|map| map.get(&file.path)) {
            source["unchanged"] = json!(available && previous == &file.digest);
        }
        sources.push(source);
    }

    let context_digest = sha256_hex(input.context.as_bytes());
    let mut context_source = json!({
        "kind": "context",
        "name": "orbyn_context",
        "origin": "orbyn",
        "version": context_digest,
        "bytes": input.context.len(),
        "evidence": if input.context_sent {
            EvidenceLevel::IncludedByOrbyn.as_str()
        } else {
            EvidenceLevel::Selected.as_str()
        },
        "included": input.context_sent,
    });
    if !input.context_sent {
        context_source["note"] = json!(
            "This run kind reaches the engine bare (for example /compact); the run context was assembled but not sent."
        );
    }
    sources.push(context_source);
    if !input.brief.is_empty() {
        sources.push(json!({
            "kind": "brief",
            "name": "attempt_brief",
            "origin": input.sender,
            "version": sha256_hex(input.brief.as_bytes()),
            "bytes": input.brief.len(),
            "evidence": EvidenceLevel::IncludedByOrbyn.as_str(),
        }));
    }
    if let Some(source) =
        skills::source(input.skills, input.explicit_skills, previous_value.as_ref())
    {
        sources.push(source);
    }
    // One bounded skill-library change note, recorded only when the service-written shown
    // event for this attempt matches the block digest/time and the latest skill.inventory
    // change; a spoofed block in repository instructions or a prompt creates no source row.
    if let Some(source) = crate::crew::skill_inventory::source_record(
        store,
        input.worker,
        input.attempt,
        input.context,
    ) {
        sources.push(source);
    }
    // A delivered Chief monitoring block is recorded as an Orbyn context source in the existing
    // event, authenticated by the matching service-written `crew.monitoring` record.
    let monitoring = monitoring_record(store, input.worker, input.context);
    if let Some((source, _)) = &monitoring {
        sources.push(source.clone());
    }
    // A restored worker plan is recorded only when the matching service-written
    // `crew.plan_restore` applied event authenticates the block in run context.
    let plan_restore = injected_plan_restore(store, input.worker, input.context);
    if let Some(plan) = &plan_restore {
        sources.push(json!({
            "kind": "restored_plan",
            "name": "worker_plan",
            "origin": "orbyn",
            "version": plan.get("plan_digest").cloned().unwrap_or(Value::Null),
            "bytes": plan.get("block_bytes").cloned().unwrap_or(Value::Null),
            "count": plan.get("item_count").cloned().unwrap_or(Value::Null),
            "evidence": EvidenceLevel::IncludedByOrbyn.as_str(),
            "included": true,
            "note": "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only; no plan is invented and the Chief's checklist is not substituted.",
        }));
    }
    // Person-selected recorded context is recorded only when an applied `crew.context_restore`
    // event authenticates the exact block in run context; a spoofed block creates nothing.
    let context_restore =
        context_restore::injected_context_restore(store, input.worker, input.context);
    if let Some(record) = &context_restore {
        context_restore::push_context_restore_sources(&mut sources, record);
    }
    // G11 delegated-work status is recorded only when the exact block matches the latest
    // service-written `crew.delegated_work.shown` event for this attempt; a spoofed block in
    // repository instructions or a prompt creates no row and no top-level record.
    let delegated_work =
        delegated_work_source_record(store, input.worker, input.attempt, input.context);
    if let Some((source, _)) = &delegated_work {
        sources.push(source.clone());
    }
    // No provider receipt exists on this path: say unknown and never claim the model
    // received or applied the context.
    sources.push(json!({
        "kind": "provider",
        "name": "provider_context",
        "origin": input.engine,
        "evidence": EvidenceLevel::Unknown.as_str(),
        "note": "The provider owns its prompt and reports no delivery receipt; inclusion by Orbyn is not confirmation that a provider delivered or the model applied it.",
    }));

    let available_paths: Vec<&str> = discovery
        .files
        .iter()
        .filter(|file| file.state == InstructionReadState::Available)
        .map(|file| file.path.as_str())
        .collect();
    let mut omitted_paths: Vec<String> = discovery
        .files
        .iter()
        .filter(|file| file.state == InstructionReadState::Omitted)
        .map(|file| file.path.clone())
        .collect();
    if let Some(injected) = input.injected {
        for (path, _) in &injected.omitted {
            if !omitted_paths.contains(path) {
                omitted_paths.push(path.clone());
            }
        }
    }
    omitted_paths.sort();
    let omitted_paths: Vec<&str> = omitted_paths.iter().map(String::as_str).collect();
    let restore = (after_compaction || plan_restore.is_some() || context_restore.is_some()).then(|| {
        let mut required = vec!["instructions"];
        if !input.brief.is_empty() {
            required.push("brief");
        }
        if input.context_sent {
            required.push("orbyn_context");
        }
        let mut restore = json!({
            "required_restored": required,
            "instruction_paths": available_paths,
            "tool_calls_replayed": 0,
            "skill_bodies_redelivered": 0,
            "note": "Orbyn re-sends its own run context after a compaction; unchanged provider-held material is not assumed retained and no tool call or skill body is replayed.",
        });
        if let Some(plan) = &plan_restore {
            if let Some(required) = restore.get_mut("required_restored").and_then(Value::as_array_mut) {
                required.push(json!("worker_plan"));
            }
            restore["plan_restored"] = json!(true);
            restore["plan_items"] = plan.get("item_count").cloned().unwrap_or(Value::Null);
            if let Some(unfinished) = plan.get("unfinished").filter(|value| !value.is_null()) {
                restore["plan_unfinished"] = unfinished.clone();
            }
            if let Some(digest) = plan.get("plan_digest").filter(|value| !value.is_null()) {
                restore["plan_digest"] = digest.clone();
            }
            restore["note"] = json!("Orbyn re-sends its own run context after a compaction and, when the worker asked, its own last recorded pre-compaction plan once. Unchanged provider-held material is not assumed retained; no tool call or skill body is replayed; no plan is invented.");
        }
        if let Some(record) = &context_restore {
            context_restore::merge_restore(&mut restore, record);
        }
        restore
    });
    let last_complete = if discovery.complete {
        state.clone()
    } else {
        previous_complete_array
            .or(previous_state_array)
            .unwrap_or_default()
    };

    let mut value = json!({
        "schema": 1,
        "worker": input.worker,
        "attempt": input.attempt,
        "task": input.task,
        "engine": input.engine,
        "checkpoint": checkpoint_ref(input.worker, input.attempt, None, "start"),
        "sources": sources,
        "instructions": {
            "state": state,
            "last_complete": last_complete,
            "scope_hints": input.scope_hints,
            "added": added,
            "changed": changed,
            "removed": removed,
            "omitted": omitted_paths,
            "complete": discovery.complete,
        },
        "inventory_complete": input.skills.is_some_and(RunSkills::complete),
        "context_sent": input.context_sent,
        "provider_confirmation": EvidenceLevel::Unknown.as_str(),
        "after_compaction": after_compaction,
        "restore": restore,
    });
    if let Some((_, record)) = monitoring {
        value["monitoring"] = record;
    }
    if let Some((_, record)) = delegated_work {
        value["delegated_work"] = record;
    }
    provenance::attach(&mut value, provenance);
    Ok(value)
}

/// Build and append the service-attested record for an active run.
pub fn record_for_run(store: &Store, run_id: &str, input: &Injection<'_>) -> Result<Value> {
    let value = match provenance::take(run_id) {
        Some(prov) => build_with_provenance(store, input, Some(&prov))?,
        None => build(store, input)?,
    };
    store.append_run_event(
        run_id,
        &orbyn_contracts::AgUiEvent::Custom {
            name: EVENT.into(),
            value: value.clone(),
        },
    )?;
    Ok(value)
}

#[cfg(test)]
mod tests;
