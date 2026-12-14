//! Durable state for Single-Owner Always-On Runner Leases.
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.

use orbyn_contracts::{RunnerLease, RunnerLeaseSummary};
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::{
    AcquireLeaseParams, MAX_LEASES_PER_PROJECT, audit, check_trusted, check_trusted_conn, ts_gt,
    ts_lte,
};
use crate::error::Result;
use crate::store::Store;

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

fn lease_summary_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunnerLeaseSummary> {
    Ok(RunnerLeaseSummary {
        project_id: row.get(0)?,
        job_key: row.get(1)?,
        owner_host: row.get(2)?,
        acquired_at: row.get(3)?,
        expires_at: row.get(4)?,
        stuck_deadline_at: row.get(5)?,
    })
}

impl Store {
    pub fn list_runner_leases(&self, project_id: &str) -> Result<Vec<RunnerLeaseSummary>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT project_id, job_key, owner_host, acquired_at, expires_at, \
             stuck_deadline_at \
             FROM crew_runner_leases \
             WHERE project_id = ?1 \
             ORDER BY job_key ASC \
             LIMIT ?2",
        )?;
        let leases = stmt
            .query_map(
                params![project_id, MAX_LEASES_PER_PROJECT as i64],
                lease_summary_from_row,
            )?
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
                    "SELECT project_id, job_key, owner_host, lease_token, acquired_at, \
                     expires_at, stuck_deadline_at \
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
                    "SELECT project_id, job_key, owner_host, lease_token, acquired_at, \
                     expires_at, stuck_deadline_at \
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
