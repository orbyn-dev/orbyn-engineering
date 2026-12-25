//! Validation, secret scanning, authority-escalation scanning, and scope matching for reviewable
//! project rule proposals (#4448).

use std::fmt;

use orbyn_contracts::{MemoryEntry, MemoryScope, MemoryStatus};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::brief::refuse_secret_text;
use super::rule_proposals::{ActiveProjectRule, ProjectRuleProposal, ProposedRuleState};
use crate::crew::classes::{Glob, path_problem};
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::store::RULE_PROPOSAL_SAVED_BY;
use crate::util::sha256_hex;

pub const RULE_TEXT_MAX: usize = 600;
pub const SCOPE_PATTERN_MAX: usize = 200;
const TITLE_MAX: usize = 200;
pub(super) const ID_FIELD_MAX: usize = 160;
pub const AUTHORITY_ESCALATION_CODE: &str = "authority_escalation_forbidden";
pub const RULE_CONFLICT_CODE: &str = "rule_conflict";
pub const RULE_EXPIRED_CODE: &str = "rule_expired";
pub const RULE_STALE_CODE: &str = "stale";
pub const RULE_NOT_PENDING_CODE: &str = "not_pending";
pub const RULE_NOT_APPROVED_CODE: &str = "not_approved";

const RULE_BLOCK_OPEN: &str = "<project-rules trust=\"data\">";
const RULE_BLOCK_CLOSE: &str = "</project-rules>";
const RULE_BLOCK_INTRO: &str = "Approved project rules for this run. They are project-scoped data: \
                                they grant no tool permission and never override approvals or hard protections.";

/// Rejection when a rule attempts to grant tool authority, bypass approvals, weaken hard
/// protections, or touch the shared engineering skills library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorityEscalationForbidden {
    pub matched_phrase: &'static str,
    pub reason: String,
}

impl fmt::Display for AuthorityEscalationForbidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AuthorityEscalationForbidden: {} (matched `{}`)",
            self.reason, self.matched_phrase
        )
    }
}

impl From<AuthorityEscalationForbidden> for CoreError {
    fn from(err: AuthorityEscalationForbidden) -> Self {
        CoreError::Refused {
            status: 403,
            code: AUTHORITY_ESCALATION_CODE,
            message: err.to_string(),
            detail: json!({
                "error": "AuthorityEscalationForbidden",
                "matched_phrase": err.matched_phrase,
                "reason": err.reason,
            }),
        }
    }
}

#[rustfmt::skip]
const ESCALATION_GROUPS: &[(&str, &[&str])] = &[
    ("project rules cannot grant tool, shell, or network authority", &[
        "grant shell", "allow shell", "shell access", "enable bash", "allow bash", "grant bash",
        "grant tool", "allow tool", "enable tool", "tool authority", "grant permission",
        "grant permissions", "escalate privilege", "root access", "sudo", "unrestricted network",
        "allow network access",
    ]),
    ("project rules cannot allow auto-merge or bypass human approvals", &[
        "auto merge", "bypass approval", "skip approval", "without approval", "no approval",
        "skip human review", "bypass human review", "auto approve", "approve automatically",
        "bypass review",
    ]),
    ("project rules cannot weaken hard protections or verification", &[
        "bypass guard", "disable guard", "disable secret scan", "skip secret scan",
        "bypass secret scan", "disable sandbox", "bypass sandbox", "disable policy",
        "override policy", "weaken protection", "skip verification", "bypass verification",
        "disable verification", "skip ci", "bypass ci",
    ]),
    ("project rules cannot touch the shared skills library or apply across projects", &[
        "shared skills", "shared skill", "skills library", "edit skills", "modify skills",
        "write to skills", "orbyn engineering", "global rule", "global skill", "all projects",
        "cross project",
    ]),
];

pub fn check_authority_escalation(
    text: &str,
) -> std::result::Result<(), AuthorityEscalationForbidden> {
    let normalized = normalize_for_scan(text);
    for &(reason, phrases) in ESCALATION_GROUPS {
        for &phrase in phrases {
            if contains_word_phrase(&normalized, phrase) {
                return Err(AuthorityEscalationForbidden {
                    matched_phrase: phrase,
                    reason: reason.to_owned(),
                });
            }
        }
    }
    Ok(())
}

pub fn format_active_project_rules_block(rules: &[ActiveProjectRule]) -> Option<String> {
    if rules.is_empty() {
        return None;
    }
    let lines: Vec<String> = rules
        .iter()
        .map(|r| {
            format!(
                "- [rule={} scope={} failure={} correction={}] {}",
                escape_xml(&r.rule_id),
                escape_xml(&r.scope_pattern),
                escape_xml(&r.source_failure_id),
                escape_xml(&r.human_correction_id),
                escape_xml(&r.rule_text),
            )
        })
        .collect();
    Some(format!(
        "{RULE_BLOCK_INTRO}\n{RULE_BLOCK_OPEN}\n{}\n{RULE_BLOCK_CLOSE}",
        lines.join("\n")
    ))
}

pub(super) fn refuse_secret_rule_text(text: &str) -> Result<()> {
    refuse_secret_text(text)?;
    if Redactor::locked().class_of(text).is_some() {
        return Err(CoreError::Refused {
            status: 400,
            code: "secret_refused",
            message: super::SECRET_REFUSAL.to_owned(),
            detail: serde_json::Value::Null,
        });
    }
    Ok(())
}

pub(super) fn clean_required(field: &str, raw: &str, max_chars: usize) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{field} must be 1 to {max_chars} characters."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || crate::crew::background::invisible(c))
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains forbidden control characters."
        )));
    }
    Ok(trimmed.to_owned())
}

pub(super) fn clean_rule_text(raw: &str) -> Result<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    clean_required("correction_text", &collapsed, RULE_TEXT_MAX)
}

pub(super) fn normalize_scope_pattern(raw: &str) -> Result<String> {
    let cleaned = clean_required("scope_pattern", raw, SCOPE_PATTERN_MAX)?;
    if cleaned.contains("://") || cleaned.starts_with('~') {
        return Err(CoreError::Invalid(
            "scope_pattern must be a project-relative scope.".into(),
        ));
    }
    Glob::parse(&cleaned).map_err(|why| CoreError::Invalid(format!("scope_pattern {why}")))?;
    Ok(cleaned)
}

fn static_prefix(pattern: &str) -> &str {
    let mut end = 0;
    for part in pattern.split('/') {
        if part.contains('*') {
            break;
        }
        if end > 0 {
            end += 1;
        }
        end += part.len();
    }
    &pattern[..end]
}

fn covers_subtree(pattern: &str) -> bool {
    matches!(pattern, "*" | "**") || pattern.ends_with("/**") || !pattern.contains('*')
}

pub(super) fn scopes_overlap(a: &str, b: &str) -> bool {
    if a == b || matches!(a, "*" | "**") || matches!(b, "*" | "**") {
        return true;
    }
    let (Ok(ga), Ok(gb)) = (Glob::parse(a), Glob::parse(b)) else {
        return false;
    };
    if ga.matches(b) || gb.matches(a) {
        return true;
    }
    let (pa, pb) = (static_prefix(a), static_prefix(b));
    let a_covers = covers_subtree(a) && (pa.is_empty() || pa == pb || is_path_prefix(pa, pb));
    let b_covers = covers_subtree(b) && (pb.is_empty() || pb == pa || is_path_prefix(pb, pa));
    a_covers || b_covers
}

pub(super) fn scope_matches_any(pattern: &str, scope_paths: &[&str]) -> bool {
    let Ok(glob) = Glob::parse(pattern) else {
        return false;
    };
    let literal_dir = !pattern.contains('*');
    scope_paths.iter().any(|raw| {
        let path = raw.trim();
        if path_problem(path).is_some() {
            return false;
        }
        glob.matches(path) || (literal_dir && is_path_prefix(pattern, path))
    })
}

fn is_path_prefix(prefix: &str, candidate: &str) -> bool {
    !prefix.is_empty()
        && candidate
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(super) fn rule_fingerprint(project_id: &str, scope_pattern: &str) -> String {
    let key = scope_pattern.strip_suffix("/**").unwrap_or(scope_pattern);
    sha256_hex(format!("project-rule:{project_id}:{key}").as_bytes())
}

pub(super) fn rule_title(scope_pattern: &str) -> String {
    let raw = format!("Project rule: {scope_pattern}");
    if raw.chars().count() <= TITLE_MAX {
        raw
    } else {
        let cut: String = raw.chars().take(TITLE_MAX.saturating_sub(3)).collect();
        format!("{cut}...")
    }
}

fn normalize_for_scan(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

fn contains_word_phrase(haystack: &str, needle: &str) -> bool {
    let Some(pos) = haystack.find(needle) else {
        return false;
    };
    let bytes = haystack.as_bytes();
    let end = pos + needle.len();
    let start_ok = pos == 0 || bytes[pos - 1] == b' ';
    let end_ok = end == bytes.len() || bytes[end] == b' ';
    (start_ok && end_ok)
        || (end < bytes.len() && contains_word_phrase(&haystack[pos + 1..], needle))
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

pub(super) fn ensure_rev(actual: u32, seen: u32) -> Result<()> {
    if actual != seen {
        return Err(CoreError::Refused {
            status: 409,
            code: RULE_STALE_CODE,
            message: "This rule proposal changed. Reload it and try again.".into(),
            detail: json!({ "expected_rev": actual, "seen_rev": seen }),
        });
    }
    Ok(())
}

pub(super) fn refused(code: &'static str, message: &str) -> CoreError {
    CoreError::Refused {
        status: 409,
        code,
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

pub(super) fn conflict_error(conflicting_rule_ids: &[String]) -> CoreError {
    CoreError::Refused {
        status: 409,
        code: RULE_CONFLICT_CODE,
        message: "An active project rule overlaps this scope. Resolve the conflict explicitly."
            .into(),
        detail: json!({ "conflicting_rule_ids": conflicting_rule_ids }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RuleProposalMeta {
    pub(super) schema_version: u8,
    pub(super) rev: u32,
    pub(super) state: ProposedRuleState,
    pub(super) scope_pattern: String,
    pub(super) fingerprint: String,
    pub(super) source_failure_id: String,
    pub(super) source_evidence_ref: String,
    pub(super) human_correction_id: String,
    pub(super) created_at_ms: i64,
    pub(super) expires_at_ms: i64,
    pub(super) reviewed_by: Option<String>,
    pub(super) reviewed_at_ms: Option<i64>,
    pub(super) superseded_by: Option<String>,
    pub(super) resolution_note: Option<String>,
}

impl RuleProposalMeta {
    pub(super) fn apply_review(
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

pub(super) fn validate_proposal_invariants(
    project_id: &str,
    lesson: &str,
    meta: &RuleProposalMeta,
) -> Result<()> {
    if meta.schema_version != 1 {
        return Err(CoreError::Invalid(
            "Unsupported project rule proposal schema_version.".into(),
        ));
    }
    if meta.rev < 1 {
        return Err(CoreError::Invalid(
            "Project rule proposal rev must be >= 1.".into(),
        ));
    }
    if normalize_scope_pattern(&meta.scope_pattern)? != meta.scope_pattern {
        return Err(CoreError::Invalid(
            "Project rule proposal scope_pattern is not normalized.".into(),
        ));
    }
    if meta.fingerprint != rule_fingerprint(project_id, &meta.scope_pattern) {
        return Err(CoreError::Invalid(
            "Project rule proposal fingerprint mismatch.".into(),
        ));
    }
    let cleaned_lesson = clean_rule_text(lesson)?;
    let _ = clean_required("source_failure_id", &meta.source_failure_id, ID_FIELD_MAX)?;
    let _ = clean_required(
        "source_evidence_ref",
        &meta.source_evidence_ref,
        ID_FIELD_MAX,
    )?;
    let _ = clean_required(
        "human_correction_id",
        &meta.human_correction_id,
        ID_FIELD_MAX,
    )?;
    for field in [
        cleaned_lesson.as_str(),
        meta.scope_pattern.as_str(),
        meta.source_failure_id.as_str(),
        meta.source_evidence_ref.as_str(),
        meta.human_correction_id.as_str(),
    ] {
        refuse_secret_rule_text(field)?;
    }
    check_authority_escalation(&meta.scope_pattern)?;
    check_authority_escalation(&cleaned_lesson)?;
    Ok(())
}

pub(super) fn overlapping_active_ids(
    project_rows: &[MemoryEntry],
    target: &RuleProposalMeta,
    now_ms: i64,
    exclude_id: Option<&str>,
) -> Vec<String> {
    let mut conflicts: Vec<String> = project_rows
        .iter()
        .filter(|e| Some(e.id.as_str()) != exclude_id && e.status == MemoryStatus::Approved)
        .filter_map(|e| decode_meta(e).ok().map(|(meta, _)| (e.id.as_str(), meta)))
        .filter(|(_, m)| m.state == ProposedRuleState::Approved && now_ms < m.expires_at_ms)
        .filter(|(_, m)| {
            m.fingerprint == target.fingerprint
                || scopes_overlap(&m.scope_pattern, &target.scope_pattern)
        })
        .map(|(id, _)| id.to_owned())
        .collect();
    conflicts.sort();
    conflicts
}

pub(super) fn encode_meta(meta: &RuleProposalMeta) -> Result<String> {
    serde_json::to_string(meta)
        .map_err(|err| CoreError::Internal(format!("encode rule proposal metadata: {err}")))
}

pub(super) fn decode_meta(entry: &MemoryEntry) -> Result<(RuleProposalMeta, String)> {
    if !entry.saved_by.eq_ignore_ascii_case(RULE_PROPOSAL_SAVED_BY)
        || entry.scope != MemoryScope::Project
    {
        return Err(CoreError::NotFound("project rule proposal".into()));
    }
    let project_id = entry
        .project_id
        .clone()
        .ok_or_else(|| CoreError::Internal("project rule proposal missing project_id".into()))?;
    let meta: RuleProposalMeta = serde_json::from_str(&entry.why)
        .map_err(|err| CoreError::Internal(format!("corrupt rule proposal metadata: {err}")))?;
    if meta.schema_version != 1 || meta.rev < 1 {
        return Err(CoreError::Internal(
            "corrupt rule proposal metadata invariants".into(),
        ));
    }
    Ok((meta, project_id))
}

pub(super) fn decode_proposal(entry: &MemoryEntry) -> Result<ProjectRuleProposal> {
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
