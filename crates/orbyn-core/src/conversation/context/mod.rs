//! Ordered, budgeted context contributors and metadata-only provenance.

use serde::Serialize;

use crate::util::sha256_hex;

pub mod contributors;
pub mod dedup;

#[cfg(test)]
mod tests;

/// Declaration order defines deterministic sort order (`SkillInventorySummary`
/// always precedes `SelectedSkillGuidance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextStage {
    RuntimeFacts,
    RepositoryInstructions,
    SkillInventorySummary,
    CrewCoordinatorAndRestores,
    SelectedSkillGuidance,
    TurnAttachmentsAndHandoff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextOrigin {
    Host,
    Repository,
    Library,
    Skill,
    Crew,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextTrust {
    System,
    ProjectData,
    UntrustedData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    Partial,
    Omitted,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContributorInput {
    pub id: String,
    pub stage: ContextStage,
    pub priority: u16,
    pub origin: ContextOrigin,
    pub trust: ContextTrust,
    pub budget_bytes: usize,
    pub body: Option<String>,
    pub reason: Option<&'static str>,
    pub completeness: Option<Completeness>,
}

/// Metadata-only provenance for one contributor (never stores prompt/body/secret text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ContributorReceipt {
    pub id: String,
    pub stage: ContextStage,
    pub origin: ContextOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    pub bytes: usize,
    pub budget_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    pub completeness: Completeness,
    pub included: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ContextProvenance {
    pub total_bytes: usize,
    pub budget_bytes: usize,
    pub contributors: Vec<ContributorReceipt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssembledContext {
    pub text: String,
    pub provenance: ContextProvenance,
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Sort contributors deterministically by `(stage, priority, id, origin, budget_bytes, body)`
/// and assemble within per-contributor and total byte budgets.
pub fn assemble(mut inputs: Vec<ContributorInput>, budget_bytes: usize) -> AssembledContext {
    inputs.sort_by(|a, b| {
        (a.stage, a.priority, a.id.as_str(), a.origin, a.budget_bytes)
            .cmp(&(b.stage, b.priority, b.id.as_str(), b.origin, b.budget_bytes))
            .then_with(|| a.body.as_deref().cmp(&b.body.as_deref()))
    });
    let mut text = String::new();
    let mut contributors = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut rec = ContributorReceipt {
            id: input.id,
            stage: input.stage,
            origin: input.origin,
            digest: None,
            bytes: 0,
            budget_bytes: input.budget_bytes,
            reason: input.reason,
            completeness: input.completeness.unwrap_or(Completeness::Unavailable),
            included: false,
        };
        if let Some(body) = input.body.as_deref() {
            if body.is_empty() {
                rec.completeness = input.completeness.unwrap_or(Completeness::Complete);
            } else {
                let sep = usize::from(!text.is_empty());
                let rem = budget_bytes.saturating_sub(text.len());
                let slice = truncate_utf8(body, input.budget_bytes.min(rem.saturating_sub(sep)));
                if slice.is_empty() {
                    rec.reason = input.reason.or(Some("budget_exhausted"));
                    rec.completeness = Completeness::Omitted;
                } else {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(slice);
                    let cut = slice.len() < body.len();
                    rec.digest = Some(sha256_hex(slice.as_bytes()));
                    rec.bytes = slice.len();
                    rec.included = true;
                    rec.reason = cut.then_some("budget_truncated").or(input.reason);
                    let ok = input.completeness.unwrap_or(Completeness::Complete);
                    rec.completeness = if cut { Completeness::Partial } else { ok };
                }
            }
        }
        contributors.push(rec);
    }
    let provenance = ContextProvenance {
        total_bytes: text.len(),
        budget_bytes,
        contributors,
    };
    AssembledContext { text, provenance }
}
