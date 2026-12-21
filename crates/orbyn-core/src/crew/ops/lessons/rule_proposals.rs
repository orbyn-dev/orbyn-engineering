//! Reviewable project-scoped rule proposals from verified failures and human corrections (#4448).
//!
//! Persists in the existing project-scoped `memories` table (zero new SQLite migrations). Rules
//! are strictly project-scoped, never global, never grant tool authority, never bypass approvals
//! or hard protections, and never touch the shared skills library. Proposals start in
//! `ProposedRuleState::PendingReview` and only become active after explicit human approval (with
//! optimistic `rev` checking and explicit conflict resolution) and before `expires_at_ms`.

use orbyn_contracts::{MemoryEntry, MemoryScope, MemoryStatus};
use serde::{Deserialize, Serialize};

pub use super::rule_proposals_guard::{
    AUTHORITY_ESCALATION_CODE, AuthorityEscalationForbidden, RULE_CONFLICT_CODE, RULE_EXPIRED_CODE,
    RULE_NOT_APPROVED_CODE, RULE_NOT_PENDING_CODE, RULE_STALE_CODE, RULE_TEXT_MAX,
    SCOPE_PATTERN_MAX, check_authority_escalation, format_active_project_rules_block,
};
use super::rule_proposals_guard::{
    clean_required, clean_rule_text, conflict_error, ensure_rev, normalize_scope_pattern,
    refuse_secret_rule_text, refused, rule_fingerprint, rule_title, scope_matches_any,
    scopes_overlap,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{MemoryFilter, NewMemory};
use crate::util::unix_now;

pub const RULE_PROPOSAL_SAVED_BY: &str = "crew-rule-proposal";
const ID_FIELD_MAX: usize = 160;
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RuleProposalMeta {
    schema_version: u8,
    rev: u32,
    state: ProposedRuleState,
    scope_pattern: String,
    fingerprint: String,
    source_failure_id: String,
    source_evidence_ref: String,
    human_correction_id: String,
    created_at_ms: i64,
    expires_at_ms: i64,
    reviewed_by: Option<String>,
    reviewed_at_ms: Option<i64>,
    superseded_by: Option<String>,
    resolution_note: Option<String>,
}

impl RuleProposalMeta {
    fn apply_review(
        &mut self,
        next: ProposedRuleState,
        reviewer: String,
        now_ms: i64,
        note: Option<String>,
    ) {
        self.rev = self.rev.saturating_add(1);
        self.state = next;
        self.reviewed_by = Some(reviewer);
        self.reviewed_at_ms = Some(now_ms);
        self.resolution_note = note;
    }
}

impl Core {
    /// Proposes a reviewable project rule from a verified failure + human correction.
    /// Starts strictly in `ProposedRuleState::PendingReview`.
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
        for s in [
            &source_failure_id,
            &source_evidence_ref,
            &human_correction_id,
            &scope_pattern,
            &rule_text,
        ] {
            refuse_secret_rule_text(s)?;
        }
        check_authority_escalation(&scope_pattern)?;
        check_authority_escalation(&rule_text)?;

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
        let entry = self.store.create_memory(NewMemory {
            title: rule_title(&scope_pattern),
            lesson: rule_text,
            why: encode_meta(&meta)?,
            scope: MemoryScope::Project,
            project_id: Some(project_id),
            saved_by: RULE_PROPOSAL_SAVED_BY.to_owned(),
            status: MemoryStatus::Pending,
        })?;
        decode_proposal(&entry)
    }

    pub fn project_rule_proposal(&self, rule_id: &str) -> Result<ProjectRuleProposal> {
        self.crew_preview_only()?;
        decode_proposal(&self.store.get_memory(rule_id)?)
    }

    pub fn list_project_rule_proposals(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectRuleProposal>> {
        self.crew_preview_only()?;
        let project_id = clean_required("project_id", project_id, ID_FIELD_MAX)?;
        self.store.project(&project_id)?;
        self.project_rule_proposals_raw(&project_id)
    }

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

        let entry = self.store.get_memory(rule_id)?;
        let (mut meta, project_id) = decode_meta(&entry)?;
        ensure_rev(meta.rev, seen_rev)?;
        if meta.state != ProposedRuleState::PendingReview {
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
        refuse_secret_rule_text(&entry.lesson)?;
        check_authority_escalation(&entry.lesson)?;

        let conflicts =
            self.overlapping_active_rule_ids(&project_id, &meta, now_ms, Some(rule_id))?;
        if !conflicts.is_empty() {
            return Err(conflict_error(&conflicts));
        }

        meta.apply_review(ProposedRuleState::Approved, reviewer, now_ms, None);
        self.persist_meta(rule_id, &meta)?;
        decode_proposal(&self.store.approve_memory(rule_id)?)
    }

    pub fn reject_proposed_rule(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
    ) -> Result<ProjectRuleProposal> {
        self.transition_rule_state(
            rule_id,
            reviewer,
            reason,
            seen_rev,
            now_ms,
            ProposedRuleState::PendingReview,
            ProposedRuleState::Rejected,
            RULE_NOT_PENDING_CODE,
            "Only a pending rule proposal can be rejected.",
        )
    }

    pub fn retire_proposed_rule(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
    ) -> Result<ProjectRuleProposal> {
        self.transition_rule_state(
            rule_id,
            reviewer,
            reason,
            seen_rev,
            now_ms,
            ProposedRuleState::Approved,
            ProposedRuleState::Retired,
            RULE_NOT_APPROVED_CODE,
            "Only an approved project rule can be retired.",
        )
    }

    pub fn resolve_rule_conflict(
        &self,
        req: ResolveRuleConflictRequest,
    ) -> Result<RuleConflictOutcome> {
        self.crew_preview_only()?;
        let reviewer = clean_required("reviewer", &req.reviewer, NOTE_MAX)?;
        refuse_secret_rule_text(&reviewer)?;

        let existing_entry = self.store.get_memory(&req.existing_rule_id)?;
        let proposed_entry = self.store.get_memory(&req.proposed_rule_id)?;
        let (mut existing_meta, existing_project) = decode_meta(&existing_entry)?;
        let (mut proposed_meta, proposed_project) = decode_meta(&proposed_entry)?;

        if existing_project != proposed_project {
            return Err(CoreError::Invalid(
                "Cannot resolve a conflict across different projects.".into(),
            ));
        }
        ensure_rev(existing_meta.rev, req.existing_seen_rev)?;
        ensure_rev(proposed_meta.rev, req.proposed_seen_rev)?;
        if existing_meta.state != ProposedRuleState::Approved
            || req.now_ms >= existing_meta.expires_at_ms
        {
            return Err(refused(
                RULE_NOT_APPROVED_CODE,
                "Existing rule is not currently active.",
            ));
        }
        if proposed_meta.state != ProposedRuleState::PendingReview {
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
            && !scopes_overlap(&existing_meta.scope_pattern, &proposed_meta.scope_pattern)
        {
            return Err(CoreError::Invalid(
                "Rules do not overlap in scope or fingerprint.".into(),
            ));
        }

        match req.decision {
            RuleConflictResolution::SupersedeExisting => {
                refuse_secret_rule_text(&proposed_entry.lesson)?;
                check_authority_escalation(&proposed_entry.lesson)?;
                let remaining: Vec<String> = self
                    .overlapping_active_rule_ids(
                        &proposed_project,
                        &proposed_meta,
                        req.now_ms,
                        Some(&req.proposed_rule_id),
                    )?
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
                let existing_updated = self.persist_meta(&req.existing_rule_id, &existing_meta)?;

                proposed_meta.apply_review(
                    ProposedRuleState::Approved,
                    reviewer,
                    req.now_ms,
                    Some(format!("Superseded {}", req.existing_rule_id)),
                );
                self.persist_meta(&req.proposed_rule_id, &proposed_meta)?;
                let proposed_approved = self.store.approve_memory(&req.proposed_rule_id)?;
                Ok(RuleConflictOutcome {
                    existing: decode_proposal(&existing_updated)?,
                    proposed: decode_proposal(&proposed_approved)?,
                })
            }
            RuleConflictResolution::KeepExisting | RuleConflictResolution::RejectNew => {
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
                let proposed_updated = self.persist_meta(&req.proposed_rule_id, &proposed_meta)?;
                Ok(RuleConflictOutcome {
                    existing: decode_proposal(&existing_entry)?,
                    proposed: decode_proposal(&proposed_updated)?,
                })
            }
        }
    }

    /// Returns ONLY approved, non-expired rules belonging strictly to `project_id` matching
    /// `scope_paths`, with provenance attribution (`rule_id`, `source_failure_id`, `human_correction_id`).
    pub fn active_project_rules_for_run(
        &self,
        project_id: &str,
        scope_paths: &[&str],
        now_ms: i64,
    ) -> Result<Vec<ActiveProjectRule>> {
        self.crew_preview_only()?;
        let project_id = clean_required("project_id", project_id, ID_FIELD_MAX)?;
        self.store.project(&project_id)?;

        let entries = self.rule_entries(&project_id)?;
        let mut active = Vec::new();
        for entry in entries {
            if entry.status != MemoryStatus::Approved {
                continue;
            }
            let Ok(p) = decode_proposal(&entry) else {
                continue;
            };
            if p.state != ProposedRuleState::Approved
                || now_ms >= p.expires_at_ms
                || refuse_secret_rule_text(&p.rule_text).is_err()
                || check_authority_escalation(&p.rule_text).is_err()
                || !scope_matches_any(&p.scope_pattern, scope_paths)
            {
                continue;
            }
            active.push(ActiveProjectRule {
                rule_id: p.id,
                project_id: p.project_id,
                scope_pattern: p.scope_pattern,
                rule_text: p.rule_text,
                source_failure_id: p.source_failure_id,
                source_evidence_ref: p.source_evidence_ref,
                human_correction_id: p.human_correction_id,
                expires_at_ms: p.expires_at_ms,
                rev: p.rev,
            });
        }
        Ok(active)
    }

    #[allow(clippy::too_many_arguments)]
    fn transition_rule_state(
        &self,
        rule_id: &str,
        reviewer: &str,
        reason: Option<&str>,
        seen_rev: u32,
        now_ms: i64,
        expected: ProposedRuleState,
        next: ProposedRuleState,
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

        let entry = self.store.get_memory(rule_id)?;
        let (mut meta, _) = decode_meta(&entry)?;
        ensure_rev(meta.rev, seen_rev)?;
        if meta.state != expected {
            return Err(refused(wrong_state_code, wrong_state_msg));
        }
        meta.apply_review(next, reviewer, now_ms, note);
        decode_proposal(&self.persist_meta(rule_id, &meta)?)
    }

    fn persist_meta(&self, rule_id: &str, meta: &RuleProposalMeta) -> Result<MemoryEntry> {
        self.store
            .update_memory(rule_id, None, None, Some(&encode_meta(meta)?))
    }

    fn rule_entries(&self, project_id: &str) -> Result<Vec<MemoryEntry>> {
        let (entries, _, _) = self.store.list_memories(&MemoryFilter {
            scope: Some(MemoryScope::Project),
            project_id: Some(project_id.to_owned()),
            saved_by: Some(RULE_PROPOSAL_SAVED_BY.to_owned()),
            q: None,
        })?;
        Ok(entries
            .into_iter()
            .filter(|e| {
                e.scope == MemoryScope::Project && e.project_id.as_deref() == Some(project_id)
            })
            .collect())
    }

    fn project_rule_proposals_raw(&self, project_id: &str) -> Result<Vec<ProjectRuleProposal>> {
        self.rule_entries(project_id)?
            .into_iter()
            .map(|e| decode_proposal(&e))
            .collect()
    }

    fn overlapping_active_rule_ids(
        &self,
        project_id: &str,
        meta: &RuleProposalMeta,
        now_ms: i64,
        exclude_id: Option<&str>,
    ) -> Result<Vec<String>> {
        let mut conflicts: Vec<String> = self
            .project_rule_proposals_raw(project_id)?
            .into_iter()
            .filter(|r| Some(r.id.as_str()) != exclude_id)
            .filter(|r| r.state == ProposedRuleState::Approved && now_ms < r.expires_at_ms)
            .filter(|r| {
                r.fingerprint == meta.fingerprint
                    || scopes_overlap(&r.scope_pattern, &meta.scope_pattern)
            })
            .map(|r| r.id)
            .collect();
        conflicts.sort();
        Ok(conflicts)
    }
}

fn encode_meta(meta: &RuleProposalMeta) -> Result<String> {
    serde_json::to_string(meta)
        .map_err(|err| CoreError::Internal(format!("encode rule proposal metadata: {err}")))
}

fn decode_meta(entry: &MemoryEntry) -> Result<(RuleProposalMeta, String)> {
    if entry.saved_by != RULE_PROPOSAL_SAVED_BY || entry.scope != MemoryScope::Project {
        return Err(CoreError::NotFound("project rule proposal".into()));
    }
    let project_id = entry
        .project_id
        .clone()
        .ok_or_else(|| CoreError::Internal("project rule proposal missing project_id".into()))?;
    let meta: RuleProposalMeta = serde_json::from_str(&entry.why)
        .map_err(|err| CoreError::Internal(format!("corrupt rule proposal metadata: {err}")))?;
    Ok((meta, project_id))
}

fn decode_proposal(entry: &MemoryEntry) -> Result<ProjectRuleProposal> {
    let (meta, project_id) = decode_meta(entry)?;
    Ok(ProjectRuleProposal {
        id: entry.id.clone(),
        project_id,
        state: meta.state,
        rev: meta.rev,
        scope_pattern: meta.scope_pattern,
        fingerprint: meta.fingerprint,
        rule_text: entry.lesson.clone(),
        source_failure_id: meta.source_failure_id,
        source_evidence_ref: meta.source_evidence_ref,
        human_correction_id: meta.human_correction_id,
        created_at_ms: meta.created_at_ms,
        expires_at_ms: meta.expires_at_ms,
        reviewed_by: meta.reviewed_by,
        reviewed_at_ms: meta.reviewed_at_ms,
        superseded_by: meta.superseded_by,
        resolution_note: meta.resolution_note,
    })
}
