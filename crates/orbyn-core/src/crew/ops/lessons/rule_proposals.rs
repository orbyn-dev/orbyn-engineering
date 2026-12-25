//! Reviewable project-scoped rule proposals from verified failures and human corrections (#4448).
//!
//! Persists in the existing project-scoped `memories` table (zero new SQLite migrations) under
//! the reserved `RULE_PROPOSAL_SAVED_BY` marker, isolated from ordinary Memory routes and counts.
//! Every transition and conflict resolution executes atomically in one immediate SQLite transaction.

use orbyn_contracts::MemoryStatus;
use serde::{Deserialize, Serialize};

pub use super::rule_proposals_guard::{
    AUTHORITY_ESCALATION_CODE, AuthorityEscalationForbidden, RULE_CONFLICT_CODE, RULE_EXPIRED_CODE,
    RULE_NOT_APPROVED_CODE, RULE_NOT_PENDING_CODE, RULE_STALE_CODE, RULE_TEXT_MAX,
    SCOPE_PATTERN_MAX, check_authority_escalation, format_active_project_rules_block,
};
use super::rule_proposals_guard::{
    ID_FIELD_MAX, RuleProposalMeta, clean_required, clean_rule_text, conflict_error, decode_meta,
    decode_proposal, encode_meta, ensure_rev, normalize_scope_pattern, overlapping_active_ids,
    refuse_secret_rule_text, refused, rule_fingerprint, rule_title, scope_matches_any,
    scopes_overlap, validate_proposal_invariants,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
pub use crate::store::RULE_PROPOSAL_SAVED_BY;
use crate::store::RuleConflictDbUpdate;
use crate::util::unix_now;

const NOTE_MAX: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposedRuleState {
    PendingReview,
    Approved,
    Rejected,
    Retired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleConflictResolution {
    SupersedeExisting,
    KeepExisting,
    RejectNew,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposeProjectRuleRequest {
    pub project_id: String,
    pub source_failure_id: String,
    pub source_evidence_ref: String,
    pub human_correction_id: String,
    pub correction_text: String,
    pub scope_pattern: String,
    pub expires_at_ms: i64,
    pub now_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRuleProposal {
    pub id: String,
    pub project_id: String,
    pub state: ProposedRuleState,
    pub rev: u32,
    pub scope_pattern: String,
    pub fingerprint: String,
    pub rule_text: String,
    pub source_failure_id: String,
    pub source_evidence_ref: String,
    pub human_correction_id: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub reviewed_by: Option<String>,
    pub reviewed_at_ms: Option<i64>,
    pub superseded_by: Option<String>,
    pub resolution_note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveRuleConflictRequest {
    pub proposed_rule_id: String,
    pub proposed_seen_rev: u32,
    pub existing_rule_id: String,
    pub existing_seen_rev: u32,
    pub decision: RuleConflictResolution,
    pub reviewer: String,
    pub now_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleConflictOutcome {
    pub existing: ProjectRuleProposal,
    pub proposed: ProjectRuleProposal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveProjectRule {
    pub rule_id: String,
    pub project_id: String,
    pub scope_pattern: String,
    pub rule_text: String,
    pub source_failure_id: String,
    pub source_evidence_ref: String,
    pub human_correction_id: String,
    pub expires_at_ms: i64,
    pub rev: u32,
}

impl Core {
    /// Persists a reviewable project rule proposal in `ProposedRuleState::PendingReview`.
    /// Validates project ownership, non-empty secret-free provenance fields, scope normalization,
    /// expiry, and authority-escalation guards; callers wiring external routes/triggers are
    /// responsible for resolving `source_failure_id` and `human_correction_id` against backing
    /// task/lesson records before invoking this storage primitive.
    pub fn propose_project_rule_from_correction(
        &self,
        req: ProposeProjectRuleRequest,
    ) -> Result<ProjectRuleProposal> {
        self.crew_preview_only()?;
        let project_id = clean_required("project_id", &req.project_id, ID_FIELD_MAX)?;
        self.store.project(&project_id)?;

        let source_failure_id =
            clean_required("source_failure_id", &req.source_failure_id, ID_FIELD_MAX)?;
        let source_evidence_ref = clean_required(
            "source_evidence_ref",
            &req.source_evidence_ref,
            ID_FIELD_MAX,
        )?;
        let human_correction_id = clean_required(
            "human_correction_id",
            &req.human_correction_id,
            ID_FIELD_MAX,
        )?;
        let rule_text = clean_rule_text(&req.correction_text)?;
        let scope_pattern = normalize_scope_pattern(&req.scope_pattern)?;

        let now_ms = req
            .now_ms
            .unwrap_or_else(|| unix_now().saturating_mul(1000));
        if req.expires_at_ms <= 0 || req.expires_at_ms <= now_ms {
            return Err(CoreError::Invalid(
                "expires_at_ms must be a future timestamp in epoch milliseconds.".into(),
            ));
        }

        let meta = RuleProposalMeta {
            schema_version: 1,
            rev: 1,
            state: ProposedRuleState::PendingReview,
            fingerprint: rule_fingerprint(&project_id, &scope_pattern),
            scope_pattern: scope_pattern.clone(),
            source_failure_id,
            source_evidence_ref,
            human_correction_id,
            created_at_ms: now_ms,
            expires_at_ms: req.expires_at_ms,
            reviewed_by: None,
            reviewed_at_ms: None,
            superseded_by: None,
            resolution_note: None,
        };
        validate_proposal_invariants(&project_id, &rule_text, &meta)?;

        let entry = self.store.create_rule_proposal_memory(
            &project_id,
            &rule_title(&scope_pattern),
            &rule_text,
            &encode_meta(&meta)?,
        )?;
        decode_proposal(&entry)
    }

    pub fn project_rule_proposal(&self, rule_id: &str) -> Result<ProjectRuleProposal> {
        self.crew_preview_only()?;
        decode_proposal(&self.store.get_rule_proposal_memory(rule_id)?)
    }

    pub fn list_project_rule_proposals(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectRuleProposal>> {
        self.crew_preview_only()?;
        let project_id = clean_required("project_id", project_id, ID_FIELD_MAX)?;
        self.store.project(&project_id)?;
        Ok(self
            .store
            .list_rule_proposal_memories(&project_id)?
            .into_iter()
            .filter_map(|e| decode_proposal(&e).ok())
            .collect())
    }

    /// Atomically approves a pending rule proposal in one immediate SQLite transaction.
    pub fn approve_proposed_rule(
        &self,
        rule_id: &str,
        reviewer: &str,
        seen_rev: u32,
        now_ms: i64,
    ) -> Result<ProjectRuleProposal> {
        self.crew_preview_only()?;
        let reviewer = clean_required("reviewer", reviewer, NOTE_MAX)?;
        refuse_secret_rule_text(&reviewer)?;

        let updated = self.store.transition_rule_proposal_memory(
            rule_id,
            "crew.rule_proposal.approved",
            MemoryStatus::Approved,
            |entry, project_rows| {
                let (mut meta, project_id) = decode_meta(entry)?;
                ensure_rev(meta.rev, seen_rev)?;
                if meta.state != ProposedRuleState::PendingReview
                    || entry.status != MemoryStatus::Pending
                {
                    return Err(refused(
                        RULE_NOT_PENDING_CODE,
                        "Only a pending rule proposal can be approved.",
                    ));
                }
                if now_ms >= meta.expires_at_ms {
                    return Err(refused(
                        RULE_EXPIRED_CODE,
                        "Cannot approve an expired rule proposal.",
                    ));
                }
                validate_proposal_invariants(&project_id, &entry.lesson, &meta)?;

                let conflicts = overlapping_active_ids(project_rows, &meta, now_ms, Some(rule_id));
                if !conflicts.is_empty() {
                    return Err(conflict_error(&conflicts));
                }

                meta.apply_review(ProposedRuleState::Approved, reviewer, now_ms, None);
                encode_meta(&meta)
            },
        )?;
        decode_proposal(&updated)
    }

    /// Atomically rejects a pending rule proposal (`status = 'stale'`).
    pub fn reject_proposed_rule(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
    ) -> Result<ProjectRuleProposal> {
        self.transition_to_stale(
            rule_id,
            reviewer,
            reason,
            seen_rev,
            now_ms,
            ProposedRuleState::PendingReview,
            MemoryStatus::Pending,
            ProposedRuleState::Rejected,
            "crew.rule_proposal.rejected",
            RULE_NOT_PENDING_CODE,
            "Only a pending rule proposal can be rejected.",
        )
    }

    /// Atomically retires an approved project rule (`status = 'stale'`).
    pub fn retire_proposed_rule(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
    ) -> Result<ProjectRuleProposal> {
        self.transition_to_stale(
            rule_id,
            reviewer,
            reason,
            seen_rev,
            now_ms,
            ProposedRuleState::Approved,
            MemoryStatus::Approved,
            ProposedRuleState::Retired,
            "crew.rule_proposal.retired",
            RULE_NOT_APPROVED_CODE,
            "Only an approved project rule can be retired.",
        )
    }

    /// Atomically resolves a conflict between an overlapping pending proposal and an active rule
    /// inside a single immediate SQLite transaction.
    pub fn resolve_rule_conflict(
        &self,
        req: ResolveRuleConflictRequest,
    ) -> Result<RuleConflictOutcome> {
        self.crew_preview_only()?;
        let reviewer = clean_required("reviewer", &req.reviewer, NOTE_MAX)?;
        refuse_secret_rule_text(&reviewer)?;

        let (existing_updated, proposed_updated) =
            self.store.resolve_rule_proposal_conflict_memory(
                &req.existing_rule_id,
                &req.proposed_rule_id,
                |existing_entry, proposed_entry, project_rows| {
                    let (mut existing_meta, _) = decode_meta(existing_entry)?;
                    let (mut proposed_meta, proposed_project) = decode_meta(proposed_entry)?;

                    ensure_rev(existing_meta.rev, req.existing_seen_rev)?;
                    ensure_rev(proposed_meta.rev, req.proposed_seen_rev)?;
                    if existing_meta.state != ProposedRuleState::Approved
                        || existing_entry.status != MemoryStatus::Approved
                        || req.now_ms >= existing_meta.expires_at_ms
                    {
                        return Err(refused(
                            RULE_NOT_APPROVED_CODE,
                            "Existing rule is not currently active.",
                        ));
                    }
                    if proposed_meta.state != ProposedRuleState::PendingReview
                        || proposed_entry.status != MemoryStatus::Pending
                    {
                        return Err(refused(
                            RULE_NOT_PENDING_CODE,
                            "Proposed rule is not pending review.",
                        ));
                    }
                    if req.now_ms >= proposed_meta.expires_at_ms {
                        return Err(refused(
                            RULE_EXPIRED_CODE,
                            "Cannot resolve conflict for an expired rule proposal.",
                        ));
                    }
                    if existing_meta.fingerprint != proposed_meta.fingerprint
                        && !scopes_overlap(
                            &existing_meta.scope_pattern,
                            &proposed_meta.scope_pattern,
                        )
                    {
                        return Err(CoreError::Invalid(
                            "Rules do not overlap in scope or fingerprint.".into(),
                        ));
                    }

                    match req.decision {
                        RuleConflictResolution::SupersedeExisting => {
                            validate_proposal_invariants(
                                &proposed_project,
                                &proposed_entry.lesson,
                                &proposed_meta,
                            )?;
                            let remaining: Vec<String> = overlapping_active_ids(
                                project_rows,
                                &proposed_meta,
                                req.now_ms,
                                Some(&req.proposed_rule_id),
                            )
                            .into_iter()
                            .filter(|id| id != &req.existing_rule_id)
                            .collect();
                            if !remaining.is_empty() {
                                return Err(conflict_error(&remaining));
                            }

                            existing_meta.apply_review(
                                ProposedRuleState::Retired,
                                reviewer.clone(),
                                req.now_ms,
                                Some(format!("Superseded by {}", req.proposed_rule_id)),
                            );
                            existing_meta.superseded_by = Some(req.proposed_rule_id.clone());

                            proposed_meta.apply_review(
                                ProposedRuleState::Approved,
                                reviewer,
                                req.now_ms,
                                Some(format!("Superseded {}", req.existing_rule_id)),
                            );
                            Ok(RuleConflictDbUpdate {
                                existing_update: Some((
                                    encode_meta(&existing_meta)?,
                                    MemoryStatus::Stale,
                                )),
                                proposed_why: encode_meta(&proposed_meta)?,
                                proposed_status: MemoryStatus::Approved,
                            })
                        }
                        RuleConflictResolution::KeepExisting
                        | RuleConflictResolution::RejectNew => {
                            let verb = if req.decision == RuleConflictResolution::KeepExisting {
                                "Kept existing rule"
                            } else {
                                "Rejected conflicting rule in favor of"
                            };
                            proposed_meta.apply_review(
                                ProposedRuleState::Rejected,
                                reviewer,
                                req.now_ms,
                                Some(format!("{verb} {}", req.existing_rule_id)),
                            );
                            Ok(RuleConflictDbUpdate {
                                existing_update: None,
                                proposed_why: encode_meta(&proposed_meta)?,
                                proposed_status: MemoryStatus::Stale,
                            })
                        }
                    }
                },
            )?;
        Ok(RuleConflictOutcome {
            existing: decode_proposal(&existing_updated)?,
            proposed: decode_proposal(&proposed_updated)?,
        })
    }

    /// Returns ONLY approved, non-expired rules belonging strictly to `project_id` matching
    /// `scope_paths`, with full-field re-validation and provenance attribution.
    pub fn active_project_rules_for_run(
        &self,
        project_id: &str,
        scope_paths: &[&str],
        now_ms: i64,
    ) -> Result<Vec<ActiveProjectRule>> {
        self.crew_preview_only()?;
        let project_id = clean_required("project_id", project_id, ID_FIELD_MAX)?;
        self.store.project(&project_id)?;

        let mut active = Vec::new();
        for entry in self.store.list_rule_proposal_memories(&project_id)? {
            if entry.status != MemoryStatus::Approved {
                continue;
            }
            let Ok((meta, entry_project)) = decode_meta(&entry) else {
                continue;
            };
            if entry_project != project_id
                || meta.state != ProposedRuleState::Approved
                || now_ms >= meta.expires_at_ms
                || validate_proposal_invariants(&entry_project, &entry.lesson, &meta).is_err()
                || !scope_matches_any(&meta.scope_pattern, scope_paths)
            {
                continue;
            }
            active.push(ActiveProjectRule {
                rule_id: entry.id,
                project_id: entry_project,
                scope_pattern: meta.scope_pattern,
                rule_text: entry.lesson,
                source_failure_id: meta.source_failure_id,
                source_evidence_ref: meta.source_evidence_ref,
                human_correction_id: meta.human_correction_id,
                expires_at_ms: meta.expires_at_ms,
                rev: meta.rev,
            });
        }
        Ok(active)
    }

    #[allow(clippy::too_many_arguments)]
    fn transition_to_stale(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
        expected_state: ProposedRuleState,
        expected_status: MemoryStatus,
        next_state: ProposedRuleState,
        audit_action: &str,
        wrong_state_code: &'static str,
        wrong_state_msg: &str,
    ) -> Result<ProjectRuleProposal> {
        self.crew_preview_only()?;
        let reviewer = clean_required("reviewer", reviewer, NOTE_MAX)?;
        let note = reason
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| clean_required("reason", s, NOTE_MAX))
            .transpose()?;
        refuse_secret_rule_text(&reviewer)?;
        if let Some(text) = note.as_deref() {
            refuse_secret_rule_text(text)?;
        }

        let updated = self.store.transition_rule_proposal_memory(
            rule_id,
            audit_action,
            MemoryStatus::Stale,
            |entry, _| {
                let (mut meta, _) = decode_meta(entry)?;
                ensure_rev(meta.rev, seen_rev)?;
                if meta.state != expected_state || entry.status != expected_status {
                    return Err(refused(wrong_state_code, wrong_state_msg));
                }
                meta.apply_review(next_state, reviewer, now_ms, note);
                encode_meta(&meta)
            },
        )?;
        decode_proposal(&updated)
    }
}
