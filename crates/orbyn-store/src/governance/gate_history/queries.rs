//! SQLite queries loading raw gate rows, error tasks, and chunked evidence records.

use std::collections::{BTreeSet, HashMap};

use orbyn_contracts::Evidence;
use rusqlite::Connection;

use super::EVIDENCE_CHUNK;
use super::parse::read_evidence;
use crate::error::Result;

pub(super) struct RawGateRow {
    pub(super) rowid: i64,
    pub(super) task_id: String,
    pub(super) crew_id: String,
    pub(super) gate_body: String,
    pub(super) task_created_at: String,
    pub(super) task_updated_at: String,
    pub(super) brief_body: Option<String>,
    pub(super) worker_thread_id: Option<String>,
    pub(super) lead_thread_id: Option<String>,
    pub(super) wt_title: Option<String>,
    pub(super) wt_branch: Option<String>,
    pub(super) lt_title: Option<String>,
    pub(super) lt_branch: Option<String>,
    pub(super) mq_branch: Option<String>,
}

pub(super) struct RawErrorTaskRow {
    pub(super) rowid: i64,
    pub(super) task_id: String,
    pub(super) crew_id: String,
    pub(super) task_created_at: String,
    pub(super) task_updated_at: String,
    pub(super) brief_body: Option<String>,
    pub(super) worker_thread_id: Option<String>,
    pub(super) lead_thread_id: Option<String>,
    pub(super) wt_title: Option<String>,
    pub(super) wt_branch: Option<String>,
    pub(super) lt_title: Option<String>,
    pub(super) lt_branch: Option<String>,
    pub(super) mq_branch: Option<String>,
    pub(super) worker_run_error: Option<String>,
    pub(super) result_body: Option<String>,
}

pub(super) struct EvidenceIndex {
    pub(super) by_id: HashMap<String, Evidence>,
    pub(super) by_task: HashMap<String, Vec<Evidence>>,
}

pub(super) fn load_gate_rows(conn: &Connection) -> Result<Vec<RawGateRow>> {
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

pub(super) fn load_error_task_rows(conn: &Connection) -> Result<Vec<RawErrorTaskRow>> {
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

pub(super) fn load_evidence_for_tasks(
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
