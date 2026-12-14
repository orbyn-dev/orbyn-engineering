//! Durable Living Engineering Memory: versioned project decisions, scopes,
//! verification evidence, and per-run skill read-proof telemetry.
//! Every mutation checks project trust and writes an append-only audit row BEFORE mutating.

use std::collections::HashSet;

use orbyn_contracts::{
    AttachDecisionEvidenceRequest, CrewDecision, CrewDecisionEvidence, CrewDecisionScope,
    CrewDecisionScopeInput, CrewDecisionVersion, CrewRunSkillLedgerEntry,
    DecisionEvidenceCheckKind, DecisionEvidenceResult, DecisionLifecycleState, DecisionScopeKind,
    DecisionSourceKind, RecordDecisionRequest, SkillReadState, SkillSatisfiedState,
    SupersedeDecisionRequest,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const MAX_DECISIONS_PER_PROJECT: i64 = 500;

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

fn audit(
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

fn load_scopes(conn: &Connection, version_id: &str) -> Result<Vec<CrewDecisionScope>> {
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

fn load_evidence(conn: &Connection, version_id: &str) -> Result<Vec<CrewDecisionEvidence>> {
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

fn load_versions(conn: &Connection, decision_id: &str) -> Result<Vec<CrewDecisionVersion>> {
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

fn load_decision(conn: &Connection, project_id: &str, decision_id: &str) -> Result<CrewDecision> {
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

fn insert_scopes(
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

pub(crate) struct InitialEvidence<'a> {
    pub check_id: &'a str,
    pub check_kind: DecisionEvidenceCheckKind,
    pub tested_revision: &'a str,
    pub config_digest: &'a str,
    pub result: DecisionEvidenceResult,
    pub evidence_uri: Option<&'a str>,
}

/// Inserts or idempotently returns an existing active project decision within an open transaction.
/// Caller is responsible for having verified input safety; this verifies trust and writes audit first.
pub(crate) fn record_decision_in_tx(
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

impl Store {
    pub(crate) fn list_decisions(&self, project_id: &str) -> Result<Vec<CrewDecision>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT id FROM crew_decisions
             WHERE project_id = ?1 AND deleted_at IS NULL
             ORDER BY updated_at DESC, id DESC",
        )?;
        let ids: Vec<String> = stmt
            .query_map([project_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(load_decision(&conn, project_id, &id)?);
        }
        Ok(out)
    }

    /// Fail-closed read for deterministic task resolution: returns empty when the project
    /// does not exist, was removed, or is untrusted.
    pub(crate) fn list_active_decisions_if_trusted(
        &self,
        project_id: &str,
    ) -> Result<Vec<CrewDecision>> {
        let conn = self.reader();
        let trusted: Option<(i64, Option<String>)> = conn
            .query_row(
                "SELECT trusted, removed_at FROM projects WHERE id = ?1",
                [project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match trusted {
            Some((1, None)) => {}
            _ => return Ok(Vec::new()),
        }
        drop(conn);
        self.list_decisions(project_id)
    }

    pub(crate) fn record_decision(
        &self,
        project_id: &str,
        req: &RecordDecisionRequest,
        approved_by: &str,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| record_decision_in_tx(tx, project_id, req, approved_by, None))
    }

    pub(crate) fn supersede_decision(
        &self,
        project_id: &str,
        decision_id: &str,
        req: &SupersedeDecisionRequest,
        approved_by: &str,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let current = load_decision(tx, project_id, decision_id)?;
            let prev = current
                .current_version
                .as_ref()
                .ok_or_else(|| CoreError::NotFound("decision version".into()))?;
            let next_version_num = prev.version_num + 1;
            let new_version_id = new_id();
            let ts = now();
            let source_kind = req.source_kind.unwrap_or(DecisionSourceKind::PersonDirect);
            let origin_revision = req
                .origin_revision
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&prev.origin_revision);
            let assumptions_json =
                serde_json::to_string(&req.assumptions.clone().unwrap_or_default())?;
            let invalidation_json =
                serde_json::to_string(&req.invalidation_conditions.clone().unwrap_or_default())?;
            let rationale = req.rationale.as_deref().unwrap_or("");

            // Hard rule 6: audit BEFORE mutating.
            audit(
                tx,
                project_id,
                "supersede",
                json!({
                    "decisionId": decision_id,
                    "predecessorVersionId": prev.id,
                    "newVersionId": new_version_id,
                    "versionNum": next_version_num,
                    "choiceKind": req.choice_kind,
                }),
            )?;

            tx.execute(
                "UPDATE crew_decision_versions
                 SET lifecycle_state = 'superseded'
                 WHERE id = ?1 AND project_id = ?2",
                params![prev.id, project_id],
            )?;

            tx.execute(
                "INSERT INTO crew_decision_versions(
                    id, decision_id, project_id, version_num, predecessor_version_id, rule_summary,
                    choice_kind, rationale, assumptions_json, invalidation_conditions_json,
                    lifecycle_state, source_kind, source_ref_id, origin_revision, approved_by, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'recorded', ?11, ?12, ?13, ?14, ?15)",
                params![
                    new_version_id,
                    decision_id,
                    project_id,
                    next_version_num,
                    prev.id,
                    req.rule_summary,
                    req.choice_kind,
                    rationale,
                    assumptions_json,
                    invalidation_json,
                    source_kind.as_str(),
                    req.source_ref_id.as_deref(),
                    origin_revision,
                    approved_by,
                    ts,
                ],
            )?;

            tx.execute(
                "UPDATE crew_decisions
                 SET current_version_id = ?1, updated_at = ?2
                 WHERE id = ?3 AND project_id = ?4",
                params![new_version_id, ts, decision_id, project_id],
            )?;

            let scopes: Vec<CrewDecisionScopeInput> = match &req.scopes {
                Some(explicit) => explicit.clone(),
                None => prev
                    .scopes
                    .iter()
                    .map(|s| CrewDecisionScopeInput {
                        scope_kind: s.scope_kind,
                        scope_value: s.scope_value.clone(),
                    })
                    .collect(),
            };
            insert_scopes(tx, &new_version_id, project_id, &scopes, &ts)?;

            load_decision(tx, project_id, decision_id)
        })
    }

    pub(crate) fn attach_decision_evidence(
        &self,
        project_id: &str,
        decision_id: &str,
        req: &AttachDecisionEvidenceRequest,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let decision = load_decision(tx, project_id, decision_id)?;
            let target_version_id = req
                .version_id
                .as_deref()
                .or(decision.current_version_id.as_deref())
                .ok_or_else(|| CoreError::NotFound("decision version".into()))?;
            let version = decision
                .versions
                .iter()
                .find(|v| v.id == target_version_id)
                .ok_or_else(|| CoreError::NotFound("decision version".into()))?;

            let evidence_id = new_id();
            let ts = now();

            // Hard rule 6: audit BEFORE mutating.
            audit(
                tx,
                project_id,
                "evidence",
                json!({
                    "decisionId": decision_id,
                    "versionId": version.id,
                    "evidenceId": evidence_id,
                    "checkId": req.check_id,
                    "checkKind": req.check_kind.as_str(),
                    "testedRevision": req.tested_revision,
                    "result": req.result.as_str(),
                }),
            )?;

            tx.execute(
                "INSERT INTO crew_decision_evidence(
                    id, decision_version_id, project_id, check_id, check_kind,
                    tested_revision, config_digest, result, evidence_uri, recorded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    evidence_id,
                    version.id,
                    project_id,
                    req.check_id,
                    req.check_kind.as_str(),
                    req.tested_revision,
                    req.config_digest,
                    req.result.as_str(),
                    req.evidence_uri.as_deref(),
                    ts,
                ],
            )?;

            if version.lifecycle_state != DecisionLifecycleState::Superseded {
                let next_state = match req.result {
                    DecisionEvidenceResult::Pass => match version.lifecycle_state {
                        DecisionLifecycleState::Challenged
                        | DecisionLifecycleState::Contradicted => {
                            DecisionLifecycleState::Revalidated
                        }
                        DecisionLifecycleState::Recorded => DecisionLifecycleState::Applicable,
                        other => other,
                    },
                    DecisionEvidenceResult::Fail => DecisionLifecycleState::Contradicted,
                    DecisionEvidenceResult::Unknown => match version.lifecycle_state {
                        DecisionLifecycleState::Contradicted => {
                            DecisionLifecycleState::Contradicted
                        }
                        _ => DecisionLifecycleState::Challenged,
                    },
                };
                if next_state != version.lifecycle_state {
                    tx.execute(
                        "UPDATE crew_decision_versions
                         SET lifecycle_state = ?1
                         WHERE id = ?2 AND project_id = ?3",
                        params![next_state.as_str(), version.id, project_id],
                    )?;
                }
            }

            tx.execute(
                "UPDATE crew_decisions SET updated_at = ?1 WHERE id = ?2 AND project_id = ?3",
                params![ts, decision_id, project_id],
            )?;

            load_decision(tx, project_id, decision_id)
        })
    }

    pub(crate) fn delete_decision(&self, project_id: &str, decision_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM crew_decisions WHERE project_id = ?1 AND id = ?2",
                    params![project_id, decision_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(CoreError::NotFound("decision".into()));
            }
            // Hard rule 6: audit BEFORE mutating.
            audit(
                tx,
                project_id,
                "delete",
                json!({ "decisionId": decision_id }),
            )?;
            tx.execute(
                "DELETE FROM crew_decisions WHERE project_id = ?1 AND id = ?2",
                params![project_id, decision_id],
            )?;
            Ok(())
        })
    }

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
