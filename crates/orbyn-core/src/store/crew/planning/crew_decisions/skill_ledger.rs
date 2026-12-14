//! Per-run skill read-proof ledger and verification-verdict store operations.

use orbyn_contracts::{CrewRunSkillLedgerEntry, SkillReadState, SkillSatisfiedState};
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::{audit, check_trusted};
use crate::error::{CoreError, Result};
use crate::store::Store;
use crate::util::{new_id, now};

impl Store {
    pub(crate) fn record_skill_read(&self, entry: &CrewRunSkillLedgerEntry) -> Result<()> {
        if entry.run_id.trim().is_empty() || entry.project_id.trim().is_empty() {
            return Ok(());
        }
        self.commit(|tx, _| {
            let trusted_live: bool = tx
                .query_row(
                    "SELECT trusted = 1 AND removed_at IS NULL FROM projects WHERE id = ?1",
                    [&entry.project_id],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?
                .unwrap_or(false);
            if !trusted_live {
                return Ok(());
            }
            let obligations_json = serde_json::to_string(&entry.obligations)?;
            tx.execute(
                "INSERT INTO crew_run_skill_ledger(
                    id, run_id, project_id, skill_name, skill_revision, selection_reason,
                    delivery_route, observed_read_state, obligations_json, satisfied_state, recorded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    entry.id,
                    entry.run_id,
                    entry.project_id,
                    entry.skill_name,
                    entry.skill_revision,
                    entry.selection_reason,
                    entry.delivery_route,
                    entry.observed_read_state.as_str(),
                    obligations_json,
                    entry.satisfied_state.as_str(),
                    entry.recorded_at,
                ],
            )?;
            Ok(())
        })
    }

    pub(crate) fn run_skill_reads(&self, run_id: &str) -> Result<Vec<CrewRunSkillLedgerEntry>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT id, run_id, project_id, skill_name, skill_revision, selection_reason,
                    delivery_route, observed_read_state, obligations_json, satisfied_state, recorded_at
             FROM crew_run_skill_ledger
             WHERE run_id = ?1
             ORDER BY recorded_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([run_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id,
                run_id,
                project_id,
                skill_name,
                skill_revision,
                selection_reason,
                delivery_route,
                observed_raw,
                obligations_json,
                satisfied_raw,
                recorded_at,
            ) = row?;
            let observed_read_state =
                SkillReadState::parse_str(&observed_raw).ok_or_else(|| {
                    CoreError::Internal(format!("invalid skill read state: {observed_raw}"))
                })?;
            let satisfied_state =
                SkillSatisfiedState::parse_str(&satisfied_raw).ok_or_else(|| {
                    CoreError::Internal(format!("invalid skill satisfied state: {satisfied_raw}"))
                })?;
            let obligations: Vec<String> = serde_json::from_str(&obligations_json)?;
            out.push(CrewRunSkillLedgerEntry {
                id,
                run_id,
                project_id,
                skill_name,
                skill_revision,
                selection_reason,
                delivery_route,
                observed_read_state,
                obligations,
                satisfied_state,
                recorded_at,
            });
        }
        Ok(out)
    }

    pub(crate) fn update_skill_obligation_verdict(
        &self,
        run_id: &str,
        project_id: &str,
        skill_name: &str,
        satisfied_state: SkillSatisfiedState,
    ) -> Result<()> {
        if run_id.trim().is_empty() || project_id.trim().is_empty() || skill_name.trim().is_empty()
        {
            return Ok(());
        }
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            // Hard rule 6: write append-only audit row BEFORE mutating state.
            audit(
                tx,
                project_id,
                "skill_verdict",
                json!({
                    "runId": run_id,
                    "skillName": skill_name,
                    "satisfiedState": satisfied_state.as_str(),
                }),
            )?;
            let updated = tx.execute(
                "UPDATE crew_run_skill_ledger
                 SET satisfied_state = ?1
                 WHERE run_id = ?2 AND project_id = ?3 AND skill_name = ?4",
                params![satisfied_state.as_str(), run_id, project_id, skill_name],
            )?;
            if updated == 0 {
                tx.execute(
                    "INSERT INTO crew_run_skill_ledger(
                        id, run_id, project_id, skill_name, skill_revision, selection_reason,
                        delivery_route, observed_read_state, obligations_json, satisfied_state, recorded_at
                     ) VALUES (?1, ?2, ?3, ?4, '', 'verification_verdict', 'verification', 'unobserved', '[]', ?5, ?6)",
                    params![
                        new_id(),
                        run_id,
                        project_id,
                        skill_name,
                        satisfied_state.as_str(),
                        now(),
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn decision_id_for_version(
        &self,
        project_id: &str,
        version_id: &str,
    ) -> Result<Option<String>> {
        let conn = self.reader();
        let id = conn
            .query_row(
                "SELECT v.decision_id
                 FROM crew_decision_versions v
                 JOIN crew_decisions d ON d.id = v.decision_id
                 WHERE v.project_id = ?1 AND v.id = ?2 AND d.deleted_at IS NULL",
                params![project_id, version_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(id)
    }
}
