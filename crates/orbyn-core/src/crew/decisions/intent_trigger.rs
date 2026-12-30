//! Autonomous read-only trigger adapter for Architectural Intent Debugger reevaluation.
//! Detects dependency, manifest, contract, doc/constraint, and decision-linked path changes
//! and produces bounded, non-mutating `IntentDebugRequest`s without altering stored decisions.

use orbyn_contracts::{
    CrewDecision, DecisionLifecycleState, DecisionScopeKind, IntentDebugRequest,
};

pub const MAX_TRIGGER_CHANGED_PATHS: usize = 256;
pub const MAX_TRIGGER_REQUESTS: usize = 16;
pub const MAX_TRIGGER_MATCHED_PATHS: usize = 16;

const MANIFEST_FILE_NAMES: &[&str] = &[
    "cargo.toml",
    "cargo.lock",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "pyproject.toml",
    "go.mod",
    "go.sum",
];

/// Bounded read-only reevaluation request produced when changed paths affect a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentDebugTriggerMatch {
    pub decision_id: String,
    pub matched_paths: Vec<String>,
    pub trigger_reasons: Vec<String>,
    pub read_only: bool,
    pub request: IntentDebugRequest,
}

fn file_name(norm_path: &str) -> &str {
    norm_path
        .rsplit_once('/')
        .map_or(norm_path, |(_, tail)| tail)
}

fn is_manifest_path(norm_path: &str) -> bool {
    MANIFEST_FILE_NAMES.contains(&file_name(norm_path))
}

fn is_contract_path(norm_path: &str) -> bool {
    norm_path == "orbyn-contracts"
        || norm_path.starts_with("orbyn-contracts/")
        || norm_path.contains("/orbyn-contracts/")
}

fn is_docs_or_constraint_path(norm_path: &str) -> bool {
    norm_path.starts_with("docs/") || norm_path.contains("/docs/")
}

fn push_unique(list: &mut Vec<String>, value: String, cap: usize) {
    if list.len() < cap && !list.iter().any(|existing| existing == &value) {
        list.push(value);
    }
}

/// Detects dependency/manifest/contract/constraint/linked-path changes and yields bounded
/// read-only `IntentDebugRequest`s for matching active decisions.
pub fn match_intent_debug_trigger(
    changed_paths: &[String],
    affected_decisions: &[CrewDecision],
) -> Vec<IntentDebugTriggerMatch> {
    if changed_paths.is_empty() || affected_decisions.is_empty() {
        return Vec::new();
    }

    let normalized_inputs: Vec<(&str, String)> = changed_paths
        .iter()
        .take(MAX_TRIGGER_CHANGED_PATHS)
        .filter_map(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                return None;
            }
            let norm = super::normalize_path(trimmed);
            (!norm.is_empty()).then_some((trimmed, norm))
        })
        .collect();
    if normalized_inputs.is_empty() {
        return Vec::new();
    }

    let mut ranked: Vec<(bool, IntentDebugTriggerMatch)> = Vec::new();

    for decision in affected_decisions {
        if decision.deleted_at.is_some() {
            continue;
        }
        let Some(version) = decision.current_version.as_ref() else {
            continue;
        };
        if version.lifecycle_state == DecisionLifecycleState::Superseded {
            continue;
        }

        let mut direct_match = false;
        let mut matched_paths = Vec::new();
        let mut trigger_reasons = Vec::new();
        let source_ref_norm = version
            .source_ref_id
            .as_deref()
            .map(super::normalize_path)
            .filter(|s| !s.is_empty());

        for (raw, norm) in &normalized_inputs {
            let mut matched_this_path = false;
            let manifest = is_manifest_path(norm);
            let contract = is_contract_path(norm);
            let docs = is_docs_or_constraint_path(norm);

            for scope in &version.scopes {
                match scope.scope_kind {
                    DecisionScopeKind::RepoPath => {
                        let target = super::normalize_path(&scope.scope_value);
                        if !target.is_empty() && &target == norm {
                            direct_match = true;
                            matched_this_path = true;
                            push_unique(&mut trigger_reasons, "decision_linked_path".into(), 8);
                        }
                    }
                    DecisionScopeKind::PathGlob => {
                        if super::glob_matches(&scope.scope_value, norm) {
                            direct_match = true;
                            matched_this_path = true;
                            push_unique(&mut trigger_reasons, "decision_linked_glob".into(), 8);
                        }
                    }
                    DecisionScopeKind::Dependency => {
                        let dep = scope.scope_value.trim().to_ascii_lowercase();
                        if !dep.is_empty() && (manifest || norm.contains(&dep)) {
                            direct_match = true;
                            matched_this_path = true;
                            push_unique(&mut trigger_reasons, "dependency_scope".into(), 8);
                        }
                    }
                    _ => {}
                }
            }

            if let Some(ref_norm) = &source_ref_norm
                && (ref_norm == norm
                    || norm
                        .strip_suffix(ref_norm.as_str())
                        .is_some_and(|p| p.ends_with('/')))
            {
                direct_match = true;
                matched_this_path = true;
                push_unique(&mut trigger_reasons, "decision_source_ref".into(), 8);
            }

            if manifest {
                matched_this_path = true;
                push_unique(&mut trigger_reasons, "manifest_change".into(), 8);
            }
            if contract {
                matched_this_path = true;
                push_unique(&mut trigger_reasons, "contract_change".into(), 8);
            }
            if docs {
                matched_this_path = true;
                push_unique(&mut trigger_reasons, "docs_or_constraint_change".into(), 8);
            }

            if matched_this_path {
                push_unique(
                    &mut matched_paths,
                    (*raw).to_owned(),
                    MAX_TRIGGER_MATCHED_PATHS,
                );
            }
        }

        if matched_paths.is_empty() {
            continue;
        }

        let target_revision = {
            let rev = version.origin_revision.trim();
            (!rev.is_empty()).then(|| rev.to_owned())
        };
        ranked.push((
            direct_match,
            IntentDebugTriggerMatch {
                decision_id: decision.id.clone(),
                matched_paths,
                trigger_reasons,
                read_only: true,
                request: IntentDebugRequest {
                    decision_id: Some(decision.id.clone()),
                    target_revision,
                    premises: Vec::new(),
                    consumer_obligations: Vec::new(),
                    observations: Vec::new(),
                },
            },
        ));
    }

    ranked.sort_by_key(|(direct, _)| !*direct);
    ranked
        .into_iter()
        .take(MAX_TRIGGER_REQUESTS)
        .map(|(_, item)| item)
        .collect()
}
