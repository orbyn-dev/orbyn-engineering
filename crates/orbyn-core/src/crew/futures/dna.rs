//! Project-local guidance inventory. Mappings are reviewed code. Skill prose is never executed.
use std::collections::BTreeMap;

use orbyn_contracts::{
    ChangeStatus, FuturesOperation, SkillDelivery, SkillReadState, SkillSatisfiedState,
};
use serde_json::{Value, json};

use crate::{
    app::Core,
    tools::skills::{DEFAULT_PROFILE, SkillService},
};

/// Each obligation names the check that remains available without the skill.
pub(crate) fn obligations(operation: &FuturesOperation) -> Vec<(&'static str, &'static str)> {
    let mut rows = vec![
        ("orbyn-plan", "Identify the policy decision"),
        ("how", "Trace the saved state through restart"),
        ("language-best-practices", "Check the serialized setting"),
        ("orbyn-backend-design", "Compare persisted values"),
        ("tdd", "Replay the expected outcome"),
    ];
    match operation {
        FuturesOperation::Paradox { .. } => rows.extend([
            (
                "orbyn-data-migration",
                "Check whether older records retain intent",
            ),
            ("orbyn-ui-design", "Compare the two visible outcomes"),
            (
                "orbyn-webapp-testing",
                "Check the changed default after reload",
            ),
        ]),
        FuturesOperation::Rehearse { .. } => rows.extend([
            (
                "architect",
                "Compare both candidates under the same future change",
            ),
            (
                "orbyn-data-migration",
                "Check restoration after removing a lock",
            ),
        ]),
        FuturesOperation::Combine { .. } => rows.extend([
            ("orbyn-ui-design", "Compare the selected behaviors"),
            ("orbyn-modern-web", "Check the disconnected state"),
            (
                "orbyn-webapp-testing",
                "Replay every selected behavior together",
            ),
        ]),
        FuturesOperation::Stress { .. } => rows.extend([
            ("orbyn-modern-web", "Find the disconnected boundary"),
            ("orbyn-ci-design", "Reproduce the smallest failure twice"),
        ]),
    }
    rows
}

/// A thread can share its checkout with other work. Only enrich the guidance when
/// its own recorded edits are known, never from another thread's last commit.
pub(crate) fn changed_obligations(paths: &[String]) -> BTreeMap<&'static str, &'static str> {
    let mut rows = BTreeMap::new();
    for name in paths {
        let path = name.replace('\\', "/").to_ascii_lowercase();
        if path.ends_with(".md")
            || path.ends_with(".mdx")
            || path.starts_with("locales/")
            || path.contains("/locales/")
        {
            rows.insert(
                "orbyn-content-design",
                "Review the changed wording in context",
            );
        } else if path.ends_with(".sql")
            || path
                .split('/')
                .any(|part| matches!(part, "migrations" | "store" | "persistence"))
        {
            rows.insert(
                "orbyn-data-migration",
                "Replay an existing record after the storage change",
            );
            rows.insert(
                "orbyn-backend-design",
                "Check the updated write and read paths",
            );
        } else if path.ends_with(".tsx") || path.ends_with(".vue") || path.ends_with(".css") {
            rows.insert(
                "orbyn-ui-design",
                "Check the visible result in the changed view",
            );
            rows.insert(
                "orbyn-webapp-testing",
                "Reload the changed view and compare the result",
            );
        } else if path.starts_with(".github/workflows/") {
            rows.insert(
                "orbyn-ci-design",
                "Check that the affected job still selects the replay",
            );
        }
    }
    rows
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
