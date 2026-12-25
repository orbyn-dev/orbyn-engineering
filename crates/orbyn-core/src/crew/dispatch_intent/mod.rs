//! Order 4 Slice C: canonical dispatch intent, advisory overlap and read-only prior assignment.
//!
//! Only `crew_delegate` dispatches are keyed. The durable index is an idempotency mapping, not a
//! scheduler, task ledger or receipt; leases stay the write authority and overlap warnings never
//! block a dispatch.

use std::collections::BTreeSet;

use orbyn_contracts::{CrewBotConfig, CrewBotRole, CrewError, CrewGoal, ErrorCode};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::bot_drain::normalize_lease_path;
use crate::crew::workspace::worktree::parse_target_repo_slug;
use crate::util::sha256_hex;

/// Longest accepted explicit `dispatch_key`, in characters.
pub(crate) const MAX_DISPATCH_KEY_CHARS: usize = 128;

/// Closed refusal for a malformed or oversized `dispatch_key` (returned before any state change).
pub(crate) fn dispatch_key_invalid() -> CrewError {
    CrewError::new(
        ErrorCode::InvalidObject,
        "dispatch_key_invalid: dispatch_key must be 1-128 characters using only A-Z, a-z, 0-9, '.', '_', ':', '-' (one line, no secrets)",
    )
}

/// Closed retryable refusal when the dispatch reservation store cannot be read or written.
pub(crate) fn dispatch_store_unavailable() -> CrewError {
    CrewError::new(
        ErrorCode::InvalidObject,
        "dispatch_store_unavailable: the dispatch reservation store could not be reached; retry the call",
    )
}

/// Best-effort release of a reservation after a failed dispatch; the row is removed only when it
/// still maps to the task this call reserved. A failed release is logged; the next retransmission
/// treats the missing task as an orphan after the grace window.
pub(crate) fn release_dispatch(core: &Core, key: &str, task_id: &str) {
    if let Err(error) = core.store.release_crew_dispatch(key, task_id) {
        tracing::warn!(%error, "could not release Crew dispatch intent after failure");
    }
}

/// Validates the optional tool input `dispatch_key` without touching any state.
pub(crate) fn parse_dispatch_key(args: &Value) -> Result<Option<String>, CrewError> {
    match args.get("dispatch_key") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let valid_chars = raw.len() <= MAX_DISPATCH_KEY_CHARS * 4
                && raw.chars().count() <= MAX_DISPATCH_KEY_CHARS
                && !raw.is_empty()
                && raw
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
            if !valid_chars {
                return Err(dispatch_key_invalid());
            }
            Ok(Some(raw.clone()))
        }
        Some(_) => Err(dispatch_key_invalid()),
    }
}

fn canonical_target_repo(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(parse_target_repo_slug(raw).unwrap_or_else(|_| raw.to_owned()))
}

fn canonical_scope_paths(owned_paths: &[String], target_slug: Option<&str>) -> Vec<String> {
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for raw in owned_paths {
        let mut normalized = normalize_lease_path(raw);
        if let Some(slug) = target_slug {
            let prefix = format!("repo/{slug}");
            if normalized == prefix {
                normalized = "**".to_owned();
            } else if let Some(rest) = normalized.strip_prefix(&(prefix + "/")) {
                normalized = rest.to_owned();
            }
        }
        paths.insert(normalized);
    }
    paths.into_iter().collect()
}

fn role_slug(role: CrewBotRole) -> &'static str {
    match role {
        CrewBotRole::Builder => "builder",
        CrewBotRole::Reviewer => "reviewer",
        CrewBotRole::Designer => "designer",
        CrewBotRole::Tester => "tester",
        CrewBotRole::Researcher => "researcher",
        CrewBotRole::Architect => "architect",
        CrewBotRole::Custom => "custom",
    }
}

fn canonical(value: &Value) -> String {
    orbyn_contracts::canonical_json(value)
        .expect("dispatch intent canonical JSON inputs never contain floats")
}

/// Inputs to the deterministic canonical dispatch key (`schema: 1`).
pub(crate) struct DispatchKeyInputs<'a> {
    pub project_id: &'a str,
    pub thread_id: &'a str,
    pub goal_id: Option<&'a str>,
    pub goal_revision: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub bot: &'a CrewBotConfig,
    pub prompt: &'a str,
    pub owned_paths: &'a [String],
    pub parallel: bool,
    pub target_repo: Option<&'a str>,
    pub history_run_ids: &'a [String],
    pub run_id: &'a str,
    pub dispatch_key: Option<&'a str>,
}

/// Derives the closed canonical dispatch key. Same intent -> same key; a new attempt identity
/// (explicit key or a different run/args) -> a new key.
pub(crate) fn dispatch_intent_key(inputs: &DispatchKeyInputs<'_>) -> String {
    let target_slug = canonical_target_repo(inputs.target_repo);
    let scope_paths = canonical_scope_paths(inputs.owned_paths, target_slug.as_deref());
    let worktree_mode = if inputs.parallel {
        "parallel"
    } else if inputs.bot.worktree_isolated {
        "isolated"
    } else {
        "shared"
    };
    let scope_digest = sha256_hex(
        canonical(&json!({
            "owned_paths": &scope_paths,
            "target_repo": &target_slug,
            "worktree_mode": worktree_mode,
        }))
        .as_bytes(),
    );
    let input_digest = sha256_hex(
        canonical(&json!({
            "bot_id": &inputs.bot.id,
            "prompt": inputs.prompt,
            "history_run_ids": inputs.history_run_ids,
            "attachment_digests": [],
        }))
        .as_bytes(),
    );
    let work_item = match inputs.step_id.filter(|s| !s.is_empty()) {
        Some(step) => format!("step:{step}"),
        None => format!("task:{}:{}", role_slug(inputs.bot.role), inputs.bot.id),
    };
    let attempt_identity = match inputs.dispatch_key {
        Some(key) => key.to_owned(),
        None => {
            let args_digest = sha256_hex(
                canonical(&json!({
                    "bot_id": &inputs.bot.id,
                    "prompt": inputs.prompt,
                    "owned_paths": &scope_paths,
                    "parallel": inputs.parallel,
                    "target_repo": &target_slug,
                    "history_run_ids": inputs.history_run_ids,
                    "goal_id": inputs.goal_id,
                    "step_id": inputs.step_id,
                }))
                .as_bytes(),
            );
            format!("run:{}:{args_digest}", inputs.run_id)
        }
    };
    let intent = json!({
        "schema": 1,
        "project_id": inputs.project_id,
        "thread_id": inputs.thread_id,
        "goal_id": inputs.goal_id,
        "goal_revision": inputs.goal_revision,
        "work_item": work_item,
        "scope_digest": scope_digest,
        "input_digest": input_digest,
        "attempt_identity": attempt_identity,
    });
    sha256_hex(format!("crew-dispatch:v1\n{}", canonical(&intent)).as_bytes())
}

/// Deterministic digest of the goal identity, canonical plan and baseline head (clocks excluded).
pub(crate) fn goal_revision_digest(goal: &CrewGoal) -> String {
    sha256_hex(
        canonical(&json!({
            "goal_id": &goal.id,
            "plan": &goal.plan,
            "baseline_head": &goal.baseline_head,
        }))
        .as_bytes(),
    )
}

/// Reads and hashes the current goal revision for `goal_id`, if that goal exists.
pub(crate) fn current_goal_revision(
    core: &Core,
    thread_id: &str,
    goal_id: &str,
) -> Result<Option<String>, CrewError> {
    match core.store.crew_goal(thread_id) {
        Ok(Some(goal)) if goal.id == goal_id => Ok(Some(goal_revision_digest(&goal))),
        Ok(_) => Ok(None),
        Err(error) => {
            tracing::warn!(%error, %thread_id, "could not read Crew goal for dispatch key");
            Err(dispatch_store_unavailable())
        }
    }
}

mod overlap;
mod prior;
mod reservation;

pub(crate) use overlap::*;
pub(crate) use reservation::existing_or_recover_dispatch;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "dispatch intent canonical JSON inputs never contain floats")]
    fn canonical_fails_fast_on_float_values() {
        let _ = canonical(&json!({ "ratio": 1.5 }));
    }
}
