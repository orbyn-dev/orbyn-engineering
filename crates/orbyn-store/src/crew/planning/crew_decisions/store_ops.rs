use std::collections::HashSet;

use super::*;

impl Store {
    pub fn list_decisions(&self, project_id: &str) -> Result<Vec<CrewDecision>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        super::list_ops::list_decisions_conn(&conn, project_id)
    }

    /// Fail-closed read for deterministic task resolution: returns empty when the project
    /// does not exist, was removed, or is untrusted.
    pub fn list_active_decisions_if_trusted(&self, project_id: &str) -> Result<Vec<CrewDecision>> {
        let conn = self.reader();
        match check_trusted_conn(&conn, project_id) {
            Ok(()) => super::list_ops::list_decisions_conn(&conn, project_id),
            Err(
                CoreError::FolderUntrusted | CoreError::NotFound(_) | CoreError::ProjectRemoved(_),
            ) => Ok(Vec::new()),
            Err(err) => Err(err),
        }
    }

    pub fn record_decision(
        &self,
        project_id: &str,
        req: &RecordDecisionRequest,
        approved_by: &str,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| record_decision_in_tx(tx, project_id, req, approved_by, None))
    }

    pub fn supersede_decision(
        &self,
        project_id: &str,
        decision_id: &str,
        req: &SupersedeDecisionRequest,
        approved_by: &str,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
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
                serde_json::to_string(req.assumptions.as_deref().unwrap_or_default())?;
            let invalidation_json = serde_json::to_string(
                req.invalidation_conditions.as_deref().unwrap_or_default(),
            )?;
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

    pub fn attach_decision_evidence(
        &self,
        project_id: &str,
        decision_id: &str,
        req: &AttachDecisionEvidenceRequest,
    ) -> Result<CrewDecision> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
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

    pub fn delete_decision(&self, project_id: &str, decision_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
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
    pub fn decision_task_seen(&self, project_id: &str, task_key: &str) -> Result<HashSet<String>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT decision_version_id FROM crew_decision_task_seen
             WHERE project_id = ?1 AND task_key = ?2",
        )?;
        let seen = stmt
            .query_map(params![project_id, task_key], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<HashSet<_>, _>>()?;
        Ok(seen)
    }

    /// Remembers that a task has received these decision versions.
    pub fn record_decision_task_seen(
        &self,
        project_id: &str,
        task_key: &str,
        version_ids: &[String],
    ) -> Result<()> {
        if version_ids.is_empty() {
            return Ok(());
        }
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let ts = now();
            for version_id in version_ids {
                tx.execute(
                    "INSERT OR IGNORE INTO crew_decision_task_seen(
                        project_id, task_key, decision_version_id, seen_at
                     ) VALUES (?1, ?2, ?3, ?4)",
                    params![project_id, task_key, version_id, ts],
                )?;
            }
            Ok(())
        })
    }

    /// Transitions an active decision version to `challenged` when a matched task finds
    /// no current-revision verification. Audits before mutating (rule 6).
    pub fn challenge_decision_version(
        &self,
        project_id: &str,
        version_id: &str,
        reason: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT v.decision_id, v.lifecycle_state
                     FROM crew_decision_versions v
                     JOIN crew_decisions d ON d.id = v.decision_id
                     WHERE v.project_id = ?1 AND v.id = ?2 AND d.deleted_at IS NULL",
                    params![project_id, version_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((decision_id, lifecycle_raw)) = row else {
                return Ok(false);
            };
            let lifecycle = DecisionLifecycleState::parse_str(&lifecycle_raw).ok_or_else(|| {
                CoreError::Internal(format!("invalid decision lifecycle state: {lifecycle_raw}"))
            })?;
            if !matches!(
                lifecycle,
                DecisionLifecycleState::Recorded
                    | DecisionLifecycleState::Applicable
                    | DecisionLifecycleState::Revalidated
            ) {
                return Ok(false);
            }
            audit(
                tx,
                project_id,
                "challenge",
                json!({
                    "decisionId": decision_id,
                    "versionId": version_id,
                    "reason": reason,
                }),
            )?;
            let ts = now();
            tx.execute(
                "UPDATE crew_decision_versions
                 SET lifecycle_state = 'challenged'
                 WHERE id = ?1 AND project_id = ?2",
                params![version_id, project_id],
            )?;
            tx.execute(
                "UPDATE crew_decisions SET updated_at = ?1 WHERE id = ?2 AND project_id = ?3",
                params![ts, decision_id, project_id],
            )?;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewProject;
    use crate::testing::TempDir;

    fn sample_decision() -> RecordDecisionRequest {
        RecordDecisionRequest {
            domain: "settings".into(),
            setting_key: Some("notifications".into()),
            title: "Preserve user notification choice".into(),
            rule_summary: "Keep explicit user notification choice across default updates.".into(),
            choice_kind: "preserve".into(),
            rationale: None,
            assumptions: None,
            invalidation_conditions: None,
            source_kind: None,
            source_ref_id: None,
            origin_revision: Some("rev-1".into()),
            scopes: None,
        }
    }

    #[test]
    fn list_decisions_enforces_project_trust_and_liveness() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
        let project = store
            .add_project(NewProject {
                path: &dir.path().join("repo").to_string_lossy(),
                name: "DecisionsTrust",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        assert!(matches!(
            store.list_decisions(&project.id),
            Err(CoreError::FolderUntrusted)
        ));
        assert!(
            store
                .list_active_decisions_if_trusted(&project.id)
                .unwrap()
                .is_empty()
        );

        assert!(matches!(
            store.list_decisions("missing-project-id"),
            Err(CoreError::NotFound(_))
        ));
        assert!(
            store
                .list_active_decisions_if_trusted("missing-project-id")
                .unwrap()
                .is_empty()
        );

        store.trust_project(&project.id, "test").unwrap();
        let recorded = store
            .record_decision(&project.id, &sample_decision(), "person")
            .unwrap();
        let listed = store.list_decisions(&project.id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, recorded.id);
        let active = store.list_active_decisions_if_trusted(&project.id).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, recorded.id);

        store.untrust_project_for_test(&project.id);
        assert!(matches!(
            store.list_decisions(&project.id),
            Err(CoreError::FolderUntrusted)
        ));
        assert!(
            store
                .list_active_decisions_if_trusted(&project.id)
                .unwrap()
                .is_empty()
        );

        store.trust_project(&project.id, "test").unwrap();
        store
            .remove_project_keeping_threads(&project.id, "test")
            .unwrap();
        assert!(matches!(
            store.list_decisions(&project.id),
            Err(CoreError::ProjectRemoved(_))
        ));
        assert!(
            store
                .list_active_decisions_if_trusted(&project.id)
                .unwrap()
                .is_empty()
        );
    }
}
