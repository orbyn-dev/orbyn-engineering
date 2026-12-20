//! Durable Living Engineering Memory: versioned project decisions, scopes,
//! verification evidence, and per-run skill read-proof telemetry.
//! Every mutation checks project trust and writes an append-only audit row BEFORE mutating.

mod list_ops;
mod skill_ledger;
mod store_ops;

use std::collections::HashSet;

use orbyn_contracts::{
    AttachDecisionEvidenceRequest, CrewDecision, CrewDecisionEvidence, CrewDecisionScope,
    CrewDecisionScopeInput, CrewDecisionVersion, DecisionEvidenceCheckKind, DecisionEvidenceResult,
    DecisionLifecycleState, DecisionScopeKind, DecisionSourceKind, RecordDecisionRequest,
    SupersedeDecisionRequest,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const MAX_DECISIONS_PER_PROJECT: i64 = 500;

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

pub(super) fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    check_trusted_conn(tx, project_id)
}

pub(super) fn audit(
    tx: &Transaction<'_>,
    project_id: &str,
    action: &str,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: "local_caller".into(),
            action: format!("crew.decisions.{action}"),
            target: project_id.into(),
            source: "crew".into(),
            decision: None,
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

pub(super) fn load_scopes(conn: &Connection, version_id: &str) -> Result<Vec<CrewDecisionScope>> {
    let mut stmt = conn.prepare(
        "SELECT id, decision_version_id, scope_kind, scope_value, created_at
         FROM crew_decision_scopes
         WHERE decision_version_id = ?1
         ORDER BY created_at ASC, id ASC",
    )?;
    let rows = stmt.query_map([version_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, decision_version_id, kind_raw, scope_value, created_at) = row?;
        let scope_kind = DecisionScopeKind::parse_str(&kind_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision scope kind: {kind_raw}"))
        })?;
        out.push(CrewDecisionScope {
            id,
            decision_version_id,
            scope_kind,
            scope_value,
            created_at,
        });
    }
    Ok(out)
}

pub(super) fn load_evidence(
    conn: &Connection,
    version_id: &str,
) -> Result<Vec<CrewDecisionEvidence>> {
    let mut stmt = conn.prepare(
        "SELECT id, decision_version_id, check_id, check_kind, tested_revision, config_digest,
                result, evidence_uri, recorded_at
         FROM crew_decision_evidence
         WHERE decision_version_id = ?1
         ORDER BY recorded_at DESC, rowid DESC",
    )?;
    let rows = stmt.query_map([version_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, String>(8)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            decision_version_id,
            check_id,
            kind_raw,
            tested_revision,
            config_digest,
            result_raw,
            evidence_uri,
            recorded_at,
        ) = row?;
        let check_kind = DecisionEvidenceCheckKind::parse_str(&kind_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision evidence check kind: {kind_raw}"))
        })?;
        let result = DecisionEvidenceResult::parse_str(&result_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision evidence result: {result_raw}"))
        })?;
        out.push(CrewDecisionEvidence {
            id,
            decision_version_id,
            check_id,
            check_kind,
            tested_revision,
            config_digest,
            result,
            evidence_uri,
            recorded_at,
        });
    }
    Ok(out)
}

pub(super) fn load_versions(
    conn: &Connection,
    decision_id: &str,
) -> Result<Vec<CrewDecisionVersion>> {
    let mut stmt = conn.prepare(
        "SELECT id, decision_id, version_num, predecessor_version_id, rule_summary, choice_kind,
                rationale, assumptions_json, invalidation_conditions_json, lifecycle_state,
                source_kind, source_ref_id, origin_revision, approved_by, created_at
         FROM crew_decision_versions
         WHERE decision_id = ?1
         ORDER BY version_num ASC",
    )?;
    let rows = stmt.query_map([decision_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, String>(10)?,
            row.get::<_, Option<String>>(11)?,
            row.get::<_, String>(12)?,
            row.get::<_, String>(13)?,
            row.get::<_, String>(14)?,
        ))
    })?;
    let mut versions = Vec::new();
    for row in rows {
        let (
            id,
            decision_id,
            version_num,
            predecessor_version_id,
            rule_summary,
            choice_kind,
            rationale,
            assumptions_json,
            invalidation_conditions_json,
            lifecycle_raw,
            source_raw,
            source_ref_id,
            origin_revision,
            approved_by,
            created_at,
        ) = row?;
        let lifecycle_state =
            DecisionLifecycleState::parse_str(&lifecycle_raw).ok_or_else(|| {
                CoreError::Internal(format!("invalid decision lifecycle state: {lifecycle_raw}"))
            })?;
        let source_kind = DecisionSourceKind::parse_str(&source_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision source kind: {source_raw}"))
        })?;
        let assumptions: Vec<String> = serde_json::from_str(&assumptions_json)?;
        let invalidation_conditions: Vec<String> =
            serde_json::from_str(&invalidation_conditions_json)?;
        let scopes = load_scopes(conn, &id)?;
        let evidence = load_evidence(conn, &id)?;
        versions.push(CrewDecisionVersion {
            id,
            decision_id,
            version_num,
            predecessor_version_id,
            rule_summary,
            choice_kind,
            rationale,
            assumptions,
            invalidation_conditions,
            lifecycle_state,
            source_kind,
            source_ref_id,
            origin_revision,
            approved_by,
            created_at,
            scopes,
            evidence,
        });
    }
    Ok(versions)
}

pub(super) fn load_decision(
    conn: &Connection,
    project_id: &str,
    decision_id: &str,
) -> Result<CrewDecision> {
    let row = conn
        .query_row(
            "SELECT id, project_id, domain, setting_key, title, current_version_id,
                    created_at, updated_at, deleted_at
             FROM crew_decisions
             WHERE project_id = ?1 AND id = ?2 AND deleted_at IS NULL",
            params![project_id, decision_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("decision".into()))?;
    let (
        id,
        project_id,
        domain,
        setting_key,
        title,
        current_version_id,
        created_at,
        updated_at,
        deleted_at,
    ) = row;
    let versions = load_versions(conn, &id)?;
    let current_version = current_version_id
        .as_deref()
        .and_then(|cid| versions.iter().find(|v| v.id == cid).cloned());
    Ok(CrewDecision {
        id,
        project_id,
        domain,
        setting_key,
        title,
        current_version_id,
        current_version,
        versions,
        created_at,
        updated_at,
        deleted_at,
    })
}

pub(super) fn insert_scopes(
    tx: &Transaction<'_>,
    version_id: &str,
    project_id: &str,
    scopes: &[CrewDecisionScopeInput],
    ts: &str,
) -> Result<()> {
    let mut seen = HashSet::new();
    for scope in scopes {
        let value = scope.scope_value.trim();
        if value.is_empty() {
            continue;
        }
        let key = (scope.scope_kind, value.to_owned());
        if !seen.insert(key) {
            continue;
        }
        tx.execute(
            "INSERT INTO crew_decision_scopes(id, decision_version_id, project_id, scope_kind, scope_value, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new_id(),
                version_id,
                project_id,
                scope.scope_kind.as_str(),
                value,
                ts,
            ],
        )?;
    }
    Ok(())
}

pub struct InitialEvidence<'a> {
    pub check_id: &'a str,
    pub check_kind: DecisionEvidenceCheckKind,
    pub tested_revision: &'a str,
    pub config_digest: &'a str,
    pub result: DecisionEvidenceResult,
    pub evidence_uri: Option<&'a str>,
}

/// Inserts or idempotently returns an existing active project decision within an open transaction.
/// Caller is responsible for having verified input safety; this verifies trust and writes audit first.
pub fn record_decision_in_tx(
    tx: &Transaction<'_>,
    project_id: &str,
    req: &RecordDecisionRequest,
    approved_by: &str,
    initial_evidence: Option<InitialEvidence<'_>>,
) -> Result<CrewDecision> {
    check_trusted(tx, project_id)?;

    // Idempotent check: repeating the exact same save returns the existing decision.
    let existing_id: Option<String> = tx
        .query_row(
            "SELECT d.id
             FROM crew_decisions d
             JOIN crew_decision_versions v ON v.id = d.current_version_id
             WHERE d.project_id = ?1
               AND d.deleted_at IS NULL
               AND d.domain = ?2
               AND d.setting_key IS ?3
               AND v.choice_kind = ?4
               AND v.rule_summary = ?5
               AND v.source_ref_id IS ?6
             LIMIT 1",
            params![
                project_id,
                req.domain,
                req.setting_key.as_deref(),
                req.choice_kind,
                req.rule_summary,
                req.source_ref_id.as_deref(),
            ],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing_id {
        return load_decision(tx, project_id, &id);
    }

    let count: i64 = tx.query_row(
        "SELECT count(*) FROM crew_decisions WHERE project_id = ?1 AND deleted_at IS NULL",
        [project_id],
        |row| row.get(0),
    )?;
    if count >= MAX_DECISIONS_PER_PROJECT {
        return Err(CoreError::Invalid(
            "Delete an older project decision before recording another.".into(),
        ));
    }

    let decision_id = new_id();
    let version_id = new_id();
    let ts = now();
    let source_kind = req.source_kind.unwrap_or(DecisionSourceKind::PersonDirect);
    let origin_revision = req
        .origin_revision
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("unversioned");
    let assumptions_json = serde_json::to_string(&req.assumptions.clone().unwrap_or_default())?;
    let invalidation_json =
        serde_json::to_string(&req.invalidation_conditions.clone().unwrap_or_default())?;
    let rationale = req.rationale.as_deref().unwrap_or("");
    let initial_lifecycle = match initial_evidence.as_ref().map(|e| e.result) {
        Some(DecisionEvidenceResult::Pass) => DecisionLifecycleState::Applicable,
        Some(DecisionEvidenceResult::Fail) => DecisionLifecycleState::Contradicted,
        Some(DecisionEvidenceResult::Unknown) | None => DecisionLifecycleState::Recorded,
    };

    // Hard rule 6: write append-only audit row BEFORE mutating state.
    audit(
        tx,
        project_id,
        "record",
        json!({
            "decisionId": decision_id,
            "versionId": version_id,
            "domain": req.domain,
            "settingKey": req.setting_key,
            "choiceKind": req.choice_kind,
            "sourceKind": source_kind.as_str(),
        }),
    )?;

    tx.execute(
        "INSERT INTO crew_decisions(id, project_id, domain, setting_key, title, current_version_id, created_at, updated_at, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?6, NULL)",
        params![
            decision_id,
            project_id,
            req.domain,
            req.setting_key.as_deref(),
            req.title,
            ts,
        ],
    )?;

    tx.execute(
        "INSERT INTO crew_decision_versions(
            id, decision_id, project_id, version_num, predecessor_version_id, rule_summary,
            choice_kind, rationale, assumptions_json, invalidation_conditions_json,
            lifecycle_state, source_kind, source_ref_id, origin_revision, approved_by, created_at
         ) VALUES (?1, ?2, ?3, 1, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            version_id,
            decision_id,
            project_id,
            req.rule_summary,
            req.choice_kind,
            rationale,
            assumptions_json,
            invalidation_json,
            initial_lifecycle.as_str(),
            source_kind.as_str(),
            req.source_ref_id.as_deref(),
            origin_revision,
            approved_by,
            ts,
        ],
    )?;

    tx.execute(
        "UPDATE crew_decisions SET current_version_id = ?1 WHERE id = ?2 AND project_id = ?3",
        params![version_id, decision_id, project_id],
    )?;

    let mut scopes = req.scopes.clone().unwrap_or_default();
    if let Some(setting_key) = req.setting_key.as_deref()
        && !setting_key.trim().is_empty()
    {
        scopes.push(CrewDecisionScopeInput {
            scope_kind: DecisionScopeKind::SettingKey,
            scope_value: setting_key.trim().to_owned(),
        });
    }
    insert_scopes(tx, &version_id, project_id, &scopes, &ts)?;

    if let Some(ev) = initial_evidence {
        tx.execute(
            "INSERT INTO crew_decision_evidence(
                id, decision_version_id, project_id, check_id, check_kind,
                tested_revision, config_digest, result, evidence_uri, recorded_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new_id(),
                version_id,
                project_id,
                ev.check_id,
                ev.check_kind.as_str(),
                ev.tested_revision,
                ev.config_digest,
                ev.result.as_str(),
                ev.evidence_uri,
                ts,
            ],
        )?;
    }

    load_decision(tx, project_id, &decision_id)
}
