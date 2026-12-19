//! Project-local guidance inventory. Mappings are reviewed code. Skill prose is never executed.
use std::collections::BTreeMap;

use orbyn_contracts::{
    ChangeStatus, FuturesOperation, SkillDelivery, SkillReadState, SkillSatisfiedState,
};
use serde_json::{Value, json};

use crate::{
    app::Core,
    crew::skills::{SkillSelectionInput, manifest_obligations},
    tools::skills::{DEFAULT_PROFILE, SkillService},
};

fn operation_text(operation: &FuturesOperation) -> String {
    let base = "Prepare an execution plan; trace the changed behavior, verify tests, check types and contracts, and review API persistence";
    match operation {
        FuturesOperation::Paradox { .. } => format!(
            "{base}; compare stored data migration and schema behavior, review UI states, and check browser reload after restart."
        ),
        FuturesOperation::Rehearse { .. } => format!(
            "{base}; compare candidate architecture designs and stored data migration restoration."
        ),
        FuturesOperation::Combine { .. } => format!(
            "{base}; review UI layout, offline disconnected state, and browser reload tests."
        ),
        FuturesOperation::Stress { .. } => format!(
            "{base}; reproduce the offline disconnected boundary and CI workflow failure twice."
        ),
    }
}

fn manifest_for(task_text: &str, paths: &[String]) -> BTreeMap<&'static str, &'static str> {
    manifest_obligations(&SkillSelectionInput {
        task_text,
        role: None,
        owned_paths: paths,
        diff_paths: &[],
        stack: None,
        explicit_skills: &[],
    })
}

/// Each obligation names the check that remains available without the skill, sourced from
/// the reviewed 50-skill manifest rather than a separate Futures-only skill map.
pub(crate) fn obligations(operation: &FuturesOperation) -> Vec<(&'static str, &'static str)> {
    manifest_for(&operation_text(operation), &[])
        .into_iter()
        .collect()
}

/// A thread can share its checkout with other work. Only enrich the guidance when
/// its own recorded edits are known, never from another thread's last commit.
pub(crate) fn changed_obligations(paths: &[String]) -> BTreeMap<&'static str, &'static str> {
    manifest_for("", paths)
}

fn delivery(native: bool, capabilities: &[SkillDelivery]) -> &'static str {
    if native {
        "native"
    } else if capabilities.contains(&SkillDelivery::McpSkillServer) {
        "tool"
    } else if capabilities.contains(&SkillDelivery::PromptBootstrap) {
        "bootstrap"
    } else {
        "unavailable"
    }
}

pub(crate) fn resolve(
    core: &Core,
    project: &str,
    operation: &FuturesOperation,
    thread_id: Option<&str>,
) -> Value {
    let thread = thread_id
        .and_then(|id| core.store.thread(id).ok())
        .filter(|thread| thread.project_id == project);
    if thread_id.is_some() && thread.is_none() {
        return json!({"available":false,"reason":"Thread unavailable","skills":[]});
    }
    let profile = thread
        .as_ref()
        .and_then(|t| t.skill_profile.as_deref())
        .unwrap_or(DEFAULT_PROFILE);
    let capabilities = thread
        .as_ref()
        .and_then(|t| core.engines.driver(&t.engine).ok())
        .map(|driver| driver.descriptor().capabilities.skill_delivery)
        .unwrap_or_default();
    let latest_run = thread
        .as_ref()
        .and_then(|t| core.store.latest_run(&t.id).ok().flatten());
    let paths = latest_run
        .as_ref()
        .and_then(|run| core.store.changed_files(&run.id).ok())
        .map(|files| {
            files
                .into_iter()
                .filter(|file| file.status != ChangeStatus::Unchanged)
                .map(|file| file.path)
                .collect::<Vec<_>>()
        });
    let observed = latest_run
        .as_ref()
        .and_then(|run| core.run_skill_reads(&run.id).ok())
        .map(|entries| {
            let mut map = BTreeMap::new();
            for entry in entries {
                map.insert(
                    entry.skill_name,
                    (entry.observed_read_state, entry.satisfied_state),
                );
            }
            map
        })
        .unwrap_or_default();
    inventory(
        &core.skills,
        operation,
        profile,
        &capabilities,
        paths.as_deref(),
        &observed,
    )
}

fn inventory(
    service: &SkillService,
    operation: &FuturesOperation,
    profile: &str,
    capabilities: &[SkillDelivery],
    paths: Option<&[String]>,
    observed: &BTreeMap<String, (SkillReadState, SkillSatisfiedState)>,
) -> Value {
    let route = service.route(capabilities, Some(profile)).ok();
    let catalog = service.catalog();
    let available = catalog.is_ok() && route.is_some();
    let catalog = catalog.unwrap_or_default();
    let selected = route
        .as_ref()
        .map(|r| r.selection.as_slice())
        .unwrap_or_default();
    let path = if available {
        delivery(route.as_ref().is_some_and(|r| r.native), capabilities)
    } else {
        "unavailable"
    };
    let mut required = obligations(operation)
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    let changes = changed_obligations(paths.unwrap_or_default());
    required.extend(changes.iter().map(|(&skill, &check)| (skill, check)));

    let mut inventory = BTreeMap::new();
    for entry in &catalog {
        let name = &entry.name;
        let eligible = selected.contains(name);
        let reason = required.get(name.as_str());
        let revision = if eligible && reason.is_some() {
            // The revision is the skill's body identity from the index; the MCP ledger
            // separately records the digest of the bytes actually delivered.
            service.indexed_body_digest(name, selected)
        } else {
            None
        };
        let state = if !available {
            "unavailable"
        } else if !eligible {
            "explicitOnly"
        } else if reason.is_some() && revision.is_none() {
            "unavailable"
        } else if reason.is_some() {
            "selected"
        } else {
            "eligible"
        };
        let explanation = match state {
            "explicitOnly" => "Excluded by the active profile",
            "unavailable" => "The skill or profile is unavailable",
            _ => reason.copied().unwrap_or("Outside this experiment"),
        };
        let (read_state, satisfied_state) = if state == "unavailable" {
            (
                SkillReadState::Unavailable.as_str(),
                SkillSatisfiedState::Unknown.as_str(),
            )
        } else {
            let (r, s) = observed
                .get(name.as_str())
                .copied()
                .unwrap_or((SkillReadState::Unobserved, SkillSatisfiedState::Unknown));
            (r.as_str(), s.as_str())
        };
        inventory.insert(
            name.clone(),
            json!({
                "name":name, "state":state, "check":reason, "revision":revision,
                "read":read_state, "satisfiedState":satisfied_state,
                "delivery":if eligible && state != "unavailable" {path} else {"unavailable"},
                "reason":explanation
            }),
        );
    }
    for (name, check) in required {
        inventory.entry(name.to_owned()).or_insert_with(|| {
            json!({
                "name":name,"state":"unavailable","check":check,"revision":null,
                "read":SkillReadState::Unavailable.as_str(),
                "satisfiedState":SkillSatisfiedState::Unknown.as_str(),
                "delivery":"unavailable","reason":"Missing from the active library"
            })
        });
    }
    json!({"profile":profile,"available":available,"delivery":path,"catalogCount":catalog.len(),
        "changedFileCount":paths.map(<[String]>::len),"changeChecks":changes,
        "skills":inventory.into_values().collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests;
