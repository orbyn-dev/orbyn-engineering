use std::collections::HashMap;

use super::*;

pub(super) fn list_decisions_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<CrewDecision>> {
    struct DecisionRow {
        id: String,
        project_id: String,
        domain: String,
        setting_key: Option<String>,
        title: String,
        current_version_id: Option<String>,
        created_at: String,
        updated_at: String,
        deleted_at: Option<String>,
    }

    let mut decisions_stmt = conn.prepare(
        "SELECT id, project_id, domain, setting_key, title, current_version_id,
                created_at, updated_at, deleted_at
         FROM crew_decisions
         WHERE project_id = ?1 AND deleted_at IS NULL
         ORDER BY updated_at DESC, id DESC",
    )?;
    let decision_rows: Vec<DecisionRow> = decisions_stmt
        .query_map([project_id], |row| {
            Ok(DecisionRow {
                id: row.get(0)?,
                project_id: row.get(1)?,
                domain: row.get(2)?,
                setting_key: row.get(3)?,
                title: row.get(4)?,
                current_version_id: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
                deleted_at: row.get(8)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;

    let mut versions: HashMap<String, CrewDecisionVersion> = HashMap::new();
    let mut version_order: HashMap<String, Vec<String>> = HashMap::new();
    let mut versions_stmt = conn.prepare(
        "SELECT v.id, v.decision_id, v.version_num, v.predecessor_version_id,
                v.rule_summary, v.choice_kind, v.rationale, v.assumptions_json,
                v.invalidation_conditions_json, v.lifecycle_state, v.source_kind,
                v.source_ref_id, v.origin_revision, v.approved_by, v.created_at
         FROM crew_decision_versions v
         JOIN crew_decisions d ON d.id = v.decision_id
         WHERE d.project_id = ?1 AND d.deleted_at IS NULL
         ORDER BY v.decision_id ASC, v.version_num ASC",
    )?;
    let version_rows: Vec<_> = versions_stmt
        .query_map([project_id], |row| {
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
        })?
        .collect::<std::result::Result<_, _>>()?;
    for row in version_rows {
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
        ) = row;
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
        version_order
            .entry(decision_id.clone())
            .or_default()
            .push(id.clone());
        versions.insert(
            id.clone(),
            CrewDecisionVersion {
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
                scopes: Vec::new(),
                evidence: Vec::new(),
            },
        );
    }

    let mut scopes_stmt = conn.prepare(
        "SELECT s.id, s.decision_version_id, s.scope_kind, s.scope_value, s.created_at
         FROM crew_decision_scopes s
         JOIN crew_decision_versions v ON v.id = s.decision_version_id
         JOIN crew_decisions d ON d.id = v.decision_id
         WHERE d.project_id = ?1 AND d.deleted_at IS NULL
         ORDER BY s.decision_version_id ASC, s.created_at ASC, s.id ASC",
    )?;
    let scope_rows: Vec<_> = scopes_stmt
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    for row in scope_rows {
        let (id, decision_version_id, kind_raw, scope_value, created_at) = row;
        let scope_kind = DecisionScopeKind::parse_str(&kind_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision scope kind: {kind_raw}"))
        })?;
        if let Some(version) = versions.get_mut(&decision_version_id) {
            version.scopes.push(CrewDecisionScope {
                id,
                decision_version_id,
                scope_kind,
                scope_value,
                created_at,
            });
        }
    }

    let mut evidence_stmt = conn.prepare(
        "SELECT e.id, e.decision_version_id, e.check_id, e.check_kind, e.tested_revision,
                e.config_digest, e.result, e.evidence_uri, e.recorded_at
         FROM crew_decision_evidence e
         JOIN crew_decision_versions v ON v.id = e.decision_version_id
         JOIN crew_decisions d ON d.id = v.decision_id
         WHERE d.project_id = ?1 AND d.deleted_at IS NULL
         ORDER BY e.decision_version_id ASC, e.recorded_at DESC, e.rowid DESC",
    )?;
    let evidence_rows: Vec<_> = evidence_stmt
        .query_map([project_id], |row| {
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
        })?
        .collect::<std::result::Result<_, _>>()?;
    for row in evidence_rows {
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
        ) = row;
        let check_kind = DecisionEvidenceCheckKind::parse_str(&kind_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision evidence check kind: {kind_raw}"))
        })?;
        let result = DecisionEvidenceResult::parse_str(&result_raw).ok_or_else(|| {
            CoreError::Internal(format!("invalid decision evidence result: {result_raw}"))
        })?;
        if let Some(version) = versions.get_mut(&decision_version_id) {
            version.evidence.push(CrewDecisionEvidence {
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
    }

    let mut out = Vec::with_capacity(decision_rows.len());
    for row in decision_rows {
        let ordered = version_order.remove(&row.id).unwrap_or_default();
        let decision_versions: Vec<CrewDecisionVersion> = ordered
            .into_iter()
            .filter_map(|id| versions.remove(&id))
            .collect();
        let current_version = row
            .current_version_id
            .as_deref()
            .and_then(|id| decision_versions.iter().find(|v| v.id == id).cloned());
        out.push(CrewDecision {
            id: row.id,
            project_id: row.project_id,
            domain: row.domain,
            setting_key: row.setting_key,
            title: row.title,
            current_version_id: row.current_version_id,
            current_version,
            versions: decision_versions,
            created_at: row.created_at,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        });
    }
    Ok(out)
}
