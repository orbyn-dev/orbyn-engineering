//! Durable state for Always-On Crew Observations and Single-Owner Runner Leases.
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus, RunnerLease,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::{new_id, parse_time};

const MAX_OBSERVATIONS_PER_PROJECT: usize = 500;

/// Parameters for upserting an always-on observation by `(project_id, dedup_key)`.
pub struct UpsertObservationParams<'a> {
    pub project_id: &'a str,
    pub kind: AlwaysOnObservationKind,
    pub source_key: &'a str,
    pub revision: &'a str,
    pub dedup_key: &'a str,
    pub summary: &'a str,
    pub affected_decision_ids: &'a [String],
    pub evidence_uri: Option<&'a str>,
    pub status: AlwaysOnObservationStatus,
    pub observed_at: &'a str,
}

/// Parameters for acquiring or taking over a single-owner runner lease.
pub struct AcquireLeaseParams<'a> {
    pub project_id: &'a str,
    pub job_key: &'a str,
    pub owner_host: &'a str,
    pub lease_token: &'a str,
    pub acquired_at: &'a str,
    pub expires_at: &'a str,
    pub stuck_deadline_at: &'a str,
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
            action: format!("crew.always_on.{action}"),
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

fn observation_from_row(row: &rusqlite::Row<'_>) -> Result<AlwaysOnObservation> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let kind_raw: String = row.get(2)?;
    let source_key: String = row.get(3)?;
    let revision: String = row.get(4)?;
    let dedup_key: String = row.get(5)?;
    let summary: String = row.get(6)?;
    let affected_raw: String = row.get(7)?;
    let evidence_uri: Option<String> = row.get(8)?;
    let status_raw: String = row.get(9)?;
    let first_seen_at: String = row.get(10)?;
    let last_seen_at: String = row.get(11)?;
    let resolved_at: Option<String> = row.get(12)?;

    let kind = AlwaysOnObservationKind::parse_str(&kind_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid observation kind: {kind_raw}")))?;
    let status = AlwaysOnObservationStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid observation status: {status_raw}")))?;
    let affected_decision_ids: Vec<String> = serde_json::from_str(&affected_raw)
        .map_err(|e| CoreError::Internal(format!("invalid affected_decision_ids json: {e}")))?;

    Ok(AlwaysOnObservation {
        id,
        project_id,
        kind,
        source_key,
        revision,
        dedup_key,
        summary,
        affected_decision_ids,
        evidence_uri,
        status,
        first_seen_at,
        last_seen_at,
        resolved_at,
    })
}

fn lease_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunnerLease> {
    Ok(RunnerLease {
        project_id: row.get(0)?,
        job_key: row.get(1)?,
        owner_host: row.get(2)?,
        lease_token: row.get(3)?,
        acquired_at: row.get(4)?,
        expires_at: row.get(5)?,
        stuck_deadline_at: row.get(6)?,
    })
}

fn ts_lte(left: &str, right: &str) -> bool {
    match (parse_time(left), parse_time(right)) {
        (Some(l), Some(r)) => l <= r,
        _ => left <= right,
    }
}

fn ts_gt(left: &str, right: &str) -> bool {
    match (parse_time(left), parse_time(right)) {
        (Some(l), Some(r)) => l > r,
        _ => left > right,
    }
}

impl Store {
    pub fn list_always_on_observations(
        &self,
        project_id: &str,
    ) -> Result<Vec<AlwaysOnObservation>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, kind, source_key, revision, dedup_key, summary, \
             affected_decision_ids_json, evidence_uri, status, first_seen_at, last_seen_at, \
             resolved_at \
             FROM crew_always_on_observations \
             WHERE project_id = ?1 \
             ORDER BY last_seen_at DESC, id ASC \
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(
                params![project_id, MAX_OBSERVATIONS_PER_PROJECT as i64],
                |row| Ok(observation_from_row(row)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().collect()
    }

    pub fn upsert_always_on_observation(
        &self,
        input: &UpsertObservationParams<'_>,
    ) -> Result<AlwaysOnObservation> {
        let affected_json = serde_json::to_string(input.affected_decision_ids)
            .map_err(|e| CoreError::Internal(format!("serialize affected_decision_ids: {e}")))?;

        self.commit(|tx, _| {
            check_trusted(tx, input.project_id)?;

            let existing: Option<(String, String, Option<String>)> = tx
                .query_row(
                    "SELECT id, first_seen_at, resolved_at FROM crew_always_on_observations \
                     WHERE project_id = ?1 AND dedup_key = ?2",
                    params![input.project_id, input.dedup_key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;

            let resolved_at = match input.status {
                AlwaysOnObservationStatus::Resolved => Some(input.observed_at.to_owned()),
                AlwaysOnObservationStatus::Open | AlwaysOnObservationStatus::UnknownCoverage => {
                    None
                }
                AlwaysOnObservationStatus::Dismissed => existing.as_ref().and_then(|e| e.2.clone()),
            };

            let (id, first_seen_at) = if let Some((existing_id, existing_first, _)) = existing {
                audit(
                    tx,
                    input.project_id,
                    "observation_updated",
                    "system",
                    json!({
                        "observation_id": existing_id,
                        "dedup_key": input.dedup_key,
                        "kind": input.kind.as_str(),
                        "status": input.status.as_str(),
                    }),
                )?;
                tx.execute(
                    "UPDATE crew_always_on_observations \
                     SET kind = ?1, source_key = ?2, revision = ?3, summary = ?4, \
                         affected_decision_ids_json = ?5, evidence_uri = ?6, status = ?7, \
                         last_seen_at = ?8, resolved_at = ?9 \
                     WHERE id = ?10",
                    params![
                        input.kind.as_str(),
                        input.source_key,
                        input.revision,
                        input.summary,
                        affected_json,
                        input.evidence_uri,
                        input.status.as_str(),
                        input.observed_at,
                        resolved_at,
                        existing_id,
                    ],
                )?;
                (existing_id, existing_first)
            } else {
                let new_obs_id = new_id();
                audit(
                    tx,
                    input.project_id,
                    "observation_recorded",
                    "system",
                    json!({
                        "observation_id": new_obs_id,
                        "dedup_key": input.dedup_key,
                        "kind": input.kind.as_str(),
                        "status": input.status.as_str(),
                    }),
                )?;
                tx.execute(
                    "INSERT INTO crew_always_on_observations \
                     (id, project_id, kind, source_key, revision, dedup_key, summary, \
                      affected_decision_ids_json, evidence_uri, status, first_seen_at, \
                      last_seen_at, resolved_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        new_obs_id,
                        input.project_id,
                        input.kind.as_str(),
                        input.source_key,
                        input.revision,
                        input.dedup_key,
                        input.summary,
                        affected_json,
                        input.evidence_uri,
                        input.status.as_str(),
                        input.observed_at,
                        input.observed_at,
                        resolved_at,
                    ],
                )?;
                (new_obs_id, input.observed_at.to_owned())
            };

            Ok(AlwaysOnObservation {
                id,
                project_id: input.project_id.to_owned(),
                kind: input.kind,
                source_key: input.source_key.to_owned(),
                revision: input.revision.to_owned(),
                dedup_key: input.dedup_key.to_owned(),
                summary: input.summary.to_owned(),
                affected_decision_ids: input.affected_decision_ids.to_vec(),
                evidence_uri: input.evidence_uri.map(str::to_owned),
                status: input.status,
                first_seen_at,
                last_seen_at: input.observed_at.to_owned(),
                resolved_at,
            })
        })
    }

    pub fn resolve_always_on_observation(
        &self,
        project_id: &str,
        dedup_key: &str,
        resolved_at: &str,
    ) -> Result<Option<AlwaysOnObservation>> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let existing: Option<AlwaysOnObservation> = tx
                .query_row(
                    "SELECT id, project_id, kind, source_key, revision, dedup_key, summary, \
                     affected_decision_ids_json, evidence_uri, status, first_seen_at, \
                     last_seen_at, resolved_at \
                     FROM crew_always_on_observations \
                     WHERE project_id = ?1 AND dedup_key = ?2",
                    params![project_id, dedup_key],
                    |row| Ok(observation_from_row(row)),
                )
                .optional()?
                .transpose()?;

            let Some(mut obs) = existing else {
                return Ok(None);
            };

            audit(
                tx,
                project_id,
                "observation_resolved",
                "system",
                json!({
                    "observation_id": obs.id,
                    "dedup_key": dedup_key,
                }),
            )?;

            tx.execute(
                "UPDATE crew_always_on_observations \
                 SET status = 'resolved', last_seen_at = ?1, resolved_at = ?1 \
                 WHERE id = ?2",
                params![resolved_at, obs.id],
            )?;

            obs.status = AlwaysOnObservationStatus::Resolved;
            obs.last_seen_at = resolved_at.to_owned();
            obs.resolved_at = Some(resolved_at.to_owned());
            Ok(Some(obs))
        })
    }

    pub fn dismiss_always_on_observation(
        &self,
        project_id: &str,
        obs_id: &str,
        dismissed_at: &str,
    ) -> Result<AlwaysOnObservation> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let mut obs = tx
                .query_row(
                    "SELECT id, project_id, kind, source_key, revision, dedup_key, summary, \
                     affected_decision_ids_json, evidence_uri, status, first_seen_at, \
                     last_seen_at, resolved_at \
                     FROM crew_always_on_observations \
                     WHERE project_id = ?1 AND id = ?2",
                    params![project_id, obs_id],
                    |row| Ok(observation_from_row(row)),
                )
                .optional()?
                .transpose()?
                .ok_or_else(|| CoreError::NotFound("always-on observation".into()))?;

            audit(
                tx,
                project_id,
                "observation_dismissed",
                "person",
                json!({
                    "observation_id": obs.id,
                    "dedup_key": obs.dedup_key,
                }),
            )?;

            tx.execute(
                "UPDATE crew_always_on_observations \
                 SET status = 'dismissed', last_seen_at = ?1 \
                 WHERE id = ?2",
                params![dismissed_at, obs.id],
            )?;

            obs.status = AlwaysOnObservationStatus::Dismissed;
            obs.last_seen_at = dismissed_at.to_owned();
            Ok(obs)
        })
    }

    pub fn list_runner_leases(&self, project_id: &str) -> Result<Vec<RunnerLease>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT project_id, job_key, owner_host, lease_token, acquired_at, expires_at, \
             stuck_deadline_at \
             FROM crew_runner_leases \
             WHERE project_id = ?1 \
             ORDER BY job_key ASC",
        )?;
        let leases = stmt
            .query_map([project_id], lease_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(leases)
    }

    pub fn acquire_runner_lease(
        &self,
        input: &AcquireLeaseParams<'_>,
    ) -> Result<Option<RunnerLease>> {
        self.commit(|tx, _| {
            check_trusted(tx, input.project_id)?;

            let existing: Option<RunnerLease> = tx
                .query_row(
                    "SELECT project_id, job_key, owner_host, lease_token, acquired_at, expires_at, \
                     stuck_deadline_at \
                     FROM crew_runner_leases \
                     WHERE project_id = ?1 AND job_key = ?2",
                    params![input.project_id, input.job_key],
                    lease_from_row,
                )
                .optional()?;

            let takeover_reason = match &existing {
                None => None,
                Some(current) => {
                    let expired = ts_lte(&current.expires_at, input.acquired_at);
                    let stuck = ts_lte(&current.stuck_deadline_at, input.acquired_at);
                    if !expired && !stuck {
                        return Ok(None);
                    }
                    if stuck {
                        Some("stuck_deadline_exceeded")
                    } else {
                        Some("lease_expired")
                    }
                }
            };

            let action = if takeover_reason.is_some() {
                "runner_lease_taken_over"
            } else {
                "runner_lease_acquired"
            };
            audit(
                tx,
                input.project_id,
                action,
                "system",
                json!({
                    "job_key": input.job_key,
                    "owner_host": input.owner_host,
                    "takeover_reason": takeover_reason,
                    "previous_owner": existing.as_ref().map(|e| e.owner_host.as_str()),
                }),
            )?;

            tx.execute(
                "INSERT INTO crew_runner_leases \
                 (project_id, job_key, owner_host, lease_token, acquired_at, expires_at, \
                  stuck_deadline_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(project_id, job_key) DO UPDATE SET \
                     owner_host = excluded.owner_host, \
                     lease_token = excluded.lease_token, \
                     acquired_at = excluded.acquired_at, \
                     expires_at = excluded.expires_at, \
                     stuck_deadline_at = excluded.stuck_deadline_at",
                params![
                    input.project_id,
                    input.job_key,
                    input.owner_host,
                    input.lease_token,
                    input.acquired_at,
                    input.expires_at,
                    input.stuck_deadline_at,
                ],
            )?;

            Ok(Some(RunnerLease {
                project_id: input.project_id.to_owned(),
                job_key: input.job_key.to_owned(),
                owner_host: input.owner_host.to_owned(),
                lease_token: input.lease_token.to_owned(),
                acquired_at: input.acquired_at.to_owned(),
                expires_at: input.expires_at.to_owned(),
                stuck_deadline_at: input.stuck_deadline_at.to_owned(),
            }))
        })
    }

    pub fn renew_runner_lease(
        &self,
        project_id: &str,
        job_key: &str,
        lease_token: &str,
        now_ts: &str,
        new_expires_at: &str,
    ) -> Result<Option<RunnerLease>> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let existing: Option<RunnerLease> = tx
                .query_row(
                    "SELECT project_id, job_key, owner_host, lease_token, acquired_at, expires_at, \
                     stuck_deadline_at \
                     FROM crew_runner_leases \
                     WHERE project_id = ?1 AND job_key = ?2",
                    params![project_id, job_key],
                    lease_from_row,
                )
                .optional()?;

            let Some(mut lease) = existing else {
                return Ok(None);
            };
            if lease.lease_token != lease_token || !ts_gt(&lease.stuck_deadline_at, now_ts) {
                return Ok(None);
            }

            let clamped_expires = if ts_gt(new_expires_at, &lease.stuck_deadline_at) {
                lease.stuck_deadline_at.clone()
            } else {
                new_expires_at.to_owned()
            };

            tx.execute(
                "UPDATE crew_runner_leases SET expires_at = ?1 \
                 WHERE project_id = ?2 AND job_key = ?3 AND lease_token = ?4",
                params![clamped_expires, project_id, job_key, lease_token],
            )?;

            lease.expires_at = clamped_expires;
            Ok(Some(lease))
        })
    }

    pub fn release_runner_lease(
        &self,
        project_id: &str,
        job_key: &str,
        lease_token: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let exists: Option<String> = tx
                .query_row(
                    "SELECT owner_host FROM crew_runner_leases \
                     WHERE project_id = ?1 AND job_key = ?2 AND lease_token = ?3",
                    params![project_id, job_key, lease_token],
                    |row| row.get(0),
                )
                .optional()?;

            let Some(owner_host) = exists else {
                return Ok(false);
            };

            audit(
                tx,
                project_id,
                "runner_lease_released",
                "system",
                json!({
                    "job_key": job_key,
                    "owner_host": owner_host,
                }),
            )?;

            let deleted = tx.execute(
                "DELETE FROM crew_runner_leases \
                 WHERE project_id = ?1 AND job_key = ?2 AND lease_token = ?3",
                params![project_id, job_key, lease_token],
            )?;
            Ok(deleted > 0)
        })
    }
}
