//! Pure builder helpers for standard ordered context contributors.

use crate::util::sha256_hex;

use super::dedup::{ContextDeliveryPolicy, SkillSummaryMode};
use super::{
    Completeness as C, ContextOrigin as O, ContextStage as S, ContextTrust as T, ContributorInput,
};

pub const MAX_SKILL_INVENTORY_SUMMARY_BYTES: usize = 2_048;
pub const MAX_SELECTED_SKILL_GUIDANCE_BYTES: usize = 4_096;
const MAX_PREVIEW_SKILL_NAMES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillPointer {
    pub name: String,
    pub origin: String,
    pub digest: Option<String>,
}

pub fn stage_contributor(
    id: impl Into<String>,
    stage: S,
    origin: O,
    trust: T,
    budget_bytes: usize,
    body: Option<String>,
) -> ContributorInput {
    ContributorInput {
        id: id.into(),
        stage,
        priority: 0,
        origin,
        trust,
        budget_bytes,
        body,
        reason: None,
        completeness: None,
    }
}

fn data(id: &str, stage: S, origin: O, cap: usize, body: Option<String>) -> ContributorInput {
    stage_contributor(id, stage, origin, T::ProjectData, cap, body)
}

pub fn repository_instructions(
    policy: ContextDeliveryPolicy,
    body: Option<String>,
    cap: usize,
) -> ContributorInput {
    let body = policy.inject_instructions.then_some(body).flatten();
    let id = "repository_instructions";
    let mut item = data(id, S::RepositoryInstructions, O::Repository, cap, body);
    if !policy.inject_instructions {
        item.reason = policy.instructions_skip_reason;
        let ok = item.reason == Some("native_provider_owned");
        item.completeness = Some(if ok { C::Complete } else { C::Omitted });
    }
    item
}

/// Build a bounded `SkillInventorySummary` (`<= 2,048` bytes even at 5,000+ skills).
pub fn skill_inventory_summary<N: AsRef<str>>(
    skill_names: &[N],
    mode: SkillSummaryMode,
) -> ContributorInput {
    let mut names: Vec<&str> = skill_names.iter().map(AsRef::as_ref).collect();
    names.sort_unstable();
    names.dedup();
    let total = names.len();
    let digest = sha256_hex(names.join("\n").as_bytes());
    let label = match mode {
        SkillSummaryMode::NativeRootBounded => "native_root_bounded",
        SkillSummaryMode::BoundedInventorySummary => "bounded_inventory_summary",
    };
    let footer = "</orbyn_skill_inventory>";
    let mut body = format!(
        "<orbyn_skill_inventory count=\"{total}\" digest=\"sha256:{}\" mode=\"{label}\">\n",
        &digest[..16]
    );
    let mut shown = 0usize;
    for name in names.iter().take(MAX_PREVIEW_SKILL_NAMES) {
        let line = format!("- {name}\n");
        if body.len() + line.len() + footer.len() + 96 > MAX_SKILL_INVENTORY_SUMMARY_BYTES {
            break;
        }
        body.push_str(&line);
        shown += 1;
    }
    if shown < total {
        let more = total - shown;
        body.push_str(&format!("... and {more} more skills (use skill tools)\n"));
    }
    body.push_str(footer);
    let cap = MAX_SKILL_INVENTORY_SUMMARY_BYTES;
    let id = "skill_inventory_summary";
    data(id, S::SkillInventorySummary, O::Library, cap, Some(body))
}

/// Build bounded `SelectedSkillGuidance` pointers (ordered after `SkillInventorySummary`).
pub fn selected_skill_guidance(mut ptrs: Vec<SkillPointer>, budget: usize) -> ContributorInput {
    ptrs.sort_by(|a, b| (&a.name, &a.origin).cmp(&(&b.name, &b.origin)));
    let mut body = format!("<orbyn_selected_skills count=\"{}\">\n", ptrs.len());
    for p in &ptrs {
        body.push_str(&format!("- {} (origin={}", p.name, p.origin));
        if let Some(d) = &p.digest {
            body.push_str(&format!(", digest={d}"));
        }
        body.push_str(")\n");
    }
    body.push_str("</orbyn_selected_skills>");
    let cap = budget.min(MAX_SELECTED_SKILL_GUIDANCE_BYTES);
    let id = "selected_skill_guidance";
    data(id, S::SelectedSkillGuidance, O::Skill, cap, Some(body))
}
