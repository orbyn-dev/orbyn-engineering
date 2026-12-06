//! Recorded local non-crew merges for the Trust crew-vs-solo baseline (issue #2744).
//!
//! Only real recorded non-crew merges belong here: nothing is invented or extrapolated from author
//! emails, and Crew merges (`crew_merges`) are refused. Writes audit `crew.solo_merge` in the same
//! transaction when a new merge row is inserted.

use std::collections::BTreeSet;

use rusqlite::{Row, params};
use serde_json::json;

use super::{AuditRecord, Store};
use crate::error::{CoreError, Result};

/// Allowed sources for a recorded local non-crew merge.
const SOURCES: [&str; 4] = ["thread_pull", "project_pull", "local_git", "recorded"];

/// Input to [`Store::record_solo_merge`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSoloMerge {
    pub project_id: String,
    pub commit_id: String,
    pub thread_id: Option<String>,
    pub engine: Option<String>,
    pub areas: Vec<String>,
    pub reverted: bool,
    pub reworked: bool,
    pub duration_secs: Option<i64>,
    pub tokens: Option<u64>,
    pub source: String,
    pub merged_unix: i64,
}

/// One recorded local non-crew merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoloMergeRecord {
    pub project_id: String,
    pub commit_id: String,
    pub thread_id: Option<String>,
    pub engine: Option<String>,
    pub areas: Vec<String>,
    pub reverted: bool,
    pub reworked: bool,
    pub duration_secs: Option<i64>,
    pub tokens: Option<u64>,
    pub source: String,
    pub merged_unix: i64,
}

fn full_commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn solo_row(row: &Row<'_>) -> rusqlite::Result<SoloMergeRecord> {
    let areas_raw: String = row.get("areas")?;
    let areas: Vec<String> = serde_json::from_str(&areas_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let tokens: Option<i64> = row.get("tokens")?;
    Ok(SoloMergeRecord {
        project_id: row.get("project_id")?,
        commit_id: row.get("commit_id")?,
        thread_id: row.get("thread_id")?,
        engine: row.get("engine")?,
        areas,
        reverted: row.get::<_, i64>("reverted")? != 0,
        reworked: row.get::<_, i64>("reworked")? != 0,
        duration_secs: row.get("duration_secs")?,
        tokens: tokens.and_then(|v| u64::try_from(v).ok()),
        source: row.get("source")?,
        merged_unix: row.get("merged_unix")?,
    })
}

impl Store {
    /// Records a local non-crew merge for `project_id`. Idempotent per `(project_id, commit_id)`:
    /// returns `Ok(true)` if inserted and `Ok(false)` if already stored. Refuses invalid commit ids,
    /// unknown sources, negative durations, and commits already recorded in `crew_merges` for that
    /// project.
    pub fn record_solo_merge(&self, record: &NewSoloMerge) -> Result<bool> {
        if !full_commit(&record.commit_id) {
            return Err(CoreError::Invalid(
                "a solo merge needs a full lowercase commit id".into(),
            ));
        }
        if !SOURCES.contains(&record.source.as_str()) {
            return Err(CoreError::Invalid("unknown solo merge source".into()));
        }
        if record.duration_secs.is_some_and(|d| d < 0) {
            return Err(CoreError::Invalid(
                "solo merge duration cannot be negative".into(),
            ));
        }
        let tokens = record
            .tokens
            .map(|t| {
                i64::try_from(t)
                    .map_err(|_| CoreError::Invalid("solo merge tokens out of range".into()))
            })
            .transpose()?;
        let areas_json = serde_json::to_string(&record.areas)?;
        self.commit(|tx, _| {
            let is_crew: bool = tx.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM crew_merges m
                    JOIN crew_runs r ON r.task_id = m.task_id
                    JOIN threads t ON t.id = r.lead_thread_id
                    WHERE t.project_id = ?1 AND (m.merge_commit = ?2 OR m.candidate = ?2)
                )",
                params![record.project_id, record.commit_id],
                |row| row.get(0),
            )?;
            if is_crew {
                return Err(CoreError::Invalid(
                    "a crew merge cannot be recorded as a solo merge".into(),
                ));
            }
            let added = tx.execute(
                "INSERT OR IGNORE INTO crew_solo_merges
                    (project_id, commit_id, thread_id, engine, areas, reverted, reworked, duration_secs, tokens, source, merged_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    record.project_id,
                    record.commit_id,
                    record.thread_id,
                    record.engine,
                    areas_json,
                    i64::from(record.reverted),
                    i64::from(record.reworked),
                    record.duration_secs,
                    tokens,
                    record.source,
                    record.merged_unix,
                ],
            )?;
            if added > 0 {
                super::insert_audit(
                    tx,
                    &AuditRecord {
                        actor: "local_caller".into(),
                        action: "crew.solo_merge".into(),
                        target: record.commit_id.clone(),
                        decision: None,
                        source: "local".into(),
                        thread_id: record.thread_id.clone(),
                        run_id: None,
                        detail: json!({ "project": record.project_id, "source": record.source }),
                    },
                )?;
            }
            Ok(added > 0)
        })
    }

    /// Marks `reverted` and/or `reworked` on an existing solo merge row without clearing prior flags.
    pub fn mark_solo_merge_outcome(
        &self,
        project_id: &str,
        commit_id: &str,
        reverted: bool,
        reworked: bool,
    ) -> Result<bool> {
        if !reverted && !reworked {
            return Ok(false);
        }
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_solo_merges
                 SET reverted = MAX(reverted, ?3), reworked = MAX(reworked, ?4)
                 WHERE project_id = ?1 AND commit_id = ?2
                   AND (reverted < ?3 OR reworked < ?4)",
                params![
                    project_id,
                    commit_id,
                    i64::from(reverted),
                    i64::from(reworked),
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// Recorded local non-crew merges for `project_id` at or after `since_unix`, oldest first.
    pub fn solo_merges_of_project_since(
        &self,
        project_id: &str,
        since_unix: i64,
    ) -> Result<Vec<SoloMergeRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT * FROM crew_solo_merges
             WHERE project_id = ?1 AND merged_unix >= ?2
             ORDER BY merged_unix, commit_id",
        )?;
        Ok(statement
            .query_map(params![project_id, since_unix], solo_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Recorded local non-crew merges across every project at or after `since_unix`, oldest first.
    pub fn solo_merges_since(&self, since_unix: i64) -> Result<Vec<SoloMergeRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT * FROM crew_solo_merges
             WHERE merged_unix >= ?1
             ORDER BY merged_unix, commit_id",
        )?;
        Ok(statement
            .query_map([since_unix], solo_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Task ids of crew merges in the window that have a non-dismissed `follow_up_fix` escape.
    pub fn crew_reworked_escape_tasks_since(
        &self,
        project_id: Option<&str>,
        since_unix: i64,
    ) -> Result<BTreeSet<String>> {
        let conn = self.reader();
        let mut out = BTreeSet::new();
        match project_id {
            Some(project) => {
                let mut statement = conn.prepare(
                    "SELECT e.merge_task_id FROM crew_escapes e
                     JOIN crew_merges m ON m.task_id = e.merge_task_id
                     WHERE e.project_id = ?1 AND m.merged_unix >= ?2
                       AND e.source = 'follow_up_fix' AND e.state != 'dismissed'",
                )?;
                for row in statement.query_map(params![project, since_unix], |row| row.get(0))? {
                    out.insert(row?);
                }
            }
            None => {
                let mut statement = conn.prepare(
                    "SELECT e.merge_task_id FROM crew_escapes e
                     JOIN crew_merges m ON m.task_id = e.merge_task_id
                     WHERE m.merged_unix >= ?1
                       AND e.source = 'follow_up_fix' AND e.state != 'dismissed'",
                )?;
                for row in statement.query_map([since_unix], |row| row.get(0))? {
                    out.insert(row?);
                }
            }
        }
        Ok(out)
    }
}
