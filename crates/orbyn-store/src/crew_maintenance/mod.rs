//! Durable state for Autonomous Engineering Maintenance & Continuous Verification (Phase 7).
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.
//! Disabling a feature watcher preserves all health state and verification evidence.

use orbyn_contracts::{CrewFeatureHealth, FeatureHealthState};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};

mod batch;

const MAX_FEATURES_PER_PROJECT: usize = 500;

/// Parameters for registering or updating a tracked feature's health record.
pub struct RegisterFeatureParams<'a> {
    pub id: &'a str,
    pub project_id: &'a str,
    pub feature_key: &'a str,
    pub title: &'a str,
    pub health_state: FeatureHealthState,
    pub bound_decision_ids: &'a [String],
    pub bound_check_ids: &'a [String],
    pub bound_paths: &'a [String],
    pub bound_design_frames: &'a [String],
    pub verified_revision: Option<&'a str>,
    pub watcher_enabled: bool,
    pub evidence_uri: Option<&'a str>,
    pub now_ts: &'a str,
}

/// Parameters for recording a deterministic revalidation check outcome.
pub struct RevalidateFeatureParams<'a> {
    pub project_id: &'a str,
    pub feature_id: &'a str,
    pub revision: &'a str,
    pub passed: bool,
    pub evidence_uri: Option<&'a str>,
    pub checked_at: &'a str,
}

/// Parameters for recording one allowed bounded repair proposal.
pub struct NewFeatureRepairProposal<'a> {
    pub id: &'a str,
    pub project_id: &'a str,
    pub feature_id: &'a str,
    pub feature_key: &'a str,
    pub title: &'a str,
    pub revision: &'a str,
    pub reason: &'a str,
    pub now_ts: &'a str,
}

/// One bounded repair proposal as the Needs you Inbox reads it.
pub struct FeatureRepairProposal {
    pub id: String,
    pub project_id: String,
    pub feature_id: String,
    pub feature_key: String,
    pub title: String,
    pub revision: String,
    pub attempt: u32,
    pub reason: String,
    pub created_at: String,
}

fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let owner = tx
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn check_trusted_conn(conn: &Connection, project_id: &str) -> Result<()> {
    let owner = conn
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(conn, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn audit(
    tx: &Transaction<'_>,
    project_id: &str,
    action: &str,
    actor: &str,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: format!("crew.maintenance.{action}"),
            target: project_id.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

fn parse_string_vec(raw: &str, field: &str) -> Result<Vec<String>> {
    serde_json::from_str(raw)
        .map_err(|err| CoreError::Internal(format!("invalid {field} json: {err}")))
}

fn feature_from_row(row: &rusqlite::Row<'_>) -> Result<CrewFeatureHealth> {
    let state_raw: String = row.get(4)?;
    let health_state = FeatureHealthState::parse_str(&state_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid feature health_state: {state_raw}")))?;
    let decisions_raw: String = row.get(5)?;
    let checks_raw: String = row.get(6)?;
    let paths_raw: String = row.get(7)?;
    let frames_raw: String = row.get(8)?;
    let repair_attempts: i64 = row.get(11)?;
    let watcher_enabled: i64 = row.get(12)?;
    Ok(CrewFeatureHealth {
        id: row.get(0)?,
        project_id: row.get(1)?,
        feature_key: row.get(2)?,
        title: row.get(3)?,
        health_state,
        bound_decision_ids: parse_string_vec(&decisions_raw, "bound_decision_ids")?,
        bound_check_ids: parse_string_vec(&checks_raw, "bound_check_ids")?,
        bound_paths: parse_string_vec(&paths_raw, "bound_paths")?,
        bound_design_frames: parse_string_vec(&frames_raw, "bound_design_frames")?,
        verified_revision: row.get(9)?,
        last_checked_at: row.get(10)?,
        repair_attempts_for_rev: u32::try_from(repair_attempts.max(0)).unwrap_or(0),
        watcher_enabled: watcher_enabled != 0,
        evidence_uri: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

fn fetch_feature(
    conn: &Connection,
    project_id: &str,
    feature_id: &str,
) -> Result<CrewFeatureHealth> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, feature_key, title, health_state,
                bound_decision_ids_json, bound_check_ids_json,
                bound_paths_json, bound_design_frames_json,
                verified_revision, last_checked_at, repair_attempts_for_rev,
                watcher_enabled, evidence_uri, created_at, updated_at
         FROM crew_feature_health
         WHERE project_id = ?1 AND id = ?2",
    )?;
    let mut rows = stmt.query(params![project_id, feature_id])?;
    match rows.next()? {
        Some(row) => feature_from_row(row),
        None => Err(CoreError::NotFound("feature_health".into())),
    }
}

fn fetch_feature_by_key(
    conn: &Connection,
    project_id: &str,
    feature_key: &str,
) -> Result<Option<CrewFeatureHealth>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, feature_key, title, health_state,
                bound_decision_ids_json, bound_check_ids_json,
                bound_paths_json, bound_design_frames_json,
                verified_revision, last_checked_at, repair_attempts_for_rev,
                watcher_enabled, evidence_uri, created_at, updated_at
         FROM crew_feature_health
         WHERE project_id = ?1 AND feature_key = ?2",
    )?;
    let mut rows = stmt.query(params![project_id, feature_key])?;
    match rows.next()? {
        Some(row) => Ok(Some(feature_from_row(row)?)),
        None => Ok(None),
    }
}

fn list_features_in_conn(conn: &Connection, project_id: &str) -> Result<Vec<CrewFeatureHealth>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, feature_key, title, health_state,
                bound_decision_ids_json, bound_check_ids_json,
                bound_paths_json, bound_design_frames_json,
                verified_revision, last_checked_at, repair_attempts_for_rev,
                watcher_enabled, evidence_uri, created_at, updated_at
         FROM crew_feature_health
         WHERE project_id = ?1
         ORDER BY updated_at DESC, id DESC
         LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![project_id, MAX_FEATURES_PER_PROJECT as i64])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(feature_from_row(row)?);
    }
    Ok(out)
}

impl Store {
    pub fn list_crew_feature_health(&self, project_id: &str) -> Result<Vec<CrewFeatureHealth>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        list_features_in_conn(&conn, project_id)
    }

    pub fn get_crew_feature_health(
        &self,
        project_id: &str,
        feature_id: &str,
    ) -> Result<CrewFeatureHealth> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        fetch_feature(&conn, project_id, feature_id)
    }

    pub fn upsert_crew_feature_health(
        &self,
        p: RegisterFeatureParams<'_>,
    ) -> Result<CrewFeatureHealth> {
        let decisions_json = serde_json::to_string(p.bound_decision_ids)?;
        let checks_json = serde_json::to_string(p.bound_check_ids)?;
        let paths_json = serde_json::to_string(p.bound_paths)?;
        let frames_json = serde_json::to_string(p.bound_design_frames)?;
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;
            let existing = fetch_feature_by_key(tx, p.project_id, p.feature_key)?;
            let target_id = existing
                .as_ref()
                .map(|row| row.id.clone())
                .unwrap_or_else(|| p.id.to_owned());
            if existing.is_none() {
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM crew_feature_health WHERE project_id = ?1",
                    [p.project_id],
                    |row| row.get(0),
                )?;
                if count >= MAX_FEATURES_PER_PROJECT as i64 {
                    return Err(CoreError::Invalid(format!(
                        "project feature health limit ({MAX_FEATURES_PER_PROJECT}) reached."
                    )));
                }
            }
            audit(
                tx,
                p.project_id,
                "register",
                "person",
                json!({
                    "featureId": target_id,
                    "featureKey": p.feature_key,
                    "healthState": p.health_state.as_str(),
                    "watcherEnabled": p.watcher_enabled,
                }),
            )?;
            let last_checked_at = p.verified_revision.map(|_| p.now_ts);
            tx.execute(
                "INSERT INTO crew_feature_health (
                    id, project_id, feature_key, title, health_state,
                    bound_decision_ids_json, bound_check_ids_json,
                    bound_paths_json, bound_design_frames_json,
                    verified_revision, last_checked_at, repair_attempts_for_rev,
                    watcher_enabled, evidence_uri, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13, ?14, ?15)
                 ON CONFLICT(project_id, feature_key) DO UPDATE SET
                    title = excluded.title,
                    health_state = excluded.health_state,
                    bound_decision_ids_json = excluded.bound_decision_ids_json,
                    bound_check_ids_json = excluded.bound_check_ids_json,
                    bound_paths_json = excluded.bound_paths_json,
                    bound_design_frames_json = excluded.bound_design_frames_json,
                    verified_revision = COALESCE(excluded.verified_revision, crew_feature_health.verified_revision),
                    last_checked_at = COALESCE(excluded.last_checked_at, crew_feature_health.last_checked_at),
                    watcher_enabled = excluded.watcher_enabled,
                    evidence_uri = COALESCE(excluded.evidence_uri, crew_feature_health.evidence_uri),
                    updated_at = excluded.updated_at",
                params![
                    target_id,
                    p.project_id,
                    p.feature_key,
                    p.title,
                    p.health_state.as_str(),
                    decisions_json,
                    checks_json,
                    paths_json,
                    frames_json,
                    p.verified_revision,
                    last_checked_at,
                    i64::from(p.watcher_enabled),
                    p.evidence_uri,
                    p.now_ts,
                    p.now_ts,
                ],
            )?;
            fetch_feature(tx, p.project_id, &target_id)
        })
    }

    pub fn mark_crew_feature_at_risk(
        &self,
        project_id: &str,
        feature_id: &str,
        reason: &str,
        updated_at: &str,
    ) -> Result<CrewFeatureHealth> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let current = fetch_feature(tx, project_id, feature_id)?;
            audit(
                tx,
                project_id,
                "mark_at_risk",
                "crew",
                json!({
                    "featureId": feature_id,
                    "previousState": current.health_state.as_str(),
                    "reason": reason,
                }),
            )?;
            tx.execute(
                "UPDATE crew_feature_health
                 SET health_state = 'at_risk', updated_at = ?1
                 WHERE project_id = ?2 AND id = ?3",
                params![updated_at, project_id, feature_id],
            )?;
            fetch_feature(tx, project_id, feature_id)
        })
    }

    pub fn record_crew_feature_revalidation(
        &self,
        p: RevalidateFeatureParams<'_>,
    ) -> Result<CrewFeatureHealth> {
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;
            let current = fetch_feature(tx, p.project_id, p.feature_id)?;
            let next_state = if p.passed {
                FeatureHealthState::Restored
            } else {
                FeatureHealthState::Invalidated
            };
            audit(
                tx,
                p.project_id,
                "revalidate",
                "crew",
                json!({
                    "featureId": p.feature_id,
                    "previousState": current.health_state.as_str(),
                    "nextState": next_state.as_str(),
                    "revision": p.revision,
                    "passed": p.passed,
                }),
            )?;
            if p.passed {
                tx.execute(
                    "UPDATE crew_feature_health
                     SET health_state = 'restored',
                         verified_revision = ?1,
                         last_checked_at = ?2,
                         repair_revision = NULL,
                         repair_attempts_for_rev = 0,
                         evidence_uri = COALESCE(?3, evidence_uri),
                         updated_at = ?2
                     WHERE project_id = ?4 AND id = ?5",
                    params![
                        p.revision,
                        p.checked_at,
                        p.evidence_uri,
                        p.project_id,
                        p.feature_id,
                    ],
                )?;
                tx.execute(
                    "UPDATE crew_feature_repair_proposals
                     SET status = 'done', updated_at = ?1
                     WHERE project_id = ?2 AND feature_id = ?3 AND status = 'open'",
                    params![p.checked_at, p.project_id, p.feature_id],
                )?;
            } else {
                tx.execute(
                    "UPDATE crew_feature_health
                     SET health_state = 'invalidated',
                         last_checked_at = ?1,
                         evidence_uri = COALESCE(?2, evidence_uri),
                         updated_at = ?1
                     WHERE project_id = ?3 AND id = ?4",
                    params![p.checked_at, p.evidence_uri, p.project_id, p.feature_id],
                )?;
            }
            fetch_feature(tx, p.project_id, p.feature_id)
        })
    }

    /// Atomically increments the bounded repair attempt and records the open proposal in the
    /// same transaction. Returns `(allowed, attempts, proposal_id)`.
    pub fn propose_crew_feature_repair(
        &self,
        project_id: &str,
        feature_id: &str,
        revision: &str,
        max_attempts: u32,
        updated_at: &str,
        proposal: &NewFeatureRepairProposal<'_>,
    ) -> Result<(bool, u32, Option<String>)> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let current = fetch_feature(tx, project_id, feature_id)?;
            let current_repair_rev: Option<String> = tx.query_row(
                "SELECT repair_revision FROM crew_feature_health WHERE project_id = ?1 AND id = ?2",
                params![project_id, feature_id],
                |row| row.get(0),
            )?;
            let same_revision = current_repair_rev.as_deref() == Some(revision);
            let prior_attempts = if same_revision {
                current.repair_attempts_for_rev
            } else {
                0
            };
            if prior_attempts >= max_attempts {
                audit(
                    tx,
                    project_id,
                    "repair_capped",
                    "crew",
                    json!({
                        "featureId": feature_id,
                        "revision": revision,
                        "attempts": prior_attempts,
                        "maxAttempts": max_attempts,
                    }),
                )?;
                return Ok((false, prior_attempts, None));
            }
            let next_attempts = prior_attempts.saturating_add(1);
            audit(
                tx,
                project_id,
                "repair_proposed",
                "crew",
                json!({
                    "featureId": feature_id,
                    "revision": revision,
                    "attempt": next_attempts,
                    "maxAttempts": max_attempts,
                    "requiresIndependentReview": true,
                }),
            )?;
            tx.execute(
                "UPDATE crew_feature_health
                 SET repair_revision = ?1, repair_attempts_for_rev = ?2, updated_at = ?3
                 WHERE project_id = ?4 AND id = ?5",
                params![
                    revision,
                    i64::from(next_attempts),
                    updated_at,
                    project_id,
                    feature_id
                ],
            )?;
            tx.execute(
                "INSERT INTO crew_feature_repair_proposals (
                    id, project_id, feature_id, feature_key, title, revision,
                    attempt, reason, status, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9, ?9)",
                params![
                    proposal.id,
                    proposal.project_id,
                    proposal.feature_id,
                    proposal.feature_key,
                    proposal.title,
                    proposal.revision,
                    i64::from(next_attempts),
                    proposal.reason,
                    proposal.now_ts,
                ],
            )?;
            Ok((true, next_attempts, Some(proposal.id.to_owned())))
        })
    }

    /// Open bounded repair proposals, optionally narrowed to one project.
    pub fn open_crew_feature_repair_proposals(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<FeatureRepairProposal>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.project_id, p.feature_id, p.feature_key, p.title,
                    p.revision, p.attempt, p.reason, p.created_at
             FROM crew_feature_repair_proposals p
             JOIN crew_feature_health f
               ON f.id = p.feature_id AND f.project_id = p.project_id
             WHERE p.status = 'open'
               AND (?1 IS NULL OR p.project_id = ?1)
             ORDER BY p.created_at DESC, p.id DESC
             LIMIT 200",
        )?;
        let rows = stmt.query_map(params![project_id], |row| {
            let attempt: i64 = row.get(6)?;
            Ok(FeatureRepairProposal {
                id: row.get(0)?,
                project_id: row.get(1)?,
                feature_id: row.get(2)?,
                feature_key: row.get(3)?,
                title: row.get(4)?,
                revision: row.get(5)?,
                attempt: u32::try_from(attempt.max(0)).unwrap_or(0),
                reason: row.get(7)?,
                created_at: row.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn set_crew_feature_watcher_enabled(
        &self,
        project_id: &str,
        feature_id: &str,
        enabled: bool,
        actor: &str,
        updated_at: &str,
    ) -> Result<CrewFeatureHealth> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            fetch_feature(tx, project_id, feature_id)?;
            audit(
                tx,
                project_id,
                "set_watcher",
                actor,
                json!({
                    "featureId": feature_id,
                    "watcherEnabled": enabled,
                }),
            )?;
            // Only toggles watcher_enabled; preserves all health_state, verified_revision,
            // last_checked_at, and evidence_uri fields.
            tx.execute(
                "UPDATE crew_feature_health
                 SET watcher_enabled = ?1, updated_at = ?2
                 WHERE project_id = ?3 AND id = ?4",
                params![i64::from(enabled), updated_at, project_id, feature_id],
            )?;
            fetch_feature(tx, project_id, feature_id)
        })
    }
}
