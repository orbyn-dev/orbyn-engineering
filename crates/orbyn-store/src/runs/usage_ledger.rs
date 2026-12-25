//! Request-level usage evidence: identity, canonical counters and reported cost.
//!
//! Rows are append-only and deduplicated by `request_key`, so a repeated final frame, a
//! reconnect or an imported history entry for the same request counts once. Aggregation
//! resolves cumulative snapshots (latest wins per session/attempt), replacement corrections
//! and context readings (never billable) without rewriting stored history.

use std::sync::atomic::Ordering;

use orbyn_contracts::ThreadEvent;
use rusqlite::{OptionalExtension, params};

use crate::Store;
use crate::db::events_batch::{UsageLedgerWrite, UsageSnapshotWrite, apply_usage, exec_if_valid};
use crate::error::{CoreError, Result};
use crate::runs::lifecycle::guard_active;
use crate::util::now;

/// A request-level usage event to record. Missing splits stay `None` (unknown), never zero.
#[derive(Clone, Debug)]
pub struct NewUsageRequest {
    pub request_key: String,
    pub workspace: Option<String>,
    pub account: String,
    pub harness: String,
    pub backend: Option<String>,
    pub endpoint: Option<String>,
    pub runtime_version: Option<String>,
    pub session: Option<String>,
    pub run: Option<String>,
    pub bot: Option<String>,
    pub attempt: u32,
    pub request_id: Option<String>,
    pub sequence: u32,
    pub at: String,
    pub day: String,
    pub evidence: String,
    pub activity: String,
    pub model: Option<String>,
    pub tier: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub reasoning_in_output: bool,
    pub total_tokens: Option<u64>,
    /// `increment`, `cumulative` or `replacement`.
    pub semantics: String,
    /// `billable` or `context`.
    pub operation: String,
    /// For `replacement`, the request key this row supersedes.
    pub replaces_key: Option<String>,
    pub reported_cost: Option<f64>,
    pub reported_currency: Option<String>,
    pub parent_key: Option<String>,
    /// `none`, `included_in_parent`, `includes_children`, `included_in_history` or `unreconciled`.
    pub overlap: String,
    pub raw_usage: Option<String>,
}

impl Default for NewUsageRequest {
    fn default() -> Self {
        Self {
            request_key: String::new(),
            workspace: None,
            account: String::new(),
            harness: String::new(),
            backend: None,
            endpoint: None,
            runtime_version: None,
            session: None,
            run: None,
            bot: None,
            attempt: 0,
            request_id: None,
            sequence: 0,
            at: String::new(),
            day: String::new(),
            evidence: String::new(),
            activity: "user".to_owned(),
            model: None,
            tier: "standard".to_owned(),
            input_tokens: None,
            output_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            prompt_tokens: None,
            reasoning_tokens: None,
            reasoning_in_output: true,
            total_tokens: None,
            semantics: "increment".to_owned(),
            operation: "billable".to_owned(),
            replaces_key: None,
            reported_cost: None,
            reported_currency: None,
            parent_key: None,
            overlap: "none".to_owned(),
            raw_usage: None,
        }
    }
}

/// One stored request-level usage row, before pricing and overlap resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredUsageRequest {
    pub id: i64,
    pub request_key: String,
    pub workspace: Option<String>,
    pub account: String,
    pub harness: String,
    pub backend: Option<String>,
    pub endpoint: Option<String>,
    pub runtime_version: Option<String>,
    pub session: Option<String>,
    pub run: Option<String>,
    pub bot: Option<String>,
    pub attempt: u32,
    pub request_id: Option<String>,
    pub sequence: u32,
    pub at: String,
    pub day: String,
    pub evidence: String,
    pub activity: String,
    pub model: Option<String>,
    pub tier: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub reasoning_in_output: bool,
    pub total_tokens: Option<u64>,
    pub semantics: String,
    pub operation: String,
    pub replaces_key: Option<String>,
    pub reported_cost: Option<f64>,
    pub reported_currency: Option<String>,
    pub parent_key: Option<String>,
    pub overlap: String,
    pub raw_usage: Option<String>,
    pub created_at: String,
}

/// The connection and resolved model captured when a run starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunUsageContext {
    pub model: Option<String>,
    pub backend: Option<String>,
    pub endpoint: Option<String>,
    pub runtime_version: Option<String>,
}

pub(super) const COLUMNS: &str = "id, request_key, workspace, account, harness, backend, endpoint, runtime_version, session, run, bot, attempt, request_id, sequence, at, day, evidence, activity, model, tier, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, prompt_tokens, reasoning_tokens, reasoning_in_output, total_tokens, semantics, operation, replaces_key, reported_cost, reported_currency, parent_key, overlap, raw_usage, created_at";

fn u64_from_i64(value: Option<i64>) -> Option<u64> {
    value.and_then(|count| u64::try_from(count).ok())
}

pub(super) fn row_to_request(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredUsageRequest> {
    Ok(StoredUsageRequest {
        id: row.get(0)?,
        request_key: row.get(1)?,
        workspace: row.get(2)?,
        account: row.get(3)?,
        harness: row.get(4)?,
        backend: row.get(5)?,
        endpoint: row.get(6)?,
        runtime_version: row.get(7)?,
        session: row.get(8)?,
        run: row.get(9)?,
        bot: row.get(10)?,
        attempt: u32::try_from(row.get::<_, i64>(11)?).unwrap_or(0),
        request_id: row.get(12)?,
        sequence: u32::try_from(row.get::<_, i64>(13)?).unwrap_or(0),
        at: row.get(14)?,
        day: row.get(15)?,
        evidence: row.get(16)?,
        activity: row.get(17)?,
        model: row.get(18)?,
        tier: row.get(19)?,
        input_tokens: u64_from_i64(row.get(20)?),
        output_tokens: u64_from_i64(row.get(21)?),
        cache_read_tokens: u64_from_i64(row.get(22)?),
        cache_write_tokens: u64_from_i64(row.get(23)?),
        prompt_tokens: u64_from_i64(row.get(24)?),
        reasoning_tokens: u64_from_i64(row.get(25)?),
        reasoning_in_output: row.get::<_, i64>(26)? != 0,
        total_tokens: u64_from_i64(row.get(27)?),
        semantics: row.get(28)?,
        operation: row.get(29)?,
        replaces_key: row.get(30)?,
        reported_cost: row.get(31)?,
        reported_currency: row.get(32)?,
        parent_key: row.get(33)?,
        overlap: row.get(34)?,
        raw_usage: row.get(35)?,
        created_at: row.get(36)?,
    })
}

fn opt_u64_to_i64(value: Option<u64>) -> Option<i64> {
    value.and_then(|count| i64::try_from(count).ok())
}

fn validate_req(r: &NewUsageRequest) -> Result<()> {
    if r.request_key.trim().is_empty() {
        return Err(CoreError::Invalid(
            "a usage request needs a request key".into(),
        ));
    }
    if r.account.trim().is_empty() || r.harness.trim().is_empty() {
        return Err(CoreError::Invalid(
            "a usage request needs an account and a harness".into(),
        ));
    }
    Ok(())
}

impl Store {
    /// Records one request-level usage event, returning `false` when deduplicated.
    pub fn record_usage_request(&self, request: &NewUsageRequest) -> Result<bool> {
        let empty = UsageSnapshotWrite::default();
        let (w, _) = self.usage_commit(None, Some(request), &empty, None, None)?;
        Ok(w == UsageLedgerWrite::Inserted)
    }

    /// Atomically checks `run_id`, records an optional savepoint-isolated usage row,
    /// applies matching snapshot updates, and emits an optional `usage` event.
    pub fn record_usage_and_emit(
        &self,
        run_id: &str,
        request: Option<&NewUsageRequest>,
        on_ins: &UsageSnapshotWrite<'_>,
        on_dup: Option<&UsageSnapshotWrite<'_>>,
        on_err: Option<&UsageSnapshotWrite<'_>>,
    ) -> Result<(UsageLedgerWrite, Option<ThreadEvent>)> {
        self.usage_commit(Some(run_id), request, on_ins, on_dup, on_err)
    }

    fn usage_commit(
        &self,
        run_id: Option<&str>,
        request: Option<&NewUsageRequest>,
        on_ins: &UsageSnapshotWrite<'_>,
        on_dup: Option<&UsageSnapshotWrite<'_>>,
        on_err: Option<&UsageSnapshotWrite<'_>>,
    ) -> Result<(UsageLedgerWrite, Option<ThreadEvent>)> {
        if request.is_none() && on_ins.is_noop() {
            return Ok((UsageLedgerWrite::Skipped, None));
        }
        if run_id.is_none()
            && let Some(r) = request
        {
            validate_req(r)?;
        }
        let out = self.commit(|tx, app| {
            let g = run_id
                .map(|id| guard_active(tx, &self.epoch, id))
                .transpose()?;
            let tid = g.as_ref().map(|g| g.thread_id.as_str());
            let Some(request) = request else {
                let ev = match tid.zip(run_id) {
                    Some((t, r)) if !on_ins.is_noop() => apply_usage(tx, app, t, r, on_ins)?,
                    _ => None,
                };
                return Ok((UsageLedgerWrite::Skipped, ev));
            };
            let created_at = now();
            let prune = self
                .usage_prune_count
                .load(Ordering::Relaxed)
                .is_multiple_of(64);
            if run_id.is_some() {
                tx.execute_batch("SAVEPOINT usage_ledger")?;
            }
            let changed = exec_if_valid(
                tx,
                validate_req(request),
                "INSERT OR IGNORE INTO usage_requests (
                    request_key, workspace, account, harness, backend, endpoint, runtime_version,
                    session, run, bot, attempt, request_id, sequence, at, day, evidence, activity,
                    model, tier, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                    prompt_tokens, reasoning_tokens, reasoning_in_output, total_tokens, semantics,
                    operation, replaces_key, reported_cost, reported_currency, parent_key, overlap,
                    raw_usage, created_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31,
                    ?32, ?33, ?34, ?35, ?36
                 )",
                params![
                    request.request_key,
                    request.workspace,
                    request.account,
                    request.harness,
                    request.backend,
                    request.endpoint,
                    request.runtime_version,
                    request.session,
                    request.run,
                    request.bot,
                    i64::from(request.attempt),
                    request.request_id,
                    i64::from(request.sequence),
                    request.at,
                    request.day,
                    request.evidence,
                    request.activity,
                    request.model,
                    request.tier,
                    opt_u64_to_i64(request.input_tokens),
                    opt_u64_to_i64(request.output_tokens),
                    opt_u64_to_i64(request.cache_read_tokens),
                    opt_u64_to_i64(request.cache_write_tokens),
                    opt_u64_to_i64(request.prompt_tokens),
                    opt_u64_to_i64(request.reasoning_tokens),
                    i64::from(request.reasoning_in_output),
                    opt_u64_to_i64(request.total_tokens),
                    request.semantics,
                    request.operation,
                    request.replaces_key,
                    request.reported_cost,
                    request.reported_currency,
                    request.parent_key,
                    request.overlap,
                    request.raw_usage,
                    created_at,
                ],
            );
            let res = changed.and_then(|c| {
                if c == 1 {
                    link_request_parents(tx, request)?;
                    if prune {
                        super::usage_retention::prune_expired_on_record(
                            tx,
                            &super::usage_retention::retention_cutoff(&created_at)?,
                        )?;
                    }
                }
                Ok(c == 1)
            });
            let (ledger, snap) = match res {
                Ok(ins) => {
                    if run_id.is_some() {
                        tx.execute_batch("RELEASE SAVEPOINT usage_ledger")?;
                    }
                    if ins {
                        (UsageLedgerWrite::Inserted, Some(on_ins))
                    } else {
                        (UsageLedgerWrite::Duplicate, on_dup)
                    }
                }
                Err(e) => {
                    let Some(rid) = run_id else {
                        return Err(e);
                    };
                    let _ = tx.execute_batch(
                        "ROLLBACK TO SAVEPOINT usage_ledger; RELEASE SAVEPOINT usage_ledger",
                    );
                    tracing::warn!(run_id = rid, error = %e, "usage ledger write failed");
                    (UsageLedgerWrite::Failed, on_err)
                }
            };
            let ev = match (tid.zip(run_id), snap) {
                (Some((t, r)), Some(s)) if !s.is_noop() => apply_usage(tx, app, t, r, s)?,
                _ => None,
            };
            Ok((ledger, ev))
        })?;
        if out.0 == UsageLedgerWrite::Inserted {
            self.usage_prune_count.fetch_add(1, Ordering::Relaxed);
        }
        Ok(out)
    }

    /// One request row by its key.
    pub fn usage_request(&self, request_key: &str) -> Result<Option<StoredUsageRequest>> {
        self.reader()
            .query_row(
                &format!("SELECT {COLUMNS} FROM usage_requests WHERE request_key = ?1"),
                [request_key],
                row_to_request,
            )
            .optional()
            .map_err(Into::into)
    }

    /// Records the model and backend captured when a run starts.
    pub fn record_run_usage_context(&self, run_id: &str, context: &RunUsageContext) -> Result<()> {
        let recorded_at = now();
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO run_usage_context (run_id, model, backend, endpoint, runtime_version, recorded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(run_id) DO UPDATE SET
                    model = excluded.model, backend = excluded.backend, endpoint = excluded.endpoint,
                    runtime_version = excluded.runtime_version, recorded_at = excluded.recorded_at",
                params![
                    run_id,
                    context.model,
                    context.backend,
                    context.endpoint,
                    context.runtime_version,
                    recorded_at,
                ],
            )?;
            Ok(())
        })
    }

    /// The captured model/backend for a run, when one was recorded.
    pub fn run_usage_context(&self, run_id: &str) -> Result<Option<RunUsageContext>> {
        self.reader()
            .query_row(
                "SELECT model, backend, endpoint, runtime_version FROM run_usage_context WHERE run_id = ?1",
                [run_id],
                |row| {
                    Ok(RunUsageContext {
                        model: row.get(0)?,
                        backend: row.get(1)?,
                        endpoint: row.get(2)?,
                        runtime_version: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// The engine session recorded on a run, so cumulative snapshots group by session even
    /// when the caller only holds the run id.
    pub fn run_usage_session(&self, run_id: &str) -> Result<Option<String>> {
        self.reader()
            .query_row(
                "SELECT engine_session FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(|value| value.flatten())
            .map_err(Into::into)
    }

    /// The latest billable request key recorded for a thread's runs, for linking a worker
    /// request under its parent thread.
    pub fn latest_usage_request_key_for_thread(&self, thread_id: &str) -> Result<Option<String>> {
        self.reader()
            .query_row(
                "SELECT u.request_key FROM usage_requests u JOIN runs r ON r.id = u.run
                 WHERE r.thread_id = ?1 AND u.operation = 'billable' ORDER BY u.id DESC LIMIT 1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }
}

/// Links a request recorded for a worker thread under its parent thread's request. The
/// worker's call stays counted on its own (a separate request, not included in the parent);
/// only the attribution link is filled, and an explicit `parent_key` is never overwritten.
fn link_request_parents(tx: &rusqlite::Transaction<'_>, request: &NewUsageRequest) -> Result<()> {
    if request.operation != "billable" {
        return Ok(());
    }
    let Some(run_id) = request.run.as_deref() else {
        return Ok(());
    };
    let row: Option<(String, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT r.thread_id, t.parent_thread_id, t.relation FROM runs r
             LEFT JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1",
            [run_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((thread_id, parent_thread_id, relation)) = row else {
        return Ok(());
    };
    let is_worker = matches!(relation.as_deref(), Some("subagent" | "crew_worker"));
    if request.parent_key.is_none()
        && is_worker
        && let Some(parent) = parent_thread_id.as_deref()
    {
        let parent_key: Option<String> = tx
            .query_row(
                "SELECT u.request_key FROM usage_requests u JOIN runs r ON r.id = u.run
                 WHERE r.thread_id = ?1 AND u.operation = 'billable' AND u.request_key != ?2
                 ORDER BY u.id DESC LIMIT 1",
                params![parent, request.request_key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(parent_key) = parent_key {
            tx.execute(
                "UPDATE usage_requests SET parent_key = ?2 WHERE request_key = ?1 AND parent_key IS NULL",
                params![request.request_key, parent_key],
            )?;
        }
    }
    // A parent request adopts workers recorded before it finished, so the link does not
    // depend on which side recorded its usage first.
    let mut statement = tx.prepare(
        "SELECT id FROM threads WHERE parent_thread_id = ?1 AND relation IN ('subagent', 'crew_worker')",
    )?;
    let children = statement
        .query_map([thread_id.as_str()], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    drop(statement);
    for child in children {
        tx.execute(
            "UPDATE usage_requests SET parent_key = ?2 WHERE parent_key IS NULL
             AND run IN (SELECT id FROM runs WHERE thread_id = ?1)",
            params![child, request.request_key],
        )?;
    }
    Ok(())
}

/// Resolves stored request rows into the rows that contribute to totals, without dropping
/// attribution-only rows from the result. Mirrors the SQL paged reader for tests.
#[cfg(test)]
pub fn resolve_effective(rows: Vec<StoredUsageRequest>) -> Vec<StoredUsageRequest> {
    use std::collections::{BTreeMap, BTreeSet};

    let replaced: BTreeSet<String> = rows
        .iter()
        .filter(|row| row.semantics == "replacement")
        .filter_map(|row| row.replaces_key.clone())
        .collect();
    // Keep session, run and row identities distinct even when their values coincide.
    let mut cumulative: BTreeMap<(String, String, String, u32, String), usize> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.semantics != "cumulative" {
            continue;
        }
        let key = (
            row.account.clone(),
            row.harness.clone(),
            match (row.session.as_deref(), row.run.as_deref()) {
                (Some(session), _) if !session.trim().is_empty() => format!("session:{session}"),
                (_, Some(run)) if !run.trim().is_empty() => format!("run:{run}"),
                _ => format!("row:{}", row.id),
            },
            row.attempt,
            row.operation.clone(),
        );
        cumulative
            .entry(key)
            .and_modify(|kept| {
                let previous = &rows[*kept];
                // Insertion order is monotonic across runs; per-run sequence restarts at zero,
                // so it cannot order snapshots from two attempts.
                if row.id > previous.id {
                    *kept = index;
                }
            })
            .or_insert(index);
    }
    let winners: BTreeSet<usize> = cumulative.into_values().collect();
    rows.into_iter()
        .enumerate()
        .filter(|(index, row)| {
            if replaced.contains(&row.request_key) {
                return false;
            }
            if row.semantics == "cumulative" {
                return winners.contains(index);
            }
            true
        })
        .map(|(_, row)| row)
        .collect()
}
