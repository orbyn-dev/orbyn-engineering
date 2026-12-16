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
use crate::error::Result;
use crate::project::instructions::{self, InjectedInstructions, InstructionReadState};
use crate::store::Store;
use crate::tools::skills_pin::RunSkills;
use crate::util::sha256_hex;

/// The service-attested run event name. Provider events with this name are refused by
/// the run event writer.
pub const EVENT: &str = "context.injection";
/// Most explicitly requested skill names listed in one event; the rest are counted.
const MAX_EXPLICIT_SKILLS: usize = 50;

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

fn previous_skill_version(previous: Option<&Value>) -> Option<String> {
    let sources = previous?.get("sources")?.as_array()?;
    sources.iter().find_map(|source| {
        (source.get("kind").and_then(Value::as_str) == Some("skills"))
            .then(|| {
                source
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten()
    })
}

/// Build the context-injection record from the current store history and the attempt's
/// inputs. Reading the previous record lets the event report instruction files added,
/// changed, removed or omitted since this worker's last attempt, without treating a
/// partial read as a deletion.
pub fn build(store: &Store, input: &Injection<'_>) -> Result<Value> {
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
    if let Some(pin) = input.skills {
        let mut source = json!({
            "kind": "skills",
            "name": "selected_skills",
            "origin": "skills_inventory",
            "version": pin.inventory_digest(),
            "count": pin.entries().count(),
            "inventory_complete": pin.complete(),
            "evidence": EvidenceLevel::Selected.as_str(),
        });
        if let Some(previous) = previous_skill_version(previous_value.as_ref()) {
            source["unchanged"] = json!(previous == pin.inventory_digest());
        }
        if let Some(explicit) = input.explicit_skills {
            let listed: Vec<&str> = explicit
                .iter()
                .take(MAX_EXPLICIT_SKILLS)
                .map(String::as_str)
                .collect();
            source["required"] = json!(listed);
            source["required_count"] = json!(explicit.len());
        }
        sources.push(source);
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
    let restore = after_compaction.then(|| {
        let mut required = vec!["instructions"];
        if !input.brief.is_empty() {
            required.push("brief");
        }
        if input.context_sent {
            required.push("orbyn_context");
        }
        json!({
            "required_restored": required,
            "instruction_paths": available_paths,
            "tool_calls_replayed": 0,
            "skill_bodies_redelivered": 0,
            "note": "Orbyn re-sends its own run context after a compaction; unchanged provider-held material is not assumed retained and no tool call or skill body is replayed.",
        })
    });
    let last_complete = if discovery.complete {
        state.clone()
    } else {
        previous_complete_array
            .or(previous_state_array)
            .unwrap_or_default()
    };

    Ok(json!({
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
    }))
}

/// Build and append the service-attested record for an active run.
pub fn record_for_run(store: &Store, run_id: &str, input: &Injection<'_>) -> Result<Value> {
    let value = build(store, input)?;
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
