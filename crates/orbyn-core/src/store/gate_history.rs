//! Read-only query for standalone review gate history (`t-gate-log`, `GET /api/gate/history`).
//!
//! Reads existing Crew and thread tables (`crew_gates`, `crew_tasks`, `crew_briefs`, `crew_runs`,
//! `crew_evidence`, `threads`, `crew_merge_queue`) with zero schema migrations.

use std::collections::{BTreeSet, HashMap};

use orbyn_contracts::{
    CheckOutcome, CrewObject, Evidence, Gate, GateDecider, GateDecision, GateHistoryCounts,
    GateHistoryEntry, GateHistoryErrorNotice, GateHistoryOutcome, GateHistorySummary,
};
use rusqlite::Connection;

use super::Store;
use super::crew::read_object;
use crate::error::{CoreError, Result};
use crate::util::parse_time;

const WINDOW_SECS: i64 = 7 * 86_400;
const EVIDENCE_CHUNK: usize = 500;

/// One row of gate history paired with the Crew id needed for redaction and H1 withholding.
pub(crate) struct StoredGateHistoryItem {
    pub crew_id: String,
    pub entry: GateHistoryEntry,
}

/// Complete 7-day gate history payload returned by the store before Core scrubbing.
pub(crate) struct StoredGateHistory {
    pub period_label: String,
    pub counts: GateHistoryCounts,
    pub items: Vec<StoredGateHistoryItem>,
    pub error_notice: Option<GateHistoryErrorNotice>,
}

struct RawGateRow {
    rowid: i64,
    task_id: String,
    crew_id: String,
    gate_body: String,
    task_created_at: String,
    task_updated_at: String,
    brief_body: Option<String>,
    worker_thread_id: Option<String>,
    lead_thread_id: Option<String>,
    wt_title: Option<String>,
    wt_branch: Option<String>,
    lt_title: Option<String>,
    lt_branch: Option<String>,
    mq_branch: Option<String>,
}

struct RawErrorTaskRow {
    rowid: i64,
    task_id: String,
    crew_id: String,
    task_created_at: String,
    task_updated_at: String,
    brief_body: Option<String>,
    worker_thread_id: Option<String>,
    lead_thread_id: Option<String>,
    wt_title: Option<String>,
    wt_branch: Option<String>,
    lt_title: Option<String>,
    lt_branch: Option<String>,
    mq_branch: Option<String>,
    worker_run_error: Option<String>,
    result_body: Option<String>,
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
    pub(crate) fn gate_history_records(
        &self,
        now_unix: i64,
        limit: usize,
    ) -> Result<StoredGateHistory> {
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

fn load_gate_rows(conn: &Connection) -> Result<Vec<RawGateRow>> {
    let mut statement = conn.prepare(
        "SELECT
            g.rowid,
            g.task_id,
            t.crew_id,
            g.body,
            t.created_at,
            t.updated_at,
            b.body,
            r.worker_thread_id,
            r.lead_thread_id,
            wt.title,
            wt.worktree_branch,
            lt.title,
            lt.worktree_branch,
            mq.branch
         FROM crew_gates g
         JOIN crew_tasks t ON t.id = g.task_id
         LEFT JOIN crew_briefs b ON b.id = t.id
         LEFT JOIN crew_runs r ON r.task_id = t.id
         LEFT JOIN threads wt ON wt.id = r.worker_thread_id
         LEFT JOIN threads lt ON lt.id = r.lead_thread_id
         LEFT JOIN crew_merge_queue mq ON mq.task_id = t.id
         WHERE g.stage != 'finding_check'
         ORDER BY g.rowid DESC",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok(RawGateRow {
                rowid: row.get(0)?,
                task_id: row.get(1)?,
                crew_id: row.get(2)?,
                gate_body: row.get(3)?,
                task_created_at: row.get(4)?,
                task_updated_at: row.get(5)?,
                brief_body: row.get(6)?,
                worker_thread_id: row.get(7)?,
                lead_thread_id: row.get(8)?,
                wt_title: row.get(9)?,
                wt_branch: row.get(10)?,
                lt_title: row.get(11)?,
                lt_branch: row.get(12)?,
                mq_branch: row.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn load_error_task_rows(conn: &Connection) -> Result<Vec<RawErrorTaskRow>> {
    let mut statement = conn.prepare(
        "SELECT
            t.rowid,
            t.id,
            t.crew_id,
            t.created_at,
            t.updated_at,
            b.body,
            r.worker_thread_id,
            r.lead_thread_id,
            wt.title,
            wt.worktree_branch,
            lt.title,
            lt.worktree_branch,
            mq.branch,
            (SELECT wr.error FROM runs wr WHERE wr.thread_id = r.worker_thread_id AND wr.error IS NOT NULL AND trim(replace(replace(replace(wr.error, char(10), ' '), char(13), ' '), char(9), ' ')) != '' ORDER BY wr.rowid DESC LIMIT 1),
            (SELECT cr.body FROM crew_results cr WHERE cr.task_id = t.id AND cr.state = 'stopped' ORDER BY cr.rowid DESC LIMIT 1)
         FROM crew_tasks t
         LEFT JOIN crew_briefs b ON b.id = t.id
         LEFT JOIN crew_runs r ON r.task_id = t.id
         LEFT JOIN threads wt ON wt.id = r.worker_thread_id
         LEFT JOIN threads lt ON lt.id = r.lead_thread_id
         LEFT JOIN crew_merge_queue mq ON mq.task_id = t.id
         WHERE NOT EXISTS (
             SELECT 1 FROM crew_gates g
             WHERE g.task_id = t.id
         )
           AND (
             t.stop_reason = 'engine_error'
             OR EXISTS (
                 SELECT 1 FROM crew_evidence e
                 WHERE e.task_id = t.id AND e.outcome = 'error'
             )
           )
         ORDER BY t.rowid DESC",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok(RawErrorTaskRow {
                rowid: row.get(0)?,
                task_id: row.get(1)?,
                crew_id: row.get(2)?,
                task_created_at: row.get(3)?,
                task_updated_at: row.get(4)?,
                brief_body: row.get(5)?,
                worker_thread_id: row.get(6)?,
                lead_thread_id: row.get(7)?,
                wt_title: row.get(8)?,
                wt_branch: row.get(9)?,
                lt_title: row.get(10)?,
                lt_branch: row.get(11)?,
                mq_branch: row.get(12)?,
                worker_run_error: row.get(13)?,
                result_body: row.get(14)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

struct EvidenceIndex {
    by_id: HashMap<String, Evidence>,
    by_task: HashMap<String, Vec<Evidence>>,
}

fn load_evidence_for_tasks(
    conn: &Connection,
    task_ids: &BTreeSet<String>,
) -> Result<EvidenceIndex> {
    let mut by_id = HashMap::new();
    let mut by_task: HashMap<String, Vec<Evidence>> = HashMap::new();
    if task_ids.is_empty() {
        return Ok(EvidenceIndex { by_id, by_task });
    }
    let ids: Vec<&String> = task_ids.iter().collect();
    for chunk in ids.chunks(EVIDENCE_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut statement = conn.prepare(&format!(
            "SELECT task_id, body FROM crew_evidence WHERE task_id IN ({marks}) ORDER BY rowid ASC"
        ))?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (task_id, body) in rows {
            let evidence = read_evidence(&body)?;
            by_id.insert(evidence.id.as_str().to_owned(), evidence.clone());
            by_task.entry(task_id).or_default().push(evidence);
        }
    }
    Ok(EvidenceIndex { by_id, by_task })
}

fn read_gate(text: &str) -> Result<Gate> {
    match read_object(text)? {
        CrewObject::Gate(gate) => Ok(gate),
        other => Err(CoreError::Internal(format!(
            "crew_gates holds a {}",
            other.type_name()
        ))),
    }
}

fn read_brief_outcome(text: Option<&str>) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    match read_object(text)? {
        CrewObject::Brief(brief) => Ok(Some(brief.outcome)),
        other => Err(CoreError::Internal(format!(
            "crew_briefs holds a {}",
            other.type_name()
        ))),
    }
}

fn read_evidence(text: &str) -> Result<Evidence> {
    match read_object(text)? {
        CrewObject::Evidence(evidence) => Ok(evidence),
        other => Err(CoreError::Internal(format!(
            "crew_evidence holds a {}",
            other.type_name()
        ))),
    }
}

fn read_result_summary(text: Option<&str>) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    match read_object(text)? {
        CrewObject::Result(result) => Ok(non_empty(Some(&result.summary))),
        other => Err(CoreError::Internal(format!(
            "crew_results holds a {}",
            other.type_name()
        ))),
    }
}

fn resolve_gate_outcome(
    gate: &Gate,
    evidence_by_id: &HashMap<String, Evidence>,
) -> Option<GateHistoryOutcome> {
    match gate.decision {
        GateDecision::Pass if gate.decided_by == GateDecider::Person => {
            Some(GateHistoryOutcome::Overridden)
        }
        GateDecision::Pass => Some(GateHistoryOutcome::Passed),
        GateDecision::Fail => {
            let cited: Vec<&Evidence> = gate
                .evidence
                .iter()
                .filter_map(|id| evidence_by_id.get(id.as_str()))
                .collect();
            if !cited.is_empty() && cited.iter().all(|ev| ev.outcome == CheckOutcome::Error) {
                Some(GateHistoryOutcome::Error)
            } else {
                Some(GateHistoryOutcome::Blocked)
            }
        }
        GateDecision::Confirmed => Some(GateHistoryOutcome::Blocked),
        GateDecision::Unconfirmed => None,
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn resolve_title(
    brief_outcome: Option<&str>,
    wt_title: Option<&str>,
    lt_title: Option<&str>,
    task_id: &str,
) -> String {
    non_empty(brief_outcome)
        .or_else(|| non_empty(wt_title))
        .or_else(|| non_empty(lt_title))
        .unwrap_or_else(|| task_id.to_owned())
}

fn resolve_branch(
    wt_branch: Option<&str>,
    lt_branch: Option<&str>,
    mq_branch: Option<&str>,
) -> String {
    non_empty(wt_branch)
        .or_else(|| non_empty(lt_branch))
        .or_else(|| non_empty(mq_branch))
        .unwrap_or_default()
}

fn resolve_thread_id(
    worker_thread_id: Option<&str>,
    lead_thread_id: Option<&str>,
) -> Option<String> {
    non_empty(worker_thread_id).or_else(|| non_empty(lead_thread_id))
}

fn resolve_gate_evidence(
    gate: &Gate,
    outcome: GateHistoryOutcome,
    by_id: &HashMap<String, Evidence>,
) -> (Option<u32>, Option<String>) {
    let matched: Vec<&Evidence> = gate
        .evidence
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .collect();
    if matched.is_empty() {
        return (None, None);
    }

    let raw_exit_code = matched
        .iter()
        .find(|ev| {
            matches!(ev.outcome, CheckOutcome::Fail | CheckOutcome::Error) && ev.exit_code.is_some()
        })
        .or_else(|| matched.iter().rev().find(|ev| ev.exit_code.is_some()))
        .and_then(|ev| ev.exit_code);
    let exit_code = if matches!(
        outcome,
        GateHistoryOutcome::Passed | GateHistoryOutcome::Overridden
    ) {
        raw_exit_code.filter(|&code| code != 0)
    } else {
        raw_exit_code
    };

    let excerpts: Vec<&str> = matched
        .iter()
        .map(|ev| ev.excerpt.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let log = (!excerpts.is_empty()).then(|| excerpts.join("\n\n"));

    (exit_code, log)
}

fn resolve_error_evidence(
    task_id: &str,
    by_task: &HashMap<String, Vec<Evidence>>,
) -> (Option<i64>, Option<u32>, Option<String>) {
    let Some(list) = by_task.get(task_id) else {
        return (None, None, None);
    };
    let errors: Vec<&Evidence> = list
        .iter()
        .filter(|ev| ev.outcome == CheckOutcome::Error)
        .collect();
    let source: Vec<&Evidence> = if errors.is_empty() {
        list.iter().collect()
    } else {
        errors
    };

    let latest_err_ts = source
        .iter()
        .filter(|ev| ev.outcome == CheckOutcome::Error)
        .filter_map(|ev| parse_time(ev.created_at.as_str()))
        .max();
    let exit_code = source.iter().rev().find_map(|ev| ev.exit_code);
    let excerpts: Vec<&str> = source
        .iter()
        .map(|ev| ev.excerpt.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let log = (!excerpts.is_empty()).then(|| excerpts.join("\n\n"));

    (latest_err_ts, exit_code, log)
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{
        AnswerKey, Brief, BriefBudget, BriefEffect, BriefKind, CheckKind, CheckOutcome, CrewAuthor,
        CrewCheck, CrewCommit, CrewHash, CrewId, CrewMember, CrewObject, CrewResult, CrewRole,
        CrewShortText, CrewTimestamp, CrewToken, Evidence, Gate, GateDecider, GateDecision,
        GateHistoryOutcome, GateStage, ResultState, ResultUsage, RunState, StopReason, Worktree,
    };
    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::store::{Admission, NewProject, NewThread};
    use crate::testing::TempDir;
    use crate::util::format_unix;

    fn open() -> (TempDir, Store) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
        (dir, store)
    }

    fn zero_hash(tag: u8) -> CrewHash {
        CrewHash::new(format!("sha256:{}", format!("{tag:02x}").repeat(32))).unwrap()
    }

    fn ts(unix: i64) -> CrewTimestamp {
        CrewTimestamp::new(format_unix(unix)).unwrap()
    }

    fn make_task(
        store: &Store,
        seed: u8,
        outcome: &str,
        created_unix: i64,
        run_id: &str,
    ) -> String {
        let crew_id = CrewId::new("crew-01").unwrap();
        let mut brief = Brief {
            v: 0,
            id: zero_hash(seed),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: ts(created_unix),
            kind: BriefKind::Implement,
            outcome: outcome.to_owned(),
            inputs: vec![],
            files: vec![],
            allowed_effects: vec![BriefEffect::ReadRepo, BriefEffect::RunChecks],
            stop_when: vec![CrewShortText::new("Tests pass").unwrap()],
            budget: BriefBudget {
                turns: 10,
                minutes: 30,
            },
            needs: None,
            engine: None,
            refs: None,
        };
        brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();

        let mut key = AnswerKey {
            v: 0,
            id: zero_hash(seed.wrapping_add(1)),
            crew_id,
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: ts(created_unix),
            brief: brief.id.clone(),
            checks: vec![CrewCheck {
                id: CrewId::new("chk-tests").unwrap(),
                kind: CheckKind::Command,
                params: json!({ "run": "cargo test" }),
                proves: CrewShortText::new("Unit tests pass").unwrap(),
                does_not_prove: None,
            }],
            protected_paths: vec![],
        };
        key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();

        let task = store.create_crew_task(&brief, &key, run_id).unwrap();
        let stamp = format_unix(created_unix);
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET created_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![task.id, stamp],
            )
            .unwrap();
        task.id
    }

    fn make_evidence(
        run_id: &str,
        created_unix: i64,
        outcome: CheckOutcome,
        exit_code: Option<u32>,
        excerpt: &str,
    ) -> Evidence {
        let mut ev = Evidence {
            v: 0,
            id: zero_hash(99),
            crew_id: CrewId::new("crew-01").unwrap(),
            author: CrewAuthor {
                role: CrewRole::Core,
                engine: CrewToken::new("orbyn").unwrap(),
                member: None,
            },
            created_at: ts(created_unix),
            run_id: CrewId::new(run_id).unwrap(),
            check: CrewId::new("chk-tests").unwrap(),
            claim: None,
            command: CrewShortText::new("cargo test").unwrap(),
            outcome,
            exit_code,
            duration_ms: 1200,
            commit: CrewCommit::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            log_hash: zero_hash(88),
            excerpt: excerpt.to_owned(),
            artifacts: vec![],
            proves: CrewShortText::new("Unit tests pass").unwrap(),
            does_not_prove: CrewShortText::new("Nothing else").unwrap(),
            page: None,
        };
        ev.id = CrewObject::Evidence(ev.clone()).computed_id().unwrap();
        ev
    }

    fn make_gate(
        task_id: &str,
        run_id: &str,
        created_unix: i64,
        stage: GateStage,
        decision: GateDecision,
        decided_by: GateDecider,
        evidence: Vec<CrewHash>,
    ) -> Gate {
        let role = if decided_by == GateDecider::Person {
            CrewRole::Person
        } else {
            CrewRole::Core
        };
        let mut gate = Gate {
            v: 0,
            id: zero_hash(77),
            crew_id: CrewId::new("crew-01").unwrap(),
            author: CrewAuthor {
                role,
                engine: CrewToken::new("orbyn").unwrap(),
                member: None,
            },
            created_at: ts(created_unix),
            run_id: CrewId::new(run_id).unwrap(),
            stage,
            subject: CrewHash::new(task_id).unwrap(),
            decision,
            decided_by,
            evidence,
            reason: CrewShortText::new("Gate decided").unwrap(),
            lane: None,
        };
        gate.id = CrewObject::Gate(gate.clone()).computed_id().unwrap();
        gate
    }

    #[test]
    fn empty_store_returns_zero_counts_and_no_entries() {
        let (_dir, store) = open();
        let summary = store.gate_history(1_700_000_000, 100).unwrap();
        assert_eq!(summary.period_label, "Last 7 days");
        assert_eq!(summary.counts.reviews, 0);
        assert_eq!(summary.counts.passed, 0);
        assert_eq!(summary.counts.blocked, 0);
        assert_eq!(summary.counts.overridden, 0);
        assert!(summary.entries.is_empty());
        assert!(summary.error_notice.is_none());
    }

    #[test]
    fn maps_passed_blocked_overridden_gates_and_excludes_finding_check() {
        let (_dir, store) = open();
        let now_unix = 1_800_000_000;

        let project = store
            .add_project(NewProject {
                path: "/tmp/repo-gate-history",
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let lead = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Lead thread".into(),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let worker = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Worker thread".into(),
                engine: "claude".into(),
                model: None,
                cwd: "/tmp/wt-redirect".into(),
                worktree: Some(Worktree {
                    path: "/tmp/wt-redirect".into(),
                    branch: "fix/redirect-allowlist".into(),
                    base: "main".into(),
                }),
                skill_profile: None,
                parent_thread_id: Some(lead.id.clone()),
                relation: None,
                scratch: false,
            })
            .unwrap();

        // 1. Blocked gate (newest: now - 600s) with evidence exit code 1 + excerpt.
        let t_blocked = make_task(
            &store,
            1,
            "Fix redirect host check",
            now_unix - 600,
            "run-1",
        );
        store
            .add_crew_run(&t_blocked, &lead.id, "worker-a")
            .unwrap();
        store
            .set_crew_worker(&t_blocked, &worker.id, "/tmp/wt-redirect", None)
            .unwrap();
        let ev_fail = make_evidence(
            "run-1",
            now_unix - 600,
            CheckOutcome::Fail,
            Some(1),
            "FAIL auth/redirect.test.ts",
        );
        store
            .add_crew_object(&t_blocked, &CrewObject::Evidence(ev_fail.clone()))
            .unwrap();
        let g_blocked = make_gate(
            &t_blocked,
            "run-1",
            now_unix - 600,
            GateStage::Checks,
            GateDecision::Fail,
            GateDecider::Code,
            vec![ev_fail.id.clone()],
        );
        store
            .add_crew_object(&t_blocked, &CrewObject::Gate(g_blocked.clone()))
            .unwrap();

        // Per-finding confirmation gate on the same task must be excluded so it doesn't inflate review counts.
        let g_finding = make_gate(
            &t_blocked,
            "run-1",
            now_unix - 500,
            GateStage::FindingCheck,
            GateDecision::Confirmed,
            GateDecider::ConfirmedFinding,
            vec![ev_fail.id.clone()],
        );
        store
            .add_crew_object(&t_blocked, &CrewObject::Gate(g_finding))
            .unwrap();

        // 2. Passed gate (now - 3600s) with exit code 0 hidden from red badge, excerpt kept.
        let t_passed = make_task(
            &store,
            2,
            "Tighten token redaction",
            now_unix - 3600,
            "run-2",
        );
        let ev_pass = make_evidence(
            "run-2",
            now_unix - 3600,
            CheckOutcome::Pass,
            Some(0),
            "PASS auth/session.test.ts",
        );
        store
            .add_crew_object(&t_passed, &CrewObject::Evidence(ev_pass.clone()))
            .unwrap();
        let g_passed = make_gate(
            &t_passed,
            "run-2",
            now_unix - 3600,
            GateStage::Checks,
            GateDecision::Pass,
            GateDecider::Code,
            vec![ev_pass.id.clone()],
        );
        store
            .add_crew_object(&t_passed, &CrewObject::Gate(g_passed.clone()))
            .unwrap();

        // 3. Overridden gate (now - 7200s): Person Pass without evidence.
        let t_overridden = make_task(
            &store,
            3,
            "Update retry backoff docs",
            now_unix - 7200,
            "run-3",
        );
        let g_overridden = make_gate(
            &t_overridden,
            "run-3",
            now_unix - 7200,
            GateStage::Checks,
            GateDecision::Pass,
            GateDecider::Person,
            vec![],
        );
        store
            .add_crew_object(&t_overridden, &CrewObject::Gate(g_overridden.clone()))
            .unwrap();

        // 4. Stale gate (> 7 days old): must be excluded.
        let t_old = make_task(&store, 4, "Old gate", now_unix - 8 * 86_400, "run-4");
        let ev_old = make_evidence(
            "run-4",
            now_unix - 8 * 86_400,
            CheckOutcome::Pass,
            Some(0),
            "ok",
        );
        store
            .add_crew_object(&t_old, &CrewObject::Evidence(ev_old.clone()))
            .unwrap();
        let g_old = make_gate(
            &t_old,
            "run-4",
            now_unix - 8 * 86_400,
            GateStage::Checks,
            GateDecision::Pass,
            GateDecider::Code,
            vec![ev_old.id],
        );
        store
            .add_crew_object(&t_old, &CrewObject::Gate(g_old))
            .unwrap();

        let summary = store.gate_history(now_unix, 100).unwrap();
        assert_eq!(summary.period_label, "Last 7 days");
        assert_eq!(summary.counts.reviews, 3);
        assert_eq!(summary.counts.passed, 1);
        assert_eq!(summary.counts.blocked, 1);
        assert_eq!(summary.counts.overridden, 1);
        assert!(summary.error_notice.is_none());
        assert_eq!(summary.entries.len(), 3);

        let first = &summary.entries[0];
        assert_eq!(first.id, g_blocked.id.as_str());
        assert_eq!(first.title, "Fix redirect host check");
        assert_eq!(first.branch, "fix/redirect-allowlist");
        assert_eq!(first.outcome, GateHistoryOutcome::Blocked);
        assert_eq!(first.exit_code, Some(1));
        assert_eq!(first.log.as_deref(), Some("FAIL auth/redirect.test.ts"));
        assert_eq!(first.thread_id.as_deref(), Some(worker.id.as_str()));

        let second = &summary.entries[1];
        assert_eq!(second.id, g_passed.id.as_str());
        assert_eq!(second.outcome, GateHistoryOutcome::Passed);
        assert_eq!(second.exit_code, None);
        assert_eq!(second.log.as_deref(), Some("PASS auth/session.test.ts"));

        let third = &summary.entries[2];
        assert_eq!(third.id, g_overridden.id.as_str());
        assert_eq!(third.outcome, GateHistoryOutcome::Overridden);
        assert_eq!(third.exit_code, None);
        assert_eq!(third.log, None);

        let records = store.gate_history_records(now_unix, 100).unwrap();
        assert_eq!(records.items[0].crew_id, "crew-01");
        assert_eq!(records.items[0].entry.id, g_blocked.id.as_str());
    }

    #[test]
    fn deduplicates_check_error_gates_and_populates_error_notice() {
        let (_dir, store) = open();
        let now_unix = 1_800_000_000;

        // 1. Task stopped with engine_error and NO gates -> single Error row.
        let t_engine = make_task(
            &store,
            10,
            "Verify provider guard",
            now_unix - 300,
            "run-err-1",
        );
        store.move_crew_task(&t_engine, "routed", None).unwrap();
        store.move_crew_task(&t_engine, "running", None).unwrap();
        store
            .move_crew_task(&t_engine, "stopped", Some("engine_error"))
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
                params![t_engine, format_unix(now_unix - 300)],
            )
            .unwrap();

        // 2. Task with errored evidence and a Fail gate citing only that error evidence -> single Error row (NOT Blocked + Error).
        let t_gate_err = make_task(&store, 11, "Run check runner", now_unix - 120, "run-err-2");
        let ev_err = make_evidence(
            "run-err-2",
            now_unix - 120,
            CheckOutcome::Error,
            Some(2),
            "ERR reviewer model signed out",
        );
        store
            .add_crew_object(&t_gate_err, &CrewObject::Evidence(ev_err.clone()))
            .unwrap();
        let g_err = make_gate(
            &t_gate_err,
            "run-err-2",
            now_unix - 120,
            GateStage::Checks,
            GateDecision::Fail,
            GateDecider::Code,
            vec![ev_err.id],
        );
        store
            .add_crew_object(&t_gate_err, &CrewObject::Gate(g_err.clone()))
            .unwrap();

        // 3. Task with errored evidence that later got a passing gate: no error row, 1 Passed row.
        let t_recovered = make_task(&store, 12, "Recovered task", now_unix - 60, "run-ok");
        let ev_old_err = make_evidence(
            "run-ok",
            now_unix - 90,
            CheckOutcome::Error,
            Some(2),
            "transient error",
        );
        let ev_pass = make_evidence("run-ok", now_unix - 60, CheckOutcome::Pass, Some(0), "ok");
        store
            .add_crew_object(&t_recovered, &CrewObject::Evidence(ev_old_err))
            .unwrap();
        store
            .add_crew_object(&t_recovered, &CrewObject::Evidence(ev_pass.clone()))
            .unwrap();
        let g_pass = make_gate(
            &t_recovered,
            "run-ok",
            now_unix - 60,
            GateStage::Checks,
            GateDecision::Pass,
            GateDecider::Code,
            vec![ev_pass.id],
        );
        store
            .add_crew_object(&t_recovered, &CrewObject::Gate(g_pass))
            .unwrap();

        let summary = store.gate_history(now_unix, 100).unwrap();
        assert_eq!(summary.counts.reviews, 1);
        assert_eq!(summary.counts.passed, 1);
        assert_eq!(summary.counts.blocked, 0);
        assert_eq!(summary.entries.len(), 3);
        assert_eq!(summary.entries[0].outcome, GateHistoryOutcome::Passed);
        assert_eq!(summary.entries[1].id, g_err.id.as_str());
        assert_eq!(summary.entries[1].outcome, GateHistoryOutcome::Error);
        assert_eq!(summary.entries[1].exit_code, Some(2));
        assert_eq!(
            summary.entries[1].log.as_deref(),
            Some("ERR reviewer model signed out")
        );
        assert_eq!(summary.entries[2].id, format!("error:{t_engine}"));
        assert_eq!(summary.entries[2].outcome, GateHistoryOutcome::Error);
        assert_eq!(summary.entries[2].title, "Verify provider guard");

        let notice = summary.error_notice.expect("error notice populated");
        assert!(notice.can_open_providers);
        assert!(notice.message.contains("2 reviews couldn’t run"));

        // Truncating entries to limit=1 keeps full-window counts and error_notice accurate.
        let limited = store.gate_history(now_unix, 1).unwrap();
        assert_eq!(limited.entries.len(), 1);
        assert_eq!(limited.counts.reviews, 1);
        assert!(limited.error_notice.is_some());
    }

    #[test]
    fn skips_unparseable_timestamps_even_when_now_is_under_window() {
        let (_dir, store) = open();
        let t_bad = make_task(&store, 20, "Corrupt timestamp", 100, "run-bad");
        store.move_crew_task(&t_bad, "routed", None).unwrap();
        store.move_crew_task(&t_bad, "running", None).unwrap();
        store
            .move_crew_task(&t_bad, "stopped", Some("engine_error"))
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET created_at = 'not-a-date', updated_at = 'not-a-date' WHERE id = ?1",
                params![t_bad],
            )
            .unwrap();

        let summary = store.gate_history(500, 100).unwrap();
        assert!(summary.entries.is_empty());
        assert!(summary.error_notice.is_none());
    }

    fn make_stopped_result(
        task_id: &str,
        run_id: &str,
        created_unix: i64,
        summary: &str,
    ) -> CrewResult {
        let mut result = CrewResult {
            v: 0,
            id: zero_hash(66),
            crew_id: CrewId::new("crew-01").unwrap(),
            author: CrewAuthor {
                role: CrewRole::Core,
                engine: CrewToken::new("orbyn").unwrap(),
                member: None,
            },
            created_at: ts(created_unix),
            run_id: CrewId::new(run_id).unwrap(),
            brief: CrewHash::new(task_id).unwrap(),
            state: ResultState::Stopped,
            r#final: true,
            stop_reason: Some(StopReason::EngineError),
            summary: summary.to_owned(),
            branch: None,
            commit: None,
            checks: vec![],
            not_verified: vec![],
            attempts: 1,
            usage: ResultUsage {
                turns: None,
                minutes: Some(0),
                tokens_in: Some(0),
                tokens_out: Some(0),
                cost_micros: None,
            },
            route: None,
            report: None,
        };
        result.id = CrewObject::Result(result.clone()).computed_id().unwrap();
        result
    }

    #[test]
    fn error_tasks_surface_worker_run_error_and_fall_back_to_result_summary_with_evidence_priority()
    {
        let (_dir, store) = open();
        let now_unix = 1_800_000_000;

        let project = store
            .add_project(NewProject {
                path: "/tmp/repo-gate-history-errors",
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "tester").unwrap();
        let lead = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Lead thread".into(),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let new_worker = |suffix: &str| {
            store
                .create_thread(NewThread {
                    project_id: project.id.clone(),
                    title: format!("Worker {suffix}"),
                    engine: "claude".into(),
                    model: None,
                    cwd: project.path.clone(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: Some(lead.id.clone()),
                    relation: None,
                    scratch: false,
                })
                .unwrap()
        };

        // 1. engine_error task with failed worker run in `runs` and no `crew_evidence` -> uses `runs.error`.
        let w_run_err = new_worker("run-err");
        let t_run_err = make_task(
            &store,
            30,
            "Run error surfaced",
            now_unix - 100,
            "run-err-surface",
        );
        store
            .add_crew_run(&t_run_err, &lead.id, "worker-1")
            .unwrap();
        store
            .set_crew_worker(&t_run_err, &w_run_err.id, &project.path, None)
            .unwrap();
        store.move_crew_task(&t_run_err, "routed", None).unwrap();
        store.move_crew_task(&t_run_err, "running", None).unwrap();
        store
            .move_crew_task(&t_run_err, "stopped", Some("engine_error"))
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
                params![t_run_err, format_unix(now_unix - 100)],
            )
            .unwrap();
        let run1 = store
            .admit_run(Admission {
                thread_id: &w_run_err.id,
                prompt: "go",
                actor: "user",
            })
            .unwrap();
        store
            .finish_run(
                &run1.id,
                RunState::Failed,
                Some("Claude Code can't use your Claude subscription."),
            )
            .unwrap();
        let stopped_res1 = make_stopped_result(
            &t_run_err,
            "run-err-surface",
            now_unix - 100,
            "fallback summary should not override runs.error",
        );
        store
            .add_crew_object(&t_run_err, &CrewObject::Result(stopped_res1))
            .unwrap();

        // 2. engine_error task with empty/absent `runs.error` falls back to `crew_results` summary.
        let w_res_err = new_worker("res-err");
        let t_res_err = make_task(
            &store,
            32,
            "Result summary fallback",
            now_unix - 200,
            "run-res-fallback",
        );
        store
            .add_crew_run(&t_res_err, &lead.id, "worker-2")
            .unwrap();
        store
            .set_crew_worker(&t_res_err, &w_res_err.id, &project.path, None)
            .unwrap();
        store.move_crew_task(&t_res_err, "routed", None).unwrap();
        store.move_crew_task(&t_res_err, "running", None).unwrap();
        store
            .move_crew_task(&t_res_err, "stopped", Some("engine_error"))
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
                params![t_res_err, format_unix(now_unix - 200)],
            )
            .unwrap();
        let run2 = store
            .admit_run(Admission {
                thread_id: &w_res_err.id,
                prompt: "go",
                actor: "user",
            })
            .unwrap();
        store
            .finish_run(&run2.id, RunState::Failed, Some("   "))
            .unwrap();
        let stopped_res2 = make_stopped_result(
            &t_res_err,
            "run-res-fallback",
            now_unix - 200,
            "The worker's engine stopped with an error: process exited 1",
        );
        store
            .add_crew_object(&t_res_err, &CrewObject::Result(stopped_res2))
            .unwrap();

        // 3. Existing `crew_evidence` excerpts still take priority over `runs.error` and `crew_results.summary`.
        let w_ev_err = new_worker("ev-err");
        let t_ev_err = make_task(
            &store,
            34,
            "Evidence takes priority",
            now_unix - 50,
            "run-ev-priority",
        );
        store.add_crew_run(&t_ev_err, &lead.id, "worker-3").unwrap();
        store
            .set_crew_worker(&t_ev_err, &w_ev_err.id, &project.path, None)
            .unwrap();
        store.move_crew_task(&t_ev_err, "routed", None).unwrap();
        store.move_crew_task(&t_ev_err, "running", None).unwrap();
        store
            .move_crew_task(&t_ev_err, "stopped", Some("engine_error"))
            .unwrap();
        let run3 = store
            .admit_run(Admission {
                thread_id: &w_ev_err.id,
                prompt: "go",
                actor: "user",
            })
            .unwrap();
        store
            .finish_run(&run3.id, RunState::Failed, Some("worker run error ignored"))
            .unwrap();
        let stopped_res3 = make_stopped_result(
            &t_ev_err,
            "run-ev-priority",
            now_unix - 50,
            "result summary ignored",
        );
        store
            .add_crew_object(&t_ev_err, &CrewObject::Result(stopped_res3))
            .unwrap();
        let ev_err = make_evidence(
            "run-ev-priority",
            now_unix - 50,
            CheckOutcome::Error,
            Some(3),
            "check evidence excerpt wins",
        );
        store
            .add_crew_object(&t_ev_err, &CrewObject::Evidence(ev_err))
            .unwrap();

        // 4. Newest `runs.error` with only `\n\t\r ` falls back to an older non-blank `runs.error`.
        let w_ws_err = new_worker("ws-err");
        let t_ws_err = make_task(
            &store,
            36,
            "Whitespace run error fallback",
            now_unix - 150,
            "run-ws-fallback",
        );
        store.add_crew_run(&t_ws_err, &lead.id, "worker-4").unwrap();
        store
            .set_crew_worker(&t_ws_err, &w_ws_err.id, &project.path, None)
            .unwrap();
        store.move_crew_task(&t_ws_err, "routed", None).unwrap();
        store.move_crew_task(&t_ws_err, "running", None).unwrap();
        store
            .move_crew_task(&t_ws_err, "stopped", Some("engine_error"))
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
                params![t_ws_err, format_unix(now_unix - 150)],
            )
            .unwrap();
        let run4a = store
            .admit_run(Admission {
                thread_id: &w_ws_err.id,
                prompt: "go",
                actor: "user",
            })
            .unwrap();
        store
            .finish_run(&run4a.id, RunState::Failed, Some("older real run error"))
            .unwrap();
        let run4b = store
            .admit_run(Admission {
                thread_id: &w_ws_err.id,
                prompt: "retry",
                actor: "user",
            })
            .unwrap();
        store
            .finish_run(&run4b.id, RunState::Failed, Some("\n\t\r "))
            .unwrap();

        let summary = store.gate_history(now_unix, 100).unwrap();
        assert_eq!(summary.entries.len(), 4);

        let by_id = |id: &str| {
            summary
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap_or_else(|| panic!("missing entry {id}: {:?}", summary.entries))
        };
        assert_eq!(
            by_id(&format!("error:{t_ev_err}")).log.as_deref(),
            Some("check evidence excerpt wins")
        );
        assert_eq!(
            by_id(&format!("error:{t_run_err}")).log.as_deref(),
            Some("Claude Code can't use your Claude subscription.")
        );
        assert_eq!(
            by_id(&format!("error:{t_res_err}")).log.as_deref(),
            Some("The worker's engine stopped with an error: process exited 1")
        );
        assert_eq!(
            by_id(&format!("error:{t_ws_err}")).log.as_deref(),
            Some("older real run error")
        );
    }
}
