use super::*;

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
}
