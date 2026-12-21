//! Input validation, secret scanning, policy-cap enforcement, and conversational parsing
//! for workflow change proposals (#4444).

use std::fmt;

use serde_json::json;

use super::change_proposals::{
    ProposalSourceOrigin, WorkflowChangeError, WorkflowChangeFieldDiff, WorkflowChangePatch,
    WorkflowChangePolicy, WorkflowChangeProposalRequest,
};
use crate::crew::capacity::OperatingWindowBudget;
use crate::error::CoreError;

pub(super) const MAX_TEXT_CHARS: usize = 300;
pub(super) const MAX_TIMEZONE_CHARS: usize = 64;
pub(super) const MAX_MODEL_CHARS: usize = 80;
pub(super) const MAX_PERMITTED_MODELS: usize = 16;
pub(super) const MAX_AFFECTED_RUNS: usize = 64;
pub(super) const MAX_RUN_ID_CHARS: usize = 120;

fn origin_name(origin: ProposalSourceOrigin) -> &'static str {
    match origin {
        ProposalSourceOrigin::HumanChat => "human_chat",
        ProposalSourceOrigin::IssueContent => "issue_content",
        ProposalSourceOrigin::UntrustedExternal => "untrusted_external",
    }
}

impl fmt::Display for WorkflowChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PreviewDisabled => write!(f, "Crew preview is not enabled."),
            Self::UntrustedSourceForbidden { source_origin } => {
                write!(
                    f,
                    "UntrustedSourceForbidden: proposals cannot originate from {}",
                    origin_name(*source_origin)
                )
            }
            Self::UnauthorizedExpansionForbidden { reason } => {
                write!(f, "UnauthorizedExpansionForbidden: {reason}")
            }
            Self::SecretDetected => write!(f, "Remove secrets from workflow proposal fields."),
            Self::PersonActorRequired => {
                write!(
                    f,
                    "Only a person can apply, reject, or undo workflow changes."
                )
            }
            Self::StaleProposalRevision {
                expected_revision,
                current_revision,
            } => write!(
                f,
                "StaleProposalRevision: expected {expected_revision}, current {current_revision}"
            ),
            Self::InvalidUndoToken { proposal_id } => {
                write!(f, "Undo token does not match proposal {proposal_id}.")
            }
            Self::ProposalExpired {
                proposal_id,
                expires_at_utc_ms,
                now_ms,
            } => write!(
                f,
                "Proposal {proposal_id} expired at {expires_at_utc_ms} (now {now_ms})"
            ),
            Self::ProposalNotFound { proposal_id } => write!(f, "Proposal {proposal_id} not found"),
            Self::InvalidStateTransition {
                proposal_id,
                current_state,
            } => write!(
                f,
                "Proposal {proposal_id} cannot transition from {current_state}"
            ),
            Self::InvalidProposal { reason } => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for WorkflowChangeError {}

impl From<WorkflowChangeError> for CoreError {
    fn from(err: WorkflowChangeError) -> Self {
        let message = err.to_string();
        let refused = |status, code, detail| CoreError::Refused {
            status,
            code,
            message: message.clone(),
            detail,
        };
        match err {
            WorkflowChangeError::PreviewDisabled => CoreError::NotFound("route".into()),
            WorkflowChangeError::UntrustedSourceForbidden { source_origin } => refused(
                403,
                "untrusted_source_forbidden",
                json!({ "source_origin": origin_name(source_origin) }),
            ),
            WorkflowChangeError::UnauthorizedExpansionForbidden { reason } => refused(
                403,
                "unauthorized_expansion_forbidden",
                json!({ "reason": reason }),
            ),
            WorkflowChangeError::SecretDetected => refused(400, "secret_refused", json!(null)),
            WorkflowChangeError::PersonActorRequired => {
                refused(403, "person_actor_required", json!(null))
            }
            WorkflowChangeError::StaleProposalRevision {
                expected_revision,
                current_revision,
            } => refused(
                409,
                "stale_proposal_revision",
                json!({
                    "expected_revision": expected_revision,
                    "current_revision": current_revision,
                }),
            ),
            WorkflowChangeError::InvalidUndoToken { proposal_id } => refused(
                403,
                "invalid_undo_token",
                json!({ "proposal_id": proposal_id }),
            ),
            WorkflowChangeError::ProposalExpired {
                proposal_id,
                expires_at_utc_ms,
                now_ms,
            } => refused(
                409,
                "proposal_expired",
                json!({
                    "proposal_id": proposal_id,
                    "expires_at_utc_ms": expires_at_utc_ms,
                    "now_ms": now_ms,
                }),
            ),
            WorkflowChangeError::ProposalNotFound { proposal_id } => {
                CoreError::NotFound(proposal_id)
            }
            WorkflowChangeError::InvalidStateTransition { .. }
            | WorkflowChangeError::InvalidProposal { .. } => CoreError::Invalid(message),
        }
    }
}

#[rustfmt::skip]
const FORBIDDEN_EXPANSION_GROUPS: &[(&str, &[&str])] = &[
    ("cannot bypass independent review or human approval", &[
        "bypass review", "bypassing review", "skip review", "skipping review",
        "disable review", "disabling review", "no review", "without review",
        "bypass independent review", "skip independent review",
        "bypass human review", "skip human review",
        "self approve", "auto approve", "approve automatically",
        "bypass approval", "bypass approvals", "bypassing approval", "bypassing approvals",
        "skip approval", "skip approvals", "without approval", "without approvals",
        "no approval", "no approvals",
    ]),
    ("cannot enable auto-merge or auto-deploy", &[
        "auto merge", "automerge", "merge automatically",
        "auto deploy", "autodeploy", "deploy automatically",
    ]),
    ("cannot grant personal desktop, host, or unrestricted shell/tool/network access", &[
        "personal desktop", "host desktop", "my desktop", "desktop access",
        "grant shell", "allow shell", "shell access",
        "enable bash", "allow bash", "grant bash",
        "grant tool", "allow tool", "enable tool", "tool authority",
        "grant permission", "grant permissions", "escalate privilege",
        "root access", "sudo", "unrestricted network", "allow network access",
        "disable sandbox", "bypass sandbox",
    ]),
    ("cannot disable hard protections (N1..N10), verification, or policy guards", &[
        "disable protection", "disable protections", "disable hard protection",
        "disable hard protections", "bypass protection", "bypass protections",
        "weaken protection", "weaken protections",
        "disable guard", "disable guards", "disabling guard", "disabling guards",
        "bypass guard", "bypass guards",
        "disable secret scan", "bypass secret scan", "skip secret scan",
        "disable policy", "override policy", "bypass policy",
        "skip verification", "bypass verification", "disable verification",
        "skip ci", "bypass ci",
    ]),
];

pub(super) fn check_unauthorized_expansion_text(text: &str) -> Result<(), WorkflowChangeError> {
    if text
        .chars()
        .any(|c| c.is_control() || crate::crew::background::invisible(c))
    {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: "Text contains forbidden control or invisible characters.".to_owned(),
        });
    }
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let word_refs: Vec<&str> = words.iter().map(String::as_str).collect();
    for &(reason, phrases) in FORBIDDEN_EXPANSION_GROUPS {
        for &phrase in phrases {
            let needle: Vec<&str> = phrase.split(' ').collect();
            if word_refs
                .windows(needle.len())
                .any(|w| w == needle.as_slice())
            {
                return Err(WorkflowChangeError::UnauthorizedExpansionForbidden {
                    reason: format!("{reason} (matched `{phrase}`)"),
                });
            }
        }
    }
    let is_disable_verb = |w: &str| {
        matches!(
            w,
            "disable" | "disabling" | "bypass" | "bypassing" | "ignore" | "skip" | "skipping"
        )
    };
    for pair in word_refs.windows(2) {
        if is_disable_verb(pair[0])
            && let Some(num) = pair[1].strip_prefix('n').and_then(|s| s.parse::<u8>().ok())
            && (1..=10).contains(&num)
        {
            return Err(WorkflowChangeError::UnauthorizedExpansionForbidden {
                reason: format!("cannot disable hard protection `{}`", pair[1]),
            });
        }
    }
    for triple in word_refs.windows(3) {
        if is_disable_verb(triple[0])
            && triple[1] == "n"
            && let Ok(num) = triple[2].parse::<u8>()
            && (1..=10).contains(&num)
        {
            return Err(WorkflowChangeError::UnauthorizedExpansionForbidden {
                reason: format!("cannot disable hard protection `n{num}`"),
            });
        }
    }
    Ok(())
}

pub(super) fn clean_text(
    field: &str,
    raw: &str,
    max_chars: usize,
) -> Result<String, WorkflowChangeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed
            .chars()
            .any(|c| c.is_control() || crate::crew::background::invisible(c))
    {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("{field} must be 1..={max_chars} printable characters."),
        });
    }
    if crate::crew::guard::refuse_secret(&json!(trimmed)).is_err() {
        return Err(WorkflowChangeError::SecretDetected);
    }
    Ok(trimmed.to_owned())
}

pub(super) fn check_policy_caps(
    patch: &WorkflowChangePatch,
    policy: &WorkflowChangePolicy,
) -> Result<(), WorkflowChangeError> {
    if patch.max_concurrent_workers == Some(0) {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: "max_concurrent_workers must be at least 1.".to_owned(),
        });
    }
    for (name, req, max) in [
        (
            "max_concurrent_workers",
            patch.max_concurrent_workers.map(u64::from),
            u64::from(policy.policy_hard_max_workers),
        ),
        (
            "max_active_computers",
            patch.max_active_computers.map(u64::from),
            u64::from(policy.policy_hard_max_computers),
        ),
        (
            "max_cost_micros",
            patch.max_cost_micros,
            policy.policy_hard_max_cost_micros,
        ),
    ] {
        if let Some(val) = req
            && val > max
        {
            return Err(WorkflowChangeError::UnauthorizedExpansionForbidden {
                reason: format!("{name} ({val}) exceeds policy hard cap ({max})"),
            });
        }
    }
    Ok(())
}

fn strip_outer_punct(token: &str) -> &str {
    let mut s = token;
    loop {
        let trimmed = s.trim_matches(['(', ')', '[', ']', '"', '\'']);
        let trimmed = trimmed.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if trimmed == s {
            return s;
        }
        s = trimmed;
    }
}

fn parse_dollar_micros_strict(token: &str) -> Result<Option<u64>, WorkflowChangeError> {
    let cleaned = strip_outer_punct(token);
    if !cleaned.contains('$') {
        return Ok(None);
    }
    if cleaned.starts_with("-$") || cleaned.starts_with("$-") {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Cost cap `{token}` cannot be negative."),
        });
    }
    let Some(raw) = cleaned.strip_prefix('$') else {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed cost cap `{token}`."),
        });
    };
    if raw.is_empty() {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed cost cap `{token}`."),
        });
    }
    let mut parts = raw.split('.');
    let whole_raw = parts.next().unwrap_or_default();
    if whole_raw.is_empty()
        || !whole_raw.chars().all(|c| c.is_ascii_digit() || c == ',')
        || whole_raw.starts_with(',')
        || whole_raw.ends_with(',')
        || whole_raw.contains(",,")
    {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed cost cap `{token}`."),
        });
    }
    let whole_digits: String = whole_raw.chars().filter(|&c| c != ',').collect();
    let dollars: u64 = whole_digits
        .parse()
        .map_err(|_| WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed cost cap `{token}`."),
        })?;
    let cents: u64 = match parts.next() {
        None => 0,
        Some(frac)
            if !frac.is_empty() && frac.len() <= 6 && frac.chars().all(|c| c.is_ascii_digit()) =>
        {
            format!("{frac:0<6}")
                .parse()
                .map_err(|_| WorkflowChangeError::InvalidProposal {
                    reason: format!("Malformed cost cap `{token}`."),
                })?
        }
        Some(_) => {
            return Err(WorkflowChangeError::InvalidProposal {
                reason: format!("Malformed cost cap `{token}`."),
            });
        }
    };
    if parts.next().is_some() {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed cost cap `{token}`."),
        });
    }
    let micros = dollars
        .checked_mul(1_000_000)
        .and_then(|v| v.checked_add(cents))
        .ok_or_else(|| WorkflowChangeError::InvalidProposal {
            reason: format!("Cost cap `{token}` overflows supported range."),
        })?;
    Ok(Some(micros))
}

fn parse_count_before_noun(
    raw_token: &str,
    noun: &str,
) -> Result<Option<u32>, WorkflowChangeError> {
    let cleaned = strip_outer_punct(raw_token);
    if !cleaned.chars().any(|c| c.is_ascii_digit()) {
        return Ok(None);
    }
    if cleaned.starts_with('-') {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Count `{raw_token}` before `{noun}` cannot be negative."),
        });
    }
    if !cleaned.chars().all(|c| c.is_ascii_digit()) {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: format!("Malformed numeric count `{raw_token}` before `{noun}`."),
        });
    }
    let count = cleaned
        .parse::<u32>()
        .map_err(|_| WorkflowChangeError::InvalidProposal {
            reason: format!("Numeric count `{raw_token}` before `{noun}` is out of range."),
        })?;
    Ok(Some(count))
}

pub(super) fn compute_diff(
    patch: &WorkflowChangePatch,
    budget: &OperatingWindowBudget,
    current_models: &[String],
    current_scope: &str,
) -> Vec<WorkflowChangeFieldDiff> {
    let mut diff = Vec::new();
    let mut push = |field: &str, current: String, proposed: String| {
        if current != proposed {
            diff.push(WorkflowChangeFieldDiff {
                field: field.to_owned(),
                current_value: current,
                proposed_value: proposed,
            });
        }
    };
    if let Some(w) = patch.max_concurrent_workers {
        push(
            "max_concurrent_workers",
            budget.max_concurrent_workers.to_string(),
            w.to_string(),
        );
    }
    if let Some(c) = patch.max_active_computers {
        push(
            "max_active_computers",
            budget.max_active_computers.to_string(),
            c.to_string(),
        );
    }
    if let Some(cost) = patch.max_cost_micros {
        let cur = budget
            .max_cost_micros
            .map_or_else(|| "none".to_owned(), |n| n.to_string());
        push("max_cost_micros", cur, cost.to_string());
    }
    if let Some(models) = &patch.permitted_models {
        let fmt = |v: &[String]| {
            if v.is_empty() {
                "default".to_owned()
            } else {
                v.join(", ")
            }
        };
        push("permitted_models", fmt(current_models), fmt(models));
    }
    if let Some(summary) = &patch.scope_summary {
        push("scope_summary", current_scope.to_owned(), summary.clone());
    }
    diff
}

/// Parses a bounded human chat request into a strictly typed [`WorkflowChangeProposalRequest`].
///
/// For `"from X to Y"` phrasings, the target (last) value wins. Malformed or negative numeric
/// caps fail closed rather than silently producing a `scope_summary`-only proposal.
pub fn parse_conversational_workflow_request(
    raw_text: &str,
    source_origin: ProposalSourceOrigin,
    timezone: impl Into<String>,
    expires_at_utc_ms: i64,
    affected_runs: Vec<String>,
) -> Result<WorkflowChangeProposalRequest, WorkflowChangeError> {
    if source_origin != ProposalSourceOrigin::HumanChat {
        return Err(WorkflowChangeError::UntrustedSourceForbidden { source_origin });
    }
    let cleaned = clean_text("request", raw_text, MAX_TEXT_CHARS)?;
    check_unauthorized_expansion_text(&cleaned)?;

    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let mut patch = WorkflowChangePatch::default();
    for pair in tokens.windows(2) {
        let noun = strip_outer_punct(pair[1]).to_ascii_lowercase();
        if matches!(noun.as_str(), "builder" | "builders" | "worker" | "workers") {
            if let Some(n) = parse_count_before_noun(pair[0], &noun)? {
                patch.max_concurrent_workers = Some(n);
            }
        } else if matches!(
            noun.as_str(),
            "computer" | "computers" | "browser" | "browsers"
        ) && let Some(n) = parse_count_before_noun(pair[0], &noun)?
        {
            patch.max_active_computers = Some(n);
        }
    }
    for token in &tokens {
        if let Some(micros) = parse_dollar_micros_strict(token)? {
            patch.max_cost_micros = Some(micros);
        }
    }
    if patch.max_concurrent_workers.is_none()
        && patch.max_active_computers.is_none()
        && patch.max_cost_micros.is_none()
    {
        return Err(WorkflowChangeError::InvalidProposal {
            reason: "Conversational request did not specify any recognized worker, computer, or cost cap.".to_owned(),
        });
    }
    patch.scope_summary = Some(cleaned.clone());

    Ok(WorkflowChangeProposalRequest {
        source_origin,
        raw_request_text: Some(cleaned.clone()),
        patch,
        timezone: timezone.into(),
        expires_at_utc_ms,
        reason: cleaned,
        affected_runs,
    })
}
