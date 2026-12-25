//! Durable local retention tombstones for pruned Crew evidence artifact blobs.
//! Content-addressed `crew_evidence` rows stay immutable and keep their hashes; this table
//! records when and why a task's local artifact files were removed.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::FlowArtifactPrunedReason;
use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::crew::{CrewTask, task_row};
use super::{AuditRecord, Store, insert_audit, parse_wire, wire_name};
use crate::error::{CoreError, Result};
use crate::util::primitives::crew_lifecycle as lifecycle;

impl Store {
    /// Returns every pruned artifact hash for `task_id` mapped to `(pruned_at, pruned_reason)`.
    pub fn crew_pruned_artifacts(
        &self,
        task_id: &str,
    ) -> Result<HashMap<String, (String, FlowArtifactPrunedReason)>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT hash, pruned_at, pruned_reason
             FROM crew_artifact_prunes
             WHERE task_id = ?1",
        )?;
        let rows = statement
            .query_map([task_id], |row| {
                let hash: String = row.get(0)?;
                let pruned_at: String = row.get(1)?;
                let reason = parse_wire(2, row.get::<_, String>(2)?)?;
                Ok((hash, (pruned_at, reason)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().collect())
    }

    /// Closed Crew tasks updated at or before `cutoff_iso` that still have at least one unpruned
    /// evidence artifact hash, excluding open tasks and tasks with any non-final linked fix task.
    pub fn crew_tasks_eligible_for_artifact_pruning(
        &self,
        cutoff_iso: &str,
    ) -> Result<Vec<CrewTask>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT t.* FROM crew_tasks t
             WHERE t.state IN ('passed', 'stopped', 'cancelled')
               AND (
                   (datetime(t.updated_at) IS NOT NULL AND datetime(?1) IS NOT NULL
                    AND datetime(t.updated_at) <= datetime(?1))
                   OR ((datetime(t.updated_at) IS NULL OR datetime(?1) IS NULL)
                    AND t.updated_at <= ?1)
               )
               AND EXISTS (
                   SELECT 1
                   FROM crew_evidence e, json_each(json_extract(e.body, '$.artifacts')) a
                   WHERE e.task_id = t.id
                     AND json_extract(a.value, '$.hash') IS NOT NULL
                     AND NOT EXISTS (
                         SELECT 1 FROM crew_artifact_prunes p
                         WHERE p.task_id = t.id
                           AND p.hash = json_extract(a.value, '$.hash')
                     )
               )
               AND NOT EXISTS (
                   SELECT 1 FROM crew_fixes f
                   JOIN crew_tasks ft ON ft.id = f.fix_task_id
                   WHERE f.subject_id = t.id
                     AND ft.state NOT IN ('passed', 'stopped', 'cancelled')
               )
               AND NOT EXISTS (
                   SELECT 1 FROM crew_fixes f
                   JOIN crew_tasks st ON st.id = f.subject_id
                   WHERE f.fix_task_id = t.id
                     AND st.state NOT IN ('passed', 'stopped', 'cancelled')
               )
             ORDER BY t.updated_at ASC, t.id ASC",
        )?;
        let candidates = statement
            .query_map([cutoff_iso], task_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let cutoff_dt = OffsetDateTime::parse(cutoff_iso, &Rfc3339).ok();
        Ok(candidates
            .into_iter()
            .filter(|task| {
                match (
                    OffsetDateTime::parse(&task.updated_at, &Rfc3339).ok(),
                    cutoff_dt,
                ) {
                    (Some(updated), Some(cutoff)) => updated <= cutoff,
                    _ => task.updated_at.as_str() <= cutoff_iso,
                }
            })
            .collect())
    }

    /// Records pruned artifact hashes for a closed Crew task inside a transaction after
    /// re-verifying the task and any linked fix tasks are in final states.
    pub fn record_crew_artifact_prune(
        &self,
        task_id: &str,
        hashes: &[String],
        pruned_at: &str,
        reason: FlowArtifactPrunedReason,
        actor: &str,
    ) -> Result<usize> {
        let reason_wire = wire_name(reason)?;
        self.commit(|tx, _| {
            let task = tx
                .query_row("SELECT * FROM crew_tasks WHERE id = ?1", [task_id], task_row)
                .optional()?
                .ok_or_else(|| CoreError::Invalid(format!("crew task {task_id} does not exist")))?;
            if !lifecycle::is_final(&task.state) {
                return Err(CoreError::Invalid(format!(
                    "crew task {task_id} is not closed"
                )));
            }
            {
                let mut fix_stmt = tx.prepare(
                    "SELECT ft.state FROM crew_fixes f
                     LEFT JOIN crew_tasks ft ON ft.id = f.fix_task_id
                     WHERE f.subject_id = ?1
                     UNION ALL
                     SELECT st.state FROM crew_fixes f
                     LEFT JOIN crew_tasks st ON st.id = f.subject_id
                     WHERE f.fix_task_id = ?1",
                )?;
                let fix_states = fix_stmt
                    .query_map([task_id], |row| row.get::<_, Option<String>>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if fix_states
                    .iter()
                    .any(|state| state.as_deref().is_none_or(|s| !lifecycle::is_final(s)))
                {
                    return Err(CoreError::Invalid(format!(
                        "crew task {task_id} has a non-final linked fix or subject task"
                    )));
                }
            }

            let mut existing = HashSet::new();
            {
                let mut pruned_stmt =
                    tx.prepare("SELECT hash FROM crew_artifact_prunes WHERE task_id = ?1")?;
                let rows = pruned_stmt
                    .query_map([task_id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                existing.extend(rows);
            }

            let mut seen = HashSet::new();
            let mut to_insert = Vec::new();
            for hash in hashes {
                if !hash.starts_with("sha256:") {
                    return Err(CoreError::Invalid(format!(
                        "invalid artifact hash {hash}"
                    )));
                }
                if seen.insert(hash.as_str()) && !existing.contains(hash.as_str()) {
                    to_insert.push(hash.as_str());
                }
            }
            if to_insert.is_empty() {
                return Ok(0);
            }

            let source = if actor.starts_with("system") {
                "system"
            } else if actor == "person" || actor == "user" {
                "user"
            } else {
                "core"
            };
            let audit_id = insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "crew.artifact.prune".to_owned(),
                    target: task_id.to_owned(),
                    decision: None,
                    source: source.to_owned(),
                    thread_id: None,
                    run_id: None,
                    detail: serde_json::json!({
                        "reason": reason_wire,
                        "pruned_at": pruned_at,
                        "count": to_insert.len(),
                        "hashes": to_insert,
                    }),
                },
            )?;

            let mut inserted = 0usize;
            for hash in to_insert {
                inserted += tx.execute(
                    "INSERT INTO crew_artifact_prunes (task_id, hash, pruned_at, pruned_reason, audit_id)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(task_id, hash) DO NOTHING",
                    params![task_id, hash, pruned_at, reason_wire, audit_id],
                )?;
            }
            Ok(inserted)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn record_crew_artifact_prune_rejects_fix_task_when_subject_is_non_final() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("prune.sqlite3"), "epoch-a").unwrap();
        let subject_id = format!("sha256:{:064x}", 1u32);
        let fix_id = format!("sha256:{:064x}", 2u32);
        let finding_id = format!("sha256:{:064x}", 3u32);
        let hash = format!("sha256:{:064x}", 4u32);
        {
            let conn = store.writer();
            conn.execute(
                "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at)
                 VALUES (?1, 'crew-1', 'run-1', 'running', '2026-12-04T10:00:00Z', '2026-12-04T10:00:00Z')",
                [&subject_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at)
                 VALUES (?1, 'crew-1', 'run-2', 'passed', '2026-12-04T10:00:00Z', '2026-12-04T10:00:00Z')",
                [&fix_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO crew_findings (id, task_id, subject_id, lane, round, fingerprint, body)
                 VALUES (?1, ?2, ?2, 'review', 1, 'fp-1', '{}')",
                params![finding_id, subject_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO crew_fixes (finding_id, subject_id, fix_task_id, fingerprint, created_at)
                 VALUES (?1, ?2, ?3, 'fp-1', '2026-12-04T10:00:00Z')",
                params![finding_id, subject_id, fix_id],
            )
            .unwrap();
        }

        let err = store
            .record_crew_artifact_prune(
                &fix_id,
                std::slice::from_ref(&hash),
                "2026-12-04T12:00:00Z",
                FlowArtifactPrunedReason::Retention,
                "system",
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");

        store
            .writer()
            .execute(
                "UPDATE crew_tasks SET state = 'passed' WHERE id = ?1",
                [&subject_id],
            )
            .unwrap();
        let inserted = store
            .record_crew_artifact_prune(
                &fix_id,
                std::slice::from_ref(&hash),
                "2026-12-04T12:00:00Z",
                FlowArtifactPrunedReason::Retention,
                "system",
            )
            .unwrap();
        assert_eq!(inserted, 1);
    }
}
