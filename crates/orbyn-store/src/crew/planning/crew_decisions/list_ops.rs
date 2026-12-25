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
    let mut version_rows = versions_stmt.query([project_id])?;
    while let Some(row) = version_rows.next()? {
        let version = decode_version_row(row)?;
        version_order
            .entry(version.decision_id.clone())
            .or_default()
            .push(version.id.clone());
        versions.insert(version.id.clone(), version);
    }

    let mut scopes_stmt = conn.prepare(
        "SELECT s.id, s.decision_version_id, s.scope_kind, s.scope_value, s.created_at
         FROM crew_decision_scopes s
         JOIN crew_decision_versions v ON v.id = s.decision_version_id
         JOIN crew_decisions d ON d.id = v.decision_id
         WHERE d.project_id = ?1 AND d.deleted_at IS NULL
         ORDER BY s.decision_version_id ASC, s.created_at ASC, s.id ASC",
    )?;
    let mut scope_rows = scopes_stmt.query([project_id])?;
    while let Some(row) = scope_rows.next()? {
        let scope = decode_scope_row(row)?;
        if let Some(version) = versions.get_mut(&scope.decision_version_id) {
            version.scopes.push(scope);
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
    let mut evidence_rows = evidence_stmt.query([project_id])?;
    while let Some(row) = evidence_rows.next()? {
        let evidence = decode_evidence_row(row)?;
        if let Some(version) = versions.get_mut(&evidence.decision_version_id) {
            version.evidence.push(evidence);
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
