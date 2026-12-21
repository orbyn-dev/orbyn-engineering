//! Atomic single-transaction persistence helpers for reviewable project rule proposals (#4448).
//!
//! Uses the existing project-scoped `memories` table (zero new SQLite migrations) with reserved
//! `saved_by = "crew-rule-proposal"`, isolated from ordinary Memory routes and counts. Every
//! state transition and conflict resolution executes inside a single immediate SQLite transaction.

use orbyn_contracts::{MemoryEntry, MemoryScope, MemoryStatus};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::memory::{
    COLUMNS, RULE_PROPOSAL_SAVED_BY, audit, memory_row, purge_expired, scope_str, status_str,
};
use crate::Store;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// Atomic update instructions returned by a conflict-resolution callback.
#[derive(Clone, Debug)]
pub struct RuleConflictDbUpdate {
    /// Optional `(why_json, next_status)` update for the existing rule (set when superseding).
    pub existing_update: Option<(String, MemoryStatus)>,
    /// Required `(why_json, next_status)` update for the proposed rule.
    pub proposed_why: String,
    pub proposed_status: MemoryStatus,
}

fn rule_missing() -> CoreError {
    CoreError::NotFound("project rule proposal".into())
}

fn read_live_rule(tx: &Transaction<'_>, id: &str) -> Result<MemoryEntry> {
    tx.query_row(
        &format!(
            "SELECT {COLUMNS} FROM memories
             WHERE id = ?1 AND deleted_at IS NULL
               AND scope = 'project' AND LOWER(saved_by) = LOWER(?2)"
        ),
        params![id, RULE_PROPOSAL_SAVED_BY],
        memory_row,
    )
    .optional()?
    .ok_or_else(rule_missing)
}

fn list_live_rules_tx(tx: &Transaction<'_>, project_id: &str) -> Result<Vec<MemoryEntry>> {
    let mut stmt = tx.prepare(&format!(
        "SELECT {COLUMNS} FROM memories
         WHERE deleted_at IS NULL
           AND scope = 'project'
           AND project_id = ?1
           AND LOWER(saved_by) = LOWER(?2)
         ORDER BY updated_at DESC, created_at DESC, id DESC"
    ))?;
    let rows = stmt
        .query_map(params![project_id, RULE_PROPOSAL_SAVED_BY], memory_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

impl Store {
    /// Inserts a new project-scoped rule proposal row in `memories` with `status = 'pending'`.
    pub fn create_rule_proposal_memory(
        &self,
        project_id: &str,
        title: &str,
        lesson: &str,
        why: &str,
    ) -> Result<MemoryEntry> {
        let id = new_id();
        let stamp = now();
        let scope = scope_str(MemoryScope::Project);
        let status = status_str(MemoryStatus::Pending);
        self.commit(|tx, _| {
            purge_expired(tx)?;
            audit(
                tx,
                "crew.rule_proposal.created",
                &id,
                json!({ "scope": scope, "project_id": project_id, "status": status }),
            )?;
            tx.execute(
                "INSERT INTO memories (id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    id,
                    title,
                    lesson,
                    why,
                    scope,
                    project_id,
                    RULE_PROPOSAL_SAVED_BY,
                    status,
                    stamp,
                ],
            )?;
            read_live_rule(tx, &id)
        })
    }

    /// Reads one live project rule proposal row by id.
    pub fn get_rule_proposal_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.reader()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM memories
                     WHERE id = ?1 AND deleted_at IS NULL
                       AND scope = 'project' AND LOWER(saved_by) = LOWER(?2)"
                ),
                params![id, RULE_PROPOSAL_SAVED_BY],
                memory_row,
            )
            .optional()?
            .ok_or_else(rule_missing)
    }

    /// Lists all live project rule proposal rows belonging strictly to `project_id`.
    pub fn list_rule_proposal_memories(&self, project_id: &str) -> Result<Vec<MemoryEntry>> {
        let reader = self.reader();
        let mut stmt = reader.prepare(&format!(
            "SELECT {COLUMNS} FROM memories
             WHERE deleted_at IS NULL
               AND scope = 'project'
               AND project_id = ?1
               AND LOWER(saved_by) = LOWER(?2)
             ORDER BY updated_at DESC, created_at DESC, id DESC"
        ))?;
        let rows = stmt
            .query_map(params![project_id, RULE_PROPOSAL_SAVED_BY], memory_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Atomically validates and transitions one project rule proposal inside a single immediate
    /// SQLite transaction (checking `rev`, state, and project-wide conflicts before updating both
    /// `why` and `status` together).
    pub fn transition_rule_proposal_memory<F>(
        &self,
        id: &str,
        audit_action: &str,
        next_status: MemoryStatus,
        transform: F,
    ) -> Result<MemoryEntry>
    where
        F: FnOnce(&MemoryEntry, &[MemoryEntry]) -> Result<String>,
    {
        let stamp = now();
        let next_status_str = status_str(next_status);
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let current = read_live_rule(tx, id)?;
            let project_id = current
                .project_id
                .as_deref()
                .ok_or_else(|| CoreError::Internal("rule proposal missing project_id".into()))?;
            let project_rows = list_live_rules_tx(tx, project_id)?;
            let next_why = transform(&current, &project_rows)?;
            audit(
                tx,
                audit_action,
                id,
                json!({ "project_id": project_id, "status": next_status_str }),
            )?;
            tx.execute(
                "UPDATE memories SET why = ?2, status = ?3, updated_at = ?4
                 WHERE id = ?1 AND deleted_at IS NULL AND LOWER(saved_by) = LOWER(?5)",
                params![id, next_why, next_status_str, stamp, RULE_PROPOSAL_SAVED_BY],
            )?;
            read_live_rule(tx, id)
        })
    }

    /// Atomically resolves a conflict between an existing active rule and a pending proposal
    /// inside a single immediate SQLite transaction (updating both rows' `why` and `status`
    /// together with zero TOCTOU or split-brain).
    pub fn resolve_rule_proposal_conflict_memory<F>(
        &self,
        existing_id: &str,
        proposed_id: &str,
        transform: F,
    ) -> Result<(MemoryEntry, MemoryEntry)>
    where
        F: FnOnce(&MemoryEntry, &MemoryEntry, &[MemoryEntry]) -> Result<RuleConflictDbUpdate>,
    {
        let stamp = now();
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let existing = read_live_rule(tx, existing_id)?;
            let proposed = read_live_rule(tx, proposed_id)?;
            let existing_project = existing
                .project_id
                .as_deref()
                .ok_or_else(|| CoreError::Internal("rule proposal missing project_id".into()))?;
            let proposed_project = proposed
                .project_id
                .as_deref()
                .ok_or_else(|| CoreError::Internal("rule proposal missing project_id".into()))?;
            if existing_project != proposed_project {
                return Err(CoreError::Invalid(
                    "Cannot resolve a conflict across different projects.".into(),
                ));
            }
            let project_rows = list_live_rules_tx(tx, existing_project)?;
            let update = transform(&existing, &proposed, &project_rows)?;

            if let Some((existing_why, existing_status)) = update.existing_update {
                let st = status_str(existing_status);
                audit(
                    tx,
                    "crew.rule_proposal.superseded",
                    existing_id,
                    json!({
                        "project_id": existing_project,
                        "status": st,
                        "superseded_by": proposed_id,
                    }),
                )?;
                tx.execute(
                    "UPDATE memories SET why = ?2, status = ?3, updated_at = ?4
                     WHERE id = ?1 AND deleted_at IS NULL AND LOWER(saved_by) = LOWER(?5)",
                    params![existing_id, existing_why, st, stamp, RULE_PROPOSAL_SAVED_BY],
                )?;
            }

            let proposed_st = status_str(update.proposed_status);
            audit(
                tx,
                "crew.rule_proposal.conflict_resolved",
                proposed_id,
                json!({
                    "project_id": proposed_project,
                    "status": proposed_st,
                    "existing_rule_id": existing_id,
                }),
            )?;
            tx.execute(
                "UPDATE memories SET why = ?2, status = ?3, updated_at = ?4
                 WHERE id = ?1 AND deleted_at IS NULL AND LOWER(saved_by) = LOWER(?5)",
                params![
                    proposed_id,
                    update.proposed_why,
                    proposed_st,
                    stamp,
                    RULE_PROPOSAL_SAVED_BY
                ],
            )?;

            Ok((
                read_live_rule(tx, existing_id)?,
                read_live_rule(tx, proposed_id)?,
            ))
        })
    }
}
