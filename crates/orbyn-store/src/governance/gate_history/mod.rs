//! Read-only query for standalone review gate history (`t-gate-log`, `GET /api/gate/history`).
//!
//! Reads existing Crew and thread tables (`crew_gates`, `crew_tasks`, `crew_briefs`, `crew_runs`,
//! `crew_evidence`, `threads`, `crew_merge_queue`) with zero schema migrations.

use std::collections::BTreeSet;

use orbyn_contracts::{
    Gate, GateDecision, GateHistoryCounts, GateHistoryEntry, GateHistoryErrorNotice,
    GateHistoryOutcome, GateHistorySummary,
};

use crate::Store;
use crate::error::Result;
use crate::util::parse_time;

mod parse;
mod queries;
#[cfg(test)]
mod tests_errors;
#[cfg(test)]
mod tests_gate;

use parse::{
    non_empty, read_brief_outcome, read_gate, read_result_summary, resolve_branch,
    resolve_error_evidence, resolve_gate_evidence, resolve_gate_outcome, resolve_thread_id,
    resolve_title,
};
use queries::{load_error_task_rows, load_evidence_for_tasks, load_gate_rows};

const WINDOW_SECS: i64 = 7 * 86_400;
const EVIDENCE_CHUNK: usize = 500;

pub struct StoredGateHistoryItem {
    pub crew_id: String,
    pub entry: GateHistoryEntry,
}

/// Complete 7-day gate history payload returned by the store before Core scrubbing.
pub struct StoredGateHistory {
    pub period_label: String,
    pub counts: GateHistoryCounts,
    pub items: Vec<StoredGateHistoryItem>,
    pub error_notice: Option<GateHistoryErrorNotice>,
}

struct ParsedGate {
    rowid: i64,
    crew_id: String,
    gate: Gate,
    created_at_unix: i64,
    title: String,
    branch: String,
    thread_id: Option<String>,
}

struct ParsedErrorTask {
    rowid: i64,
    task_id: String,
    crew_id: String,
    fallback_unix: Option<i64>,
    title: String,
    branch: String,
    thread_id: Option<String>,
    worker_run_error: Option<String>,
    result_summary: Option<String>,
}

struct SortableEntry {
    order: (i64, u8, i64),
    item: StoredGateHistoryItem,
}

impl Store {
    /// Review gate history over the last 7 days, newest first, bounded by `limit`.
    pub fn gate_history(&self, now_unix: i64, limit: usize) -> Result<GateHistorySummary> {
        let stored = self.gate_history_records(now_unix, limit)?;
        Ok(GateHistorySummary {
            period_label: stored.period_label,
            counts: stored.counts,
            entries: stored.items.into_iter().map(|item| item.entry).collect(),
            error_notice: stored.error_notice,
        })
    }

    /// Review gate history with per-entry `crew_id` metadata for Core scrubbing.
    pub fn gate_history_records(&self, now_unix: i64, limit: usize) -> Result<StoredGateHistory> {
        let cutoff_unix = now_unix.saturating_sub(WINDOW_SECS);
        let conn = self.reader();

        let raw_gates = load_gate_rows(&conn)?;
        let raw_errors = load_error_task_rows(&conn)?;

        let mut parsed_gates = Vec::with_capacity(raw_gates.len());
        let mut task_ids = BTreeSet::new();

        for row in raw_gates {
            let gate = read_gate(&row.gate_body)?;
            if gate.decision == GateDecision::Unconfirmed {
                continue;
            }
            let Some(created_at_unix) = parse_time(gate.created_at.as_str())
                .or_else(|| parse_time(&row.task_updated_at))
                .or_else(|| parse_time(&row.task_created_at))
            else {
                continue;
            };
            if created_at_unix < cutoff_unix {
                continue;
            }
            let brief_outcome = read_brief_outcome(row.brief_body.as_deref())?;
            let title = resolve_title(
                brief_outcome.as_deref(),
                row.wt_title.as_deref(),
                row.lt_title.as_deref(),
                &row.task_id,
            );
            let branch = resolve_branch(
                row.wt_branch.as_deref(),
                row.lt_branch.as_deref(),
                row.mq_branch.as_deref(),
            );
            let thread_id = resolve_thread_id(
                row.worker_thread_id.as_deref(),
                row.lead_thread_id.as_deref(),
            );
            task_ids.insert(row.task_id);
            parsed_gates.push(ParsedGate {
                rowid: row.rowid,
                crew_id: row.crew_id,
                gate,
                created_at_unix,
                title,
                branch,
                thread_id,
            });
        }

        let mut parsed_errors = Vec::with_capacity(raw_errors.len());
        for row in raw_errors {
            let fallback_unix =
                parse_time(&row.task_updated_at).or_else(|| parse_time(&row.task_created_at));
            let brief_outcome = read_brief_outcome(row.brief_body.as_deref())?;
            let title = resolve_title(
                brief_outcome.as_deref(),
                row.wt_title.as_deref(),
                row.lt_title.as_deref(),
                &row.task_id,
            );
            let branch = resolve_branch(
                row.wt_branch.as_deref(),
                row.lt_branch.as_deref(),
                row.mq_branch.as_deref(),
            );
            let thread_id = resolve_thread_id(
                row.worker_thread_id.as_deref(),
                row.lead_thread_id.as_deref(),
            );
            let result_summary = read_result_summary(row.result_body.as_deref())?;
            task_ids.insert(row.task_id.clone());
            parsed_errors.push(ParsedErrorTask {
                rowid: row.rowid,
                task_id: row.task_id,
                crew_id: row.crew_id,
                fallback_unix,
                title,
                branch,
                thread_id,
                worker_run_error: non_empty(row.worker_run_error.as_deref()),
                result_summary,
            });
        }

        let evidence = load_evidence_for_tasks(&conn, &task_ids)?;

        let mut items = Vec::with_capacity(parsed_gates.len() + parsed_errors.len());

        for gate in parsed_gates {
            let Some(outcome) = resolve_gate_outcome(&gate.gate, &evidence.by_id) else {
                continue;
            };
            let (exit_code, log) = resolve_gate_evidence(&gate.gate, outcome, &evidence.by_id);
            let id = gate.gate.id.as_str().to_owned();
            items.push(SortableEntry {
                order: (gate.created_at_unix, 1, gate.rowid),
                item: StoredGateHistoryItem {
                    crew_id: gate.crew_id,
                    entry: GateHistoryEntry {
                        id,
                        title: gate.title,
                        branch: gate.branch,
                        created_at_unix: gate.created_at_unix,
                        outcome,
                        exit_code,
                        log,
                        thread_id: gate.thread_id,
                    },
                },
            });
        }

        for err_task in parsed_errors {
            let (ev_unix, exit_code, ev_log) =
                resolve_error_evidence(&err_task.task_id, &evidence.by_task);
            let Some(created_at_unix) = ev_unix.or(err_task.fallback_unix) else {
                continue;
            };
            if created_at_unix < cutoff_unix {
                continue;
            }
            let log = ev_log
                .or(err_task.worker_run_error)
                .or(err_task.result_summary);
            items.push(SortableEntry {
                order: (created_at_unix, 0, err_task.rowid),
                item: StoredGateHistoryItem {
                    crew_id: err_task.crew_id,
                    entry: GateHistoryEntry {
                        id: format!("error:{}", err_task.task_id),
                        title: err_task.title,
                        branch: err_task.branch,
                        created_at_unix,
                        outcome: GateHistoryOutcome::Error,
                        exit_code,
                        log,
                        thread_id: err_task.thread_id,
                    },
                },
            });
        }

        items.sort_by_key(|a| std::cmp::Reverse(a.order));

        let mut passed = 0u32;
        let mut blocked = 0u32;
        let mut overridden = 0u32;
        let mut error_count = 0usize;
        for sortable in &items {
            match sortable.item.entry.outcome {
                GateHistoryOutcome::Passed => passed = passed.saturating_add(1),
                GateHistoryOutcome::Blocked => blocked = blocked.saturating_add(1),
                GateHistoryOutcome::Overridden => overridden = overridden.saturating_add(1),
                GateHistoryOutcome::Error => error_count = error_count.saturating_add(1),
            }
        }

        let kept: Vec<StoredGateHistoryItem> = items
            .into_iter()
            .take(limit)
            .map(|sortable| sortable.item)
            .collect();

        let error_notice = if error_count == 1 {
            Some(GateHistoryErrorNotice {
                message: "One review couldn’t run because the engine or check stopped with an error. Check Providers if your model is signed out.".to_owned(),
                can_open_providers: true,
            })
        } else if error_count > 1 {
            Some(GateHistoryErrorNotice {
                message: format!(
                    "{error_count} reviews couldn’t run because an engine or check stopped with an error. Check Providers if your model is signed out."
                ),
                can_open_providers: true,
            })
        } else {
            None
        };

        let reviews = passed.saturating_add(blocked).saturating_add(overridden);

        Ok(StoredGateHistory {
            period_label: "Last 7 days".to_owned(),
            counts: GateHistoryCounts {
                reviews,
                passed,
                blocked,
                overridden,
            },
            items: kept,
            error_notice,
        })
    }
}
