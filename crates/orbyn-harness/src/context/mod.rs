//! Bounded context assembly, compaction, provenance/omission tracking,
//! and model usage accounting for the first-party harness.
//! Pure Rust with zero network, OS, or storage dependencies.

pub mod usage;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub use usage::{
    BudgetStopReason, CacheInputAccounting, NormalizedUsage, PriceCard, RunBudgetLimits,
    RunBudgetTracker,
};

pub const DEFAULT_MAX_CONTEXT_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_TOOL_OUTPUT_BYTES: usize = 4 * 1024;
pub const MAX_BOUNDED_COMPACTION_RETRIES: u8 = 1;
pub const MAX_GRANT_REF_LEN: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ContextItemKind {
    ActiveGoal,
    Constraint,
    UnresolvedQuestion,
    GrantRef,
    FileRevision,
    ToolPair,
    HistoryMessage,
    CompactionSummary,
}

impl ContextItemKind {
    pub fn is_protected(self) -> bool {
        matches!(
            self,
            Self::ActiveGoal
                | Self::Constraint
                | Self::UnresolvedQuestion
                | Self::GrantRef
                | Self::FileRevision
                | Self::ToolPair
        )
    }
}

/// One provenance-tagged item in bounded context assembly (grants are reference-only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextItem {
    pub id: String,
    pub kind: ContextItemKind,
    pub content: String,
    pub byte_len: usize,
    pub provenance: String,
    pub pinned: bool,
}

impl ContextItem {
    pub fn new(
        id: impl Into<String>,
        kind: ContextItemKind,
        content: impl Into<String>,
        provenance: impl Into<String>,
        pinned: bool,
    ) -> Self {
        let content = content.into();
        let byte_len = content.len();
        Self {
            id: id.into(),
            kind,
            content,
            byte_len,
            provenance: provenance.into(),
            pinned,
        }
    }

    /// Creates a pinned `GrantRef` storing only a sanitized reference identifier, never raw secrets.
    pub fn grant_ref(
        id: impl Into<String>,
        grant_reference: impl Into<String>,
        provenance: impl Into<String>,
    ) -> Self {
        let sanitized = sanitize_grant_reference(&grant_reference.into());
        Self::new(id, ContextItemKind::GrantRef, sanitized, provenance, true)
    }

    fn must_retain(&self) -> bool {
        self.pinned || self.kind.is_protected()
    }
}

fn sanitize_grant_reference(raw: &str) -> String {
    if raw.is_empty() || raw.len() > MAX_GRANT_REF_LEN {
        return "grant_ref:redacted".to_owned();
    }
    let valid_chars = raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'=' | b'/' | b'-'));
    if !valid_chars {
        return "grant_ref:redacted".to_owned();
    }
    let lower = raw.to_ascii_lowercase();
    let has_secret_prefix = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "akia",
        "xoxb-",
        "eyj",
        "-----begin",
        "bearer",
        "basic",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if has_secret_prefix {
        "grant_ref:redacted".to_owned()
    } else {
        raw.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmissionRecord {
    pub item_id: String,
    pub kind: ContextItemKind,
    pub reason: String,
    pub original_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBudget {
    pub max_bytes: usize,
    pub max_tool_output_bytes: usize,
    pub max_compaction_retries: u8,
}

impl Default for ContextBudget {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_CONTEXT_BYTES,
            max_tool_output_bytes: DEFAULT_MAX_TOOL_OUTPUT_BYTES,
            max_compaction_retries: MAX_BOUNDED_COMPACTION_RETRIES,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssembledContext {
    pub items: Vec<ContextItem>,
    pub omissions: Vec<OmissionRecord>,
    pub original_history_preserved: bool,
    pub total_bytes: usize,
    pub compacted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SummaryError {
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompactionOutcome {
    Compacted {
        context: AssembledContext,
        attempts: u8,
    },
    Cancelled {
        context: AssembledContext,
        attempts: u8,
    },
    Failed {
        context: AssembledContext,
        attempts: u8,
        reason: String,
    },
}

/// Truncates `text` to at most `max_bytes` on a valid UTF-8 character boundary.
pub fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn omission(
    item_id: String,
    kind: ContextItemKind,
    reason: String,
    original_bytes: usize,
) -> OmissionRecord {
    OmissionRecord {
        item_id,
        kind,
        reason,
        original_bytes,
    }
}

fn sum_bytes(items: &[ContextItem]) -> usize {
    items
        .iter()
        .map(|i| i.byte_len)
        .fold(0usize, usize::saturating_add)
}

fn prepare_retained_item(
    item: &ContextItem,
    budget: &ContextBudget,
    omissions: &mut Vec<OmissionRecord>,
) -> ContextItem {
    let mut prepared = item.clone();
    if prepared.kind == ContextItemKind::GrantRef {
        prepared.content = sanitize_grant_reference(&prepared.content);
        prepared.byte_len = prepared.content.len();
        return prepared;
    }
    if prepared.kind == ContextItemKind::ToolPair
        && prepared.content.len() > budget.max_tool_output_bytes
    {
        let original_bytes = prepared.content.len();
        let truncated = truncate_utf8_bytes(&prepared.content, budget.max_tool_output_bytes);
        let kept = truncated.len();
        prepared.content = truncated;
        prepared.byte_len = kept;
        let reason = format!(
            "tool output truncated from {original_bytes} to {kept} bytes (provenance: {})",
            prepared.provenance
        );
        omissions.push(omission(
            prepared.id.clone(),
            prepared.kind,
            reason,
            original_bytes,
        ));
    } else {
        prepared.byte_len = prepared.content.len();
    }
    prepared
}

/// Assembles a bounded context from immutable `history` without mutating original history.
/// Always retains protected working-set items, truncates oversized tool outputs with
/// explicit omissions, and trims oldest history messages first when over `budget.max_bytes`.
pub fn assemble_context(history: &[ContextItem], budget: &ContextBudget) -> AssembledContext {
    let mut seen_ids = BTreeSet::new();
    let mut omissions = Vec::new();
    let mut retained: Vec<(usize, ContextItem)> = Vec::new();
    let mut trimmable: Vec<(usize, ContextItem)> = Vec::new();

    for (idx, item) in history.iter().enumerate() {
        if !seen_ids.insert(item.id.clone()) {
            continue;
        }
        if item.must_retain() {
            retained.push((idx, prepare_retained_item(item, budget, &mut omissions)));
        } else {
            let mut copy = item.clone();
            copy.byte_len = copy.content.len();
            trimmable.push((idx, copy));
        }
    }

    let retained_bytes = retained
        .iter()
        .map(|(_, item)| item.byte_len)
        .fold(0usize, usize::saturating_add);
    let mut remaining = budget.max_bytes.saturating_sub(retained_bytes);

    let mut kept_trimmable: Vec<(usize, ContextItem)> = Vec::new();
    let mut omitted_trimmable: Vec<(usize, OmissionRecord)> = Vec::new();

    for (idx, item) in trimmable.into_iter().rev() {
        if item.byte_len <= remaining {
            remaining = remaining.saturating_sub(item.byte_len);
            kept_trimmable.push((idx, item));
        } else {
            omitted_trimmable.push((
                idx,
                OmissionRecord {
                    item_id: item.id,
                    kind: item.kind,
                    reason: format!(
                        "omitted to stay within {} byte context budget (provenance: {})",
                        budget.max_bytes, item.provenance
                    ),
                    original_bytes: item.byte_len,
                },
            ));
        }
    }

    omitted_trimmable.sort_by_key(|(idx, _)| *idx);
    omissions.extend(omitted_trimmable.into_iter().map(|(_, rec)| rec));

    let mut combined = retained;
    combined.extend(kept_trimmable);
    combined.sort_by_key(|(idx, _)| *idx);

    let items: Vec<ContextItem> = combined.into_iter().map(|(_, item)| item).collect();
    let total_bytes = sum_bytes(&items);
    AssembledContext {
        items,
        omissions,
        original_history_preserved: true,
        total_bytes,
        compacted: false,
    }
}

/// Builds one deduplicated copy of context, user input, and approved skills.
/// Deduplicates by `id` so repeated legitimate user turns (e.g., `"continue"`) are preserved.
pub fn assemble_turn_context(
    history: &[ContextItem],
    user_input: Option<&ContextItem>,
    approved_skills: &[ContextItem],
    budget: &ContextBudget,
) -> AssembledContext {
    let mut combined = Vec::with_capacity(
        history.len() + approved_skills.len() + usize::from(user_input.is_some()),
    );
    let mut seen_ids = BTreeSet::new();

    let mut push_unique = |item: &ContextItem| {
        if seen_ids.insert(item.id.clone()) {
            combined.push(item.clone());
        }
    };
    for item in history {
        push_unique(item);
    }
    for skill in approved_skills {
        push_unique(skill);
    }
    if let Some(input) = user_input {
        push_unique(input);
    }
    assemble_context(&combined, budget)
}

/// Runs bounded history compaction with at most one retry, cancellation support,
/// and failed-summary fallback that preserves the active goal and never replays actions.
pub fn compact_with_retry<F>(
    original_history: &[ContextItem],
    budget: &ContextBudget,
    cancel: &CancellationToken,
    mut summarize: F,
) -> CompactionOutcome
where
    F: FnMut(&[ContextItem], u8) -> Result<String, SummaryError>,
{
    let fallback = || assemble_context(original_history, budget);
    let cancelled = |attempts| CompactionOutcome::Cancelled {
        context: fallback(),
        attempts,
    };
    if cancel.is_cancelled() {
        return cancelled(0);
    }

    let compactable: Vec<ContextItem> = original_history
        .iter()
        .filter(|item| !item.must_retain())
        .cloned()
        .collect();
    let max_attempts = 1u8.saturating_add(
        budget
            .max_compaction_retries
            .min(MAX_BOUNDED_COMPACTION_RETRIES),
    );
    let mut attempts = 0u8;
    let mut last_error = String::from("compaction failed");

    for attempt in 1..=max_attempts {
        if cancel.is_cancelled() {
            return cancelled(attempts);
        }
        attempts = attempt;
        match summarize(&compactable, attempt) {
            Ok(_) if cancel.is_cancelled() => return cancelled(attempts),
            Ok(text) if text.trim().is_empty() => {
                last_error = "compaction produced an empty summary".to_owned();
            }
            Ok(text) => {
                return CompactionOutcome::Compacted {
                    context: build_compacted_context(
                        original_history,
                        budget,
                        text.trim(),
                        attempt,
                    ),
                    attempts,
                };
            }
            Err(SummaryError::Cancelled) => return cancelled(attempts),
            Err(SummaryError::Failed(reason)) => last_error = reason,
        }
    }
    CompactionOutcome::Failed {
        context: fallback(),
        attempts,
        reason: last_error,
    }
}

fn build_compacted_context(
    original_history: &[ContextItem],
    budget: &ContextBudget,
    trimmed_summary: &str,
    attempt: u8,
) -> AssembledContext {
    let mut omissions = Vec::new();
    let mut items = Vec::new();
    let mut seen_ids = BTreeSet::new();

    for item in original_history {
        if !seen_ids.insert(item.id.clone()) {
            continue;
        }
        if item.must_retain() {
            items.push(prepare_retained_item(item, budget, &mut omissions));
        } else {
            omissions.push(OmissionRecord {
                item_id: item.id.clone(),
                kind: item.kind,
                reason: format!(
                    "compacted into bounded summary (provenance: {})",
                    item.provenance
                ),
                original_bytes: item.content.len(),
            });
        }
    }

    let retained_bytes = sum_bytes(&items);
    let summary_cap = budget.max_bytes.saturating_sub(retained_bytes);
    let bounded_summary = truncate_utf8_bytes(trimmed_summary, summary_cap);
    if bounded_summary.len() < trimmed_summary.len() {
        let reason = format!(
            "compaction summary truncated from {} to {} bytes",
            trimmed_summary.len(),
            bounded_summary.len()
        );
        omissions.push(omission(
            "compaction-summary".to_owned(),
            ContextItemKind::CompactionSummary,
            reason,
            trimmed_summary.len(),
        ));
    }

    if !bounded_summary.is_empty() {
        items.push(ContextItem::new(
            "compaction-summary",
            ContextItemKind::CompactionSummary,
            bounded_summary,
            format!("compaction:attempt-{attempt}"),
            false,
        ));
    }
    let total_bytes = sum_bytes(&items);

    AssembledContext {
        items,
        omissions,
        original_history_preserved: true,
        total_bytes,
        compacted: true,
    }
}

/// Clears prior provider-private summaries on an account/profile switch while preserving
/// durable Orbyn history and recording explicit omissions.
pub fn invalidate_on_account_switch(
    current: &AssembledContext,
    original_history: &[ContextItem],
    budget: &ContextBudget,
    new_account_id: &str,
) -> AssembledContext {
    let mut omissions: Vec<OmissionRecord> = current
        .items
        .iter()
        .filter(|item| item.kind == ContextItemKind::CompactionSummary)
        .map(|item| OmissionRecord {
            item_id: item.id.clone(),
            kind: item.kind,
            reason: format!(
                "invalidated provider summary on account switch to {new_account_id} (provenance: {})",
                item.provenance
            ),
            original_bytes: item.byte_len,
        })
        .collect();

    let durable_only: Vec<ContextItem> = original_history
        .iter()
        .filter(|item| item.kind != ContextItemKind::CompactionSummary)
        .cloned()
        .collect();

    let mut rebuilt = assemble_context(&durable_only, budget);
    omissions.extend(rebuilt.omissions);
    rebuilt.omissions = omissions;
    rebuilt.original_history_preserved = true;
    rebuilt.compacted = false;
    rebuilt
}
