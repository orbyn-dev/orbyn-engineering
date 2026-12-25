//! Store-backed reader for [`Core::crew_outcome_digest`] (#4449).
//!
//! Reads persisted Crew tasks, merges, results, autopilot ledger events, and
//! answered questions from SQLite (zero new migrations), normalizes each task
//! into a [`CandidateOutcomeInput`], and delegates to [`aggregate_outcome_digest`].

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{CheckOutcome, CrewResult, ResultState};
use serde_json::Value;

use super::outcome_digest::{
    CandidateOutcomeInput, CandidateOutcomeState, OutcomeDigestReport, aggregate_outcome_digest,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{AutopilotEvent, MergeRecord};

/// All persisted `crew_tasks.state` values so no task is silently omitted from
/// the project denominator.
const ALL_CREW_TASK_STATES: [&str; 10] = [
    "briefed",
    "routed",
    "running",
    "verifying",
    "failed",
    "changed_approach",
    "needs_person",
    "passed",
    "stopped",
    "cancelled",
];

/// Autopilot ledger kinds relevant to human intervention or reversals.
///
/// `hold_used` is intentionally omitted: production emits `held -> approved_once -> hold_used`,
/// where `hold_used` is execution of the already-counted approval.
const DIGEST_EVENT_KINDS: [&str; 10] = [
    "held",
    "approved_once",
    "denied_by_person",
    "dismissed_by_person",
    "hold_ended",
    "person",
    "main_broken",
    "merge_waiting",
    "tripwire",
    "reverted",
];

const WAIT_INTERVENTION_KINDS: [&str; 4] = ["person", "main_broken", "merge_waiting", "tripwire"];

/// Maximum `IN (...)` batch size per SQLite query.
const SQL_IN_CHUNK: usize = 400;

pub(crate) fn parse_rfc3339_ms(text: &str) -> Option<i64> {
    let dt =
        time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(dt.unix_timestamp_nanos() / 1_000_000).ok()
}

/// Evaluates `merge.proof["task_checks"]`:
/// - `Some(false)` if any check outcome is `"fail"` or `"error"`.
/// - `Some(true)` only when non-empty and every outcome is `"pass"`.
/// - `None` (`Unknown`) when empty, `"skipped"`, or any unrecognized outcome appears.
pub(crate) fn merge_checks_outcome(merge: &MergeRecord) -> Option<bool> {
    let outcomes: Vec<&str> = merge
        .proof
        .get("task_checks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|check| check.get("outcome").and_then(Value::as_str))
        .collect();
    if outcomes.is_empty() {
        return None;
    }
    if outcomes
        .iter()
        .any(|outcome| matches!(*outcome, "fail" | "error"))
    {
        return Some(false);
    }
    if outcomes.iter().all(|outcome| *outcome == "pass") {
        Some(true)
    } else {
        None
    }
}

fn result_checks_passed(result: &CrewResult) -> bool {
    !result.checks.is_empty()
        && result
            .checks
            .iter()
            .all(|check| check.outcome == CheckOutcome::Pass)
}

fn has_unverified_caveats(merge: Option<&MergeRecord>, final_result: Option<&CrewResult>) -> bool {
    let merge_caveats = merge
        .and_then(|m| m.not_verified.as_array())
        .is_some_and(|items| !items.is_empty());
    let result_caveats = final_result.is_some_and(|r| !r.not_verified.is_empty());
    merge_caveats || result_caveats
}

fn extract_merge_cost_and_tokens(merge: &MergeRecord) -> (Option<u64>, Option<u64>) {
    let Some(cost) = merge.proof.get("cost").and_then(Value::as_object) else {
        return (None, None);
    };
    let micros = cost.get("cost_micros").and_then(Value::as_u64);
    let tokens_in = cost.get("tokens_in").and_then(Value::as_u64);
    let tokens_out = cost.get("tokens_out").and_then(Value::as_u64);
    let tokens = match (tokens_in, tokens_out) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        (Some(i), None) => Some(i),
        (None, Some(o)) => Some(o),
        (None, None) => None,
    };
    (micros, tokens)
}

fn extract_result_cost_and_tokens(result: &CrewResult) -> (Option<u64>, Option<u64>) {
    let micros = result.usage.cost_micros;
    let tokens = match (result.usage.tokens_in, result.usage.tokens_out) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        (Some(i), None) => Some(i),
        (None, Some(o)) => Some(o),
        (None, None) => None,
    };
    (micros, tokens)
}

pub(crate) fn classify_task_outcome(
    task_state: &str,
    merge: Option<&MergeRecord>,
    final_result: Option<&CrewResult>,
) -> CandidateOutcomeState {
    if task_state == "cancelled" || final_result.is_some_and(|r| r.state == ResultState::Cancelled)
    {
        return CandidateOutcomeState::Cancelled;
    }

    let watch_broken = merge.is_some_and(|m| m.watch == "broken");
    if watch_broken
        || matches!(task_state, "failed" | "stopped")
        || final_result
            .is_some_and(|r| matches!(r.state, ResultState::Failed | ResultState::Stopped))
        || merge.and_then(merge_checks_outcome) == Some(false)
    {
        return CandidateOutcomeState::Failed;
    }

    let merge_verified = merge.and_then(merge_checks_outcome) == Some(true);
    let result_verified =
        final_result.is_some_and(|r| r.state == ResultState::Passed && result_checks_passed(r));
    if merge_verified || (task_state == "passed" && result_verified) {
        return CandidateOutcomeState::Verified;
    }

    CandidateOutcomeState::Unknown
}

fn is_non_human_hold_end(event: &AutopilotEvent) -> bool {
    let decided_by = event.body.get("decided_by").and_then(Value::as_str);
    let why = event.body.get("why").and_then(Value::as_str);
    decided_by == Some("autopilot") || matches!(why, Some("expired" | "task_ended"))
}

fn is_hard_rule_denial(event: &AutopilotEvent) -> bool {
    event.body.get("decided_by").and_then(Value::as_str) == Some("hard_rule")
}

/// Computes `(intervention_count, intervention_ms, intervention_reasons)` from
/// persisted autopilot ledger events and answered-question state.
///
/// - Pairs concurrent holds by `event.body["hold"]` (falling back to a synthetic key).
/// - Excludes `hold_used`, non-human `hold_ended` expirations/stops, and `hard_rule` denials.
pub(crate) fn compute_interventions(
    events: &[AutopilotEvent],
    answered_question: bool,
) -> (u64, u64, BTreeMap<String, u64>) {
    let mut count = 0u64;
    let mut duration_ms = 0u64;
    let mut reasons: BTreeMap<String, u64> = BTreeMap::new();
    let mut open_holds: BTreeMap<String, Option<i64>> = BTreeMap::new();
    let mut anon_seq = 0u64;

    for event in events {
        let kind = event.kind.as_str();
        let hold_key = event
            .body
            .get("hold")
            .and_then(Value::as_str)
            .map(str::to_owned);

        match kind {
            "held" => {
                let key = hold_key.unwrap_or_else(|| {
                    anon_seq += 1;
                    format!("__anon_{anon_seq}")
                });
                open_holds.insert(key, parse_rfc3339_ms(&event.at));
            }
            "hold_used" => {}
            "hold_ended" => {
                if let Some(key) = hold_key {
                    open_holds.remove(&key);
                } else if let Some(first_key) = open_holds.keys().next().cloned() {
                    open_holds.remove(&first_key);
                }
                if !is_non_human_hold_end(event) {
                    count = count.saturating_add(1);
                    *reasons.entry(kind.to_owned()).or_insert(0) += 1;
                }
            }
            "approved_once" | "denied_by_person" | "dismissed_by_person" => {
                let paired_start = if let Some(key) = hold_key {
                    open_holds.remove(&key).flatten()
                } else if let Some(first_key) = open_holds.keys().next().cloned() {
                    open_holds.remove(&first_key).flatten()
                } else {
                    None
                };

                if kind == "denied_by_person" && is_hard_rule_denial(event) {
                    continue;
                }

                count = count.saturating_add(1);
                *reasons.entry(kind.to_owned()).or_insert(0) += 1;

                if let (Some(start_ms), Some(end_ms)) = (paired_start, parse_rfc3339_ms(&event.at))
                    && end_ms >= start_ms
                {
                    let elapsed = i128::from(end_ms) - i128::from(start_ms);
                    duration_ms = duration_ms.saturating_add(u64::try_from(elapsed).unwrap_or(0));
                }
            }
            k if WAIT_INTERVENTION_KINDS.contains(&k) => {
                count = count.saturating_add(1);
                *reasons.entry(k.to_owned()).or_insert(0) += 1;
            }
            _ => {}
        }
    }

    if answered_question {
        count = count.saturating_add(1);
        *reasons.entry("question_answered".into()).or_insert(0) += 1;
    }

    (count, duration_ms, reasons)
}

impl Core {
    /// Computes the deterministic outcome, intervention, and cost digest for a
    /// trusted project over `[window_start_ms, window_end_ms)` directly from
    /// persisted SQLite records (zero LLM calls, zero new migrations).
    pub fn crew_outcome_digest(
        &self,
        project_id: &str,
        window_start_ms: i64,
        window_end_ms: i64,
    ) -> Result<OutcomeDigestReport> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        if window_end_ms < window_start_ms {
            return Err(CoreError::Invalid(
                "window_end_ms must be greater than or equal to window_start_ms".into(),
            ));
        }

        let tasks =
            self.store
                .crew_tasks_in_states(&ALL_CREW_TASK_STATES, None, Some(project_id))?;

        let mut merges_by_task: BTreeMap<String, MergeRecord> = BTreeMap::new();
        for merge in self.store.crew_merges_of_project(project_id)? {
            merges_by_task.insert(merge.task_id.clone(), merge);
        }

        // Filter to in-window tasks before loading per-task results and ledger events.
        let mut window_tasks = Vec::new();
        for entry in tasks {
            let task = entry.task;
            let merge = merges_by_task.get(&task.id);
            let parsed_created = parse_rfc3339_ms(&task.created_at);
            let parsed_updated = parse_rfc3339_ms(&task.updated_at);
            let (completed_at_ms, timestamp_invalid) = if let Some(m) = merge {
                (m.merged_unix.saturating_mul(1000), parsed_created.is_none())
            } else if let Some(updated_ms) = parsed_updated {
                (updated_ms, parsed_created.is_none())
            } else if let Some(created_ms) = parsed_created {
                (created_ms, true)
            } else {
                (0, true)
            };

            if completed_at_ms >= window_start_ms && completed_at_ms < window_end_ms {
                window_tasks.push((task, parsed_created, completed_at_ms, timestamp_invalid));
            }
        }

        let task_ids: Vec<String> = window_tasks.iter().map(|(t, ..)| t.id.clone()).collect();
        let mut events_by_task: BTreeMap<String, Vec<AutopilotEvent>> = BTreeMap::new();
        let mut answered_tasks: BTreeSet<String> = BTreeSet::new();
        for chunk in task_ids.chunks(SQL_IN_CHUNK) {
            for (tid, evs) in self
                .store
                .crew_autopilot_events_of_tasks(chunk, &DIGEST_EVENT_KINDS)?
            {
                events_by_task.entry(tid).or_default().extend(evs);
            }
            answered_tasks.extend(self.store.crew_answered_question_tasks(chunk)?);
        }

        let batch = self.store.crew_flow_batch(
            task_ids.iter().map(String::as_str),
            crate::store::CrewRead::Results,
        )?;
        let mut candidates = Vec::with_capacity(window_tasks.len());
        for (task, parsed_created, completed_at_ms, timestamp_invalid) in window_tasks {
            let merge = merges_by_task.get(&task.id);
            let results = &batch.get(&task.id)?.results;
            let final_result = results
                .iter()
                .rev()
                .find(|r| r.r#final)
                .or_else(|| results.last());
            let events = events_by_task
                .get(&task.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);

            let outcome_state = classify_task_outcome(&task.state, merge, final_result);
            let reverted = merge
                .is_some_and(|m| m.review_state == "reverted" || m.reverted_commit.is_some())
                || events.iter().any(|e| e.kind == "reverted");

            let proof_ref = merge
                .and_then(|m| {
                    let commit = m.merge_commit.trim();
                    (!commit.is_empty()).then(|| format!("merge:{commit}"))
                })
                .or_else(|| final_result.map(|r| format!("result:{}", r.id.as_str())));

            // Clamp sub-second truncation when `merged_unix` (seconds) falls in the same
            // second as `task.created_at` (millisecond RFC3339).
            let started_at_ms = match (merge.is_some(), parsed_created) {
                (true, Some(start))
                    if completed_at_ms < start
                        && (i128::from(start) - i128::from(completed_at_ms)) < 1_000 =>
                {
                    Some(completed_at_ms)
                }
                (_, start) => start,
            };

            let (merge_cost, merge_tokens) = merge
                .map(extract_merge_cost_and_tokens)
                .unwrap_or((None, None));
            let (result_cost, result_tokens) = final_result
                .map(extract_result_cost_and_tokens)
                .unwrap_or((None, None));
            let cost_micros = merge_cost.or(result_cost);
            let tokens_total = merge_tokens.or(result_tokens);
            let billing_unit = merge
                .map(|m| m.engine.trim())
                .filter(|e| !e.is_empty())
                .map(str::to_owned)
                .or_else(|| final_result.map(|r| r.author.engine.as_str().to_owned()));

            let (intervention_count, intervention_ms, intervention_reasons) =
                compute_interventions(events, answered_tasks.contains(&task.id));

            candidates.push(CandidateOutcomeInput {
                candidate_id: task.id,
                started_at_ms,
                completed_at_ms,
                outcome_state,
                proof_ref,
                reverted,
                intervention_count,
                intervention_ms,
                intervention_reasons,
                cost_micros,
                billing_unit,
                tokens_total,
                has_unverified_caveats: has_unverified_caveats(merge, final_result),
                timestamp_invalid,
            });
        }

        aggregate_outcome_digest(project_id, window_start_ms, window_end_ms, &candidates)
    }
}
