//! Connected Conditional Routines engine (Phase 6).
//!
//! Safety invariants:
//! - Rejects cycles statically via `dag::makes_loop` atomically inside IMMEDIATE transactions.
//! - Caps runtime chain hops at `MAX_CHAIN_HOPS = 4`.
//! - Deduplicates by `(routine_id, source_revision)` with 7-day receipts (`crew_routine_receipts`)
//!   atomically inside one transaction so replaying the same event produces 0 new work.
//! - Honours per-routine UTC quiet hours (`quiet_hours_start..quiet_hours_end`).
//! - Pauses for human approval (`PausedForApproval`) whenever `requires_approval` is true
//!   or the action is mutating (`PrepareCorrection`, `PrepareLinkedPr`) and `!has_approval`.

pub use crate::store::crew_routines::{dag, is_in_quiet_hours};
mod observations;

use orbyn_contracts::{
    CreateRoutineChainRequest, CrewRoutineChain, CrewRoutineReceipt, RoutineReceiptStatus,
    RoutineTriggerOutcome,
};
use serde_json::json;

use crate::app::Core;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::store::crew_routines::{CreateRoutineChainParams, EvaluateRoutineTriggerParams};
use crate::util::{format_unix, new_id, now, unix_now};

#[cfg(test)]
mod tests;

/// Maximum runtime hops permitted for a conditional routine chain.
pub const MAX_CHAIN_HOPS: u32 = 4;

/// Receipt deduplication window (7 days in seconds).
pub const RECEIPT_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

const MAX_NAME_CHARS: usize = 160;
const MAX_REVISION_CHARS: usize = 128;

fn validate_safe_text(text: &str, max_chars: usize, field: &str) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {max_chars} characters."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    if find_secret(&json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets or credentials."
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_quiet_hours(start: Option<u8>, end: Option<u8>) -> Result<(Option<u8>, Option<u8>)> {
    match (start, end) {
        (None, None) => Ok((None, None)),
        (Some(s), Some(e)) => {
            if s > 23 || e > 23 {
                return Err(CoreError::Invalid(
                    "quiet hours must be between 0 and 23 UTC.".into(),
                ));
            }
            if s == e {
                return Err(CoreError::Invalid(
                    "quiet_hours_start and quiet_hours_end cannot be identical.".into(),
                ));
            }
            Ok((Some(s), Some(e)))
        }
        _ => Err(CoreError::Invalid(
            "quiet_hours_start and quiet_hours_end must both be set or both omitted.".into(),
        )),
    }
}

impl Core {
    fn routines_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    pub fn list_crew_routine_chains(&self, project_id: &str) -> Result<Vec<CrewRoutineChain>> {
        self.routines_access(project_id)?;
        self.store.list_crew_routine_chains(project_id)
    }

    pub fn create_crew_routine_chain(
        &self,
        project_id: &str,
        req: CreateRoutineChainRequest,
        created_by: &str,
    ) -> Result<CrewRoutineChain> {
        self.routines_access(project_id)?;
        let name = validate_safe_text(&req.name, MAX_NAME_CHARS, "name")?;
        let actor = validate_safe_text(created_by, 80, "created_by")?;
        let (quiet_start, quiet_end) =
            validate_quiet_hours(req.quiet_hours_start, req.quiet_hours_end)?;

        let id = new_id();
        let next_id = req
            .next_routine_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        // Fail closed: default to requiring human approval, and always require approval
        // for mutating actions. Cycle detection runs atomically inside the store transaction.
        let requires_approval =
            req.requires_approval.unwrap_or(true) || req.action_kind.is_mutating();
        let enabled = req.enabled.unwrap_or(true);
        let ts = now();

        self.store
            .create_crew_routine_chain(CreateRoutineChainParams {
                id: &id,
                project_id,
                name: &name,
                trigger_kind: req.trigger_kind,
                next_routine_id: next_id,
                action_kind: req.action_kind,
                requires_approval,
                quiet_hours_start: quiet_start,
                quiet_hours_end: quiet_end,
                enabled,
                created_by: &actor,
                now_ts: &ts,
            })
    }

    /// Updates `next_routine_id` for an existing routine chain, enforcing `dag::makes_loop`
    /// atomically inside the store's IMMEDIATE transaction.
    pub fn link_crew_routine_chain(
        &self,
        project_id: &str,
        routine_id: &str,
        next_routine_id: Option<&str>,
        actor: &str,
    ) -> Result<CrewRoutineChain> {
        self.routines_access(project_id)?;
        let actor = validate_safe_text(actor, 80, "actor")?;
        let next_id = next_routine_id.map(str::trim).filter(|s| !s.is_empty());

        let ts = now();
        self.store
            .update_crew_routine_next(project_id, routine_id, next_id, &actor, &ts)
    }

    pub fn delete_crew_routine_chain(&self, project_id: &str, routine_id: &str) -> Result<()> {
        self.routines_access(project_id)?;
        self.store
            .delete_crew_routine_chain(project_id, routine_id, "person")
    }

    /// Atomically evaluates and records a conditional routine trigger with full safety guards:
    /// - Enforces `hop_count < MAX_CHAIN_HOPS` (`4`).
    /// - Deduplicates by `(routine_id, source_revision)` across a 7-day receipt window.
    /// - Respects quiet hours (`quiet_hours_start..quiet_hours_end`) without overwriting
    ///   an explicitly approved `PausedForApproval` receipt.
    /// - Pauses (`PausedForApproval`) whenever approval is required and missing.
    pub fn trigger_routine_chain(
        &self,
        project_id: &str,
        routine_id: &str,
        source_revision: &str,
        hop_count: u32,
        current_hour_utc: u8,
        has_approval: bool,
    ) -> Result<RoutineTriggerOutcome> {
        self.routines_access(project_id)?;
        let revision = validate_safe_text(source_revision, MAX_REVISION_CHARS, "source_revision")?;
        if current_hour_utc > 23 {
            return Err(CoreError::Invalid(
                "current_hour_utc must be between 0 and 23.".into(),
            ));
        }

        let now_unix = unix_now();
        let now_ts = format_unix(now_unix);
        let cutoff_ts = format_unix(now_unix - RECEIPT_RETENTION_SECS);

        self.store
            .evaluate_and_record_routine_trigger(&EvaluateRoutineTriggerParams {
                project_id,
                routine_id,
                source_revision: &revision,
                hop_count,
                max_hops: MAX_CHAIN_HOPS,
                current_hour_utc,
                has_approval,
                now_unix,
                now_ts: &now_ts,
                cutoff_ts: &cutoff_ts,
                retention_secs: RECEIPT_RETENTION_SECS,
            })
    }

    /// Explicitly approves a paused routine receipt: dispatches its bounded action with
    /// person authority, records Completed/Failed, then continues linked downstream steps
    /// without bypassing their own quiet-hours or approval gates.
    pub fn approve_crew_routine_chain(
        &self,
        project_id: &str,
        routine_id: &str,
        source_revision: &str,
    ) -> Result<CrewRoutineReceipt> {
        self.routines_access(project_id)?;
        let revision = validate_safe_text(source_revision, MAX_REVISION_CHARS, "source_revision")?;
        let receipt = self
            .store
            .get_crew_routine_receipt(project_id, routine_id, &revision)?
            .ok_or_else(|| CoreError::NotFound("routine_receipt".into()))?;
        if receipt.status != RoutineReceiptStatus::PausedForApproval {
            return Err(CoreError::Invalid(format!(
                "routine receipt is {}, not paused_for_approval.",
                receipt.status.as_str()
            )));
        }
        let routines = self.list_crew_routine_chains(project_id)?;
        let chain = routines
            .iter()
            .find(|routine| routine.id == routine_id)
            .ok_or_else(|| CoreError::NotFound("routine_chain".into()))?;
        if !chain.enabled {
            return Err(CoreError::Invalid("routine chain is disabled.".into()));
        }
        let hour = (unix_now().rem_euclid(86400) / 3600) as u8;
        let outcome = self.trigger_routine_chain(
            project_id,
            routine_id,
            &revision,
            receipt.hop_count,
            hour,
            true,
        )?;
        if outcome != RoutineTriggerOutcome::Dispatched {
            return Err(CoreError::Invalid(format!(
                "routine approval did not dispatch ({outcome:?})."
            )));
        }
        let ts = now();
        let status = match self.execute_routine_action(
            project_id,
            chain,
            &revision,
            receipt.hop_count,
            "person",
        ) {
            Ok(status) => status,
            Err(error) => {
                let _ = self.store.complete_crew_routine_receipt(
                    project_id,
                    routine_id,
                    &revision,
                    RoutineReceiptStatus::Failed,
                    "person",
                    &ts,
                );
                return Err(error);
            }
        };
        let completed = self.store.complete_crew_routine_receipt(
            project_id,
            routine_id,
            &revision,
            status,
            "person",
            &ts,
        )?;
        if status != RoutineReceiptStatus::Completed {
            return Ok(completed);
        }
        if let Some(next_id) = chain.next_routine_id.as_deref() {
            self.dispatch_routine_chain_from(
                project_id,
                &routines,
                next_id,
                &revision,
                receipt.hop_count.saturating_add(1),
                hour,
            )?;
        }
        Ok(completed)
    }
}
