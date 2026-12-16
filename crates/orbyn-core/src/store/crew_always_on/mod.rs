//! Durable state for Always-On Crew Observations and Single-Owner Runner Leases.
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.

mod leases;

use orbyn_contracts::{AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::{new_id, parse_time};

const MAX_OBSERVATIONS_PER_PROJECT: usize = 500;
pub(super) const MAX_LEASES_PER_PROJECT: usize = 500;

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

pub(super) fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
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

pub(super) fn check_trusted_conn(conn: &Connection, project_id: &str) -> Result<()> {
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

pub(super) fn audit(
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

pub(super) fn ts_lte(left: &str, right: &str) -> bool {
    match (parse_time(left), parse_time(right)) {
        (Some(l), Some(r)) => l <= r,
        _ => left <= right,
    }
}

pub(super) fn ts_gt(left: &str, right: &str) -> bool {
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
    ) -> Result<(AlwaysOnObservation, bool)> {
        let affected_json = serde_json::to_string(input.affected_decision_ids)
            .map_err(|e| CoreError::Internal(format!("serialize affected_decision_ids: {e}")))?;

        self.commit(|tx, _| {
            check_trusted(tx, input.project_id)?;

            let existing: Option<AlwaysOnObservation> = tx
                .query_row(
                    "SELECT id, project_id, kind, source_key, revision, dedup_key, summary, \
                     affected_decision_ids_json, evidence_uri, status, first_seen_at, \
                     last_seen_at, resolved_at \
                     FROM crew_always_on_observations \
                     WHERE project_id = ?1 AND dedup_key = ?2",
                    params![input.project_id, input.dedup_key],
                    |row| Ok(observation_from_row(row)),
                )
                .optional()?
                .transpose()?;

            if let Some(current) = &existing
                && (current.status == AlwaysOnObservationStatus::Dismissed
                    || ts_gt(&current.last_seen_at, input.observed_at))
            {
                return Ok((current.clone(), false));
            }

            let changed = existing.as_ref().is_none_or(|old| {
                old.revision != input.revision
                    || old.status != input.status
                    || old.kind != input.kind
            });
            let resolved_at = match input.status {
                AlwaysOnObservationStatus::Resolved => Some(input.observed_at.to_owned()),
                AlwaysOnObservationStatus::Open | AlwaysOnObservationStatus::UnknownCoverage => {
                    None
                }
                AlwaysOnObservationStatus::Dismissed => {
                    existing.as_ref().and_then(|e| e.resolved_at.clone())
                }
            };

            let (id, first_seen_at) = if let Some(current) = existing {
                let existing_id = current.id;
                let existing_first = current.first_seen_at;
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

            Ok((
                AlwaysOnObservation {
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
                },
                changed,
            ))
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
}
