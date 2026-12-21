//! Priority-tiered history selector and UTF-8 safe handoff renderer.

use std::collections::HashSet;

use orbyn_contracts::{HistoricalItem, HistoricalItemKind};

use super::budget::{HandoffBudget, estimate_tokens};
pub use super::extract::{COMMAND_OUTPUT_TAIL_CHARS, extract_historical_items};

/// Maximum number of newest omitted item IDs carried in a handoff coverage header.
pub const MAX_OMITTED_ITEM_IDS: usize = 20;

/// Result of selecting and rendering thread history within a `HandoffBudget`.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectedHistory {
    pub summary_text: String,
    pub included_items: Vec<HistoricalItem>,
    pub omitted_item_ids: Vec<String>,
    pub omitted_count: u64,
    pub estimated_tokens: u64,
    pub token_budget: u64,
}

/// Truncates `text` to at most `max_bytes` on a valid UTF-8 character boundary.
pub(crate) fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn is_activity_kind(kind: HistoricalItemKind) -> bool {
    matches!(
        kind,
        HistoricalItemKind::CommandExecution
            | HistoricalItemKind::FileChange
            | HistoricalItemKind::Error
            | HistoricalItemKind::ProposedPlan
            | HistoricalItemKind::RunInterruptResult
    )
}

fn format_item(item: &HistoricalItem) -> String {
    match item.kind {
        HistoricalItemKind::UserMessage => format!("user: {}", item.text),
        HistoricalItemKind::AssistantMessage => format!("assistant: {}", item.text),
        HistoricalItemKind::CommandExecution => format!("[command] {}", item.text),
        HistoricalItemKind::FileChange => format!("[file_change] {}", item.text),
        HistoricalItemKind::Error => format!("[error] {}", item.text),
        HistoricalItemKind::ProposedPlan => format!("[proposed_plan] {}", item.text),
        HistoricalItemKind::RunInterruptResult => format!("[interrupted] {}", item.text),
        HistoricalItemKind::PinnedConstraint => format!("[pinned] {}", item.text),
        HistoricalItemKind::ActivePlan => format!("[active_plan] {}", item.text),
    }
}

fn render_items(items: &[HistoricalItem]) -> String {
    let mut out = String::new();
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format_item(item));
    }
    out
}

fn recovery_hint(thread_id: &str) -> String {
    format!(
        "Use orbyn_thread_read({{ thread_id: \"{thread_id}\", view: \"item\", item_id: \"<id>\", max_chars_per_item: 4000 }}) to inspect omitted items."
    )
}

fn compute_reserved_header_bytes(
    thread_id: &str,
    items: &[HistoricalItem],
    available_bytes: usize,
) -> usize {
    let hint = recovery_hint(thread_id);
    let max_count = items.len().max(1);
    let min_compact = format!("[Handoff coverage: omitted {max_count} item(s). {hint}]\n\n");
    let header_cap = available_bytes / 8;

    if header_cap >= min_compact.len() {
        let mut id_lens: Vec<usize> = items.iter().map(|item| item.id.len()).collect();
        id_lens.sort_unstable_by(|a, b| b.cmp(a));
        id_lens.truncate(MAX_OMITTED_ITEM_IDS);
        let ids_bytes: usize =
            id_lens.iter().sum::<usize>() + id_lens.len().saturating_sub(1).saturating_mul(2);
        let prefix =
            format!("[Handoff coverage: omitted {max_count} item(s) (newest omitted IDs: ");
        let suffix = format!("). {hint}]\n\n");
        let max_with_ids = prefix.len() + ids_bytes + suffix.len();
        max_with_ids.min(header_cap)
    } else if min_compact.len() <= available_bytes {
        min_compact.len()
    } else {
        available_bytes
    }
}

fn render_coverage_header(
    thread_id: &str,
    omitted_count: u64,
    omitted_item_ids: &[String],
    max_bytes: usize,
) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let hint = recovery_hint(thread_id);
    let prefix =
        format!("[Handoff coverage: omitted {omitted_count} item(s) (newest omitted IDs: ");
    let suffix = format!("). {hint}]\n\n");

    let mut ids_buf = String::new();
    let mut included_ids = 0usize;
    for id in omitted_item_ids.iter().take(MAX_OMITTED_ITEM_IDS) {
        let sep_len = if included_ids == 0 { 0 } else { 2 };
        let next_len = prefix.len() + ids_buf.len() + sep_len + id.len() + suffix.len();
        if next_len > max_bytes {
            break;
        }
        if included_ids > 0 {
            ids_buf.push_str(", ");
        }
        ids_buf.push_str(id);
        included_ids += 1;
    }

    if included_ids > 0 {
        return format!("{prefix}{ids_buf}{suffix}");
    }

    let compact = format!("[Handoff coverage: omitted {omitted_count} item(s). {hint}]\n\n");
    if compact.len() <= max_bytes {
        compact
    } else {
        truncate_utf8_prefix(&compact, max_bytes).to_owned()
    }
}

fn normalize_items(
    candidates: &[HistoricalItem],
    pinned_constraints: &[HistoricalItem],
    active_plan: Option<&HistoricalItem>,
) -> (Vec<HistoricalItem>, usize, Option<usize>) {
    let mut seen_pinned = HashSet::new();
    let mut pinned: Vec<HistoricalItem> = Vec::new();
    for item in pinned_constraints.iter().chain(
        candidates
            .iter()
            .filter(|item| item.kind == HistoricalItemKind::PinnedConstraint),
    ) {
        if item.id.is_empty() || seen_pinned.insert(item.id.clone()) {
            let mut normalized = item.clone();
            normalized.kind = HistoricalItemKind::PinnedConstraint;
            pinned.push(normalized);
        }
    }
    pinned.sort_by_key(|item| item.seq);

    let resolved_plan: Option<HistoricalItem> = active_plan
        .cloned()
        .or_else(|| {
            candidates
                .iter()
                .filter(|item| item.kind == HistoricalItemKind::ActivePlan)
                .max_by_key(|item| item.seq)
                .cloned()
        })
        .map(|mut plan| {
            plan.kind = HistoricalItemKind::ActivePlan;
            plan
        });

    let mut seen_timeline = HashSet::new();
    let mut timeline: Vec<HistoricalItem> = Vec::new();
    for item in candidates {
        if matches!(
            item.kind,
            HistoricalItemKind::PinnedConstraint | HistoricalItemKind::ActivePlan
        ) {
            continue;
        }
        if item.id.is_empty() || seen_timeline.insert(item.id.clone()) {
            timeline.push(item.clone());
        }
    }
    timeline.sort_by_key(|item| item.seq);

    let mut all_items =
        Vec::with_capacity(pinned.len() + usize::from(resolved_plan.is_some()) + timeline.len());
    let pinned_count = pinned.len();
    all_items.extend(pinned);
    let plan_idx = resolved_plan.map(|plan| {
        let idx = all_items.len();
        all_items.push(plan);
        idx
    });
    all_items.extend(timeline);
    (all_items, pinned_count, plan_idx)
}

fn build_priority_order(
    all_items: &[HistoricalItem],
    pinned_count: usize,
    plan_idx: Option<usize>,
) -> Vec<(u8, usize)> {
    let timeline_start = pinned_count + usize::from(plan_idx.is_some());
    let timeline = &all_items[timeline_start..];

    let latest_user = timeline
        .iter()
        .rposition(|item| item.kind == HistoricalItemKind::UserMessage)
        .map(|pos| timeline_start + pos);
    let latest_assistant = timeline
        .iter()
        .rposition(|item| item.kind == HistoricalItemKind::AssistantMessage)
        .map(|pos| timeline_start + pos);
    let first_user = timeline
        .iter()
        .position(|item| item.kind == HistoricalItemKind::UserMessage)
        .map(|pos| timeline_start + pos)
        .filter(|idx| Some(*idx) != latest_user);
    let latest_activity = timeline
        .iter()
        .rposition(|item| is_activity_kind(item.kind))
        .map(|pos| timeline_start + pos);

    let mut added = vec![false; all_items.len()];
    let mut order: Vec<(u8, usize)> = Vec::with_capacity(all_items.len());
    let mut push_if_new = |tier: u8, idx: usize| {
        if !added[idx] {
            added[idx] = true;
            order.push((tier, idx));
        }
    };

    // Tier 1: latest user message and latest assistant message.
    if let Some(idx) = latest_user {
        push_if_new(1, idx);
    }
    if let Some(idx) = latest_assistant {
        push_if_new(1, idx);
    }

    // Tier 2: original first user message, all pinned constraints, and active plan.
    if let Some(idx) = first_user {
        push_if_new(2, idx);
    }
    for idx in 0..pinned_count {
        push_if_new(2, idx);
    }
    if let Some(idx) = plan_idx {
        push_if_new(2, idx);
    }

    // Tier 3: latest non-conversation activity item.
    if let Some(idx) = latest_activity {
        push_if_new(3, idx);
    }

    // Tier 4: remaining conversation turns, newest-first.
    for idx in (timeline_start..all_items.len()).rev() {
        if matches!(
            all_items[idx].kind,
            HistoricalItemKind::UserMessage | HistoricalItemKind::AssistantMessage
        ) {
            push_if_new(4, idx);
        }
    }

    // Tier 5: remaining activity items, newest-first.
    for idx in (timeline_start..all_items.len()).rev() {
        if is_activity_kind(all_items[idx].kind) {
            push_if_new(5, idx);
        }
    }

    order
}

/// Selects and renders thread history using the 5-tier priority model while enforcing
/// `summary_text.len() <= budget.available_bytes` and `estimated_tokens <= budget.available_tokens`.
pub fn select_history(
    thread_id: &str,
    candidates: &[HistoricalItem],
    pinned_constraints: &[HistoricalItem],
    active_plan: Option<&HistoricalItem>,
    budget: &HandoffBudget,
) -> SelectedHistory {
    let (mut all_items, pinned_count, plan_idx) =
        normalize_items(candidates, pinned_constraints, active_plan);
    let effective_available_bytes = budget
        .available_bytes
        .min(usize::try_from(budget.available_tokens.saturating_mul(4)).unwrap_or(usize::MAX));

    if all_items.is_empty() || effective_available_bytes == 0 {
        let mut omitted: Vec<&HistoricalItem> = all_items.iter().collect();
        omitted.sort_by_key(|a| std::cmp::Reverse(a.seq));
        let omitted_item_ids: Vec<String> = omitted
            .iter()
            .take(MAX_OMITTED_ITEM_IDS)
            .map(|item| item.id.clone())
            .collect();
        return SelectedHistory {
            summary_text: String::new(),
            included_items: Vec::new(),
            omitted_item_ids,
            omitted_count: all_items.len() as u64,
            estimated_tokens: 0,
            token_budget: budget.available_tokens,
        };
    }

    let full_text = render_items(&all_items);
    if full_text.len() <= effective_available_bytes {
        let estimated_tokens = estimate_tokens(&full_text);
        return SelectedHistory {
            summary_text: full_text,
            included_items: all_items,
            omitted_item_ids: Vec::new(),
            omitted_count: 0,
            estimated_tokens,
            token_budget: budget.available_tokens,
        };
    }

    if all_items.len() == 1 {
        let label_len = full_text.len().saturating_sub(all_items[0].text.len());
        if effective_available_bytes > label_len {
            let kept =
                truncate_utf8_prefix(&all_items[0].text, effective_available_bytes - label_len)
                    .to_owned();
            if !kept.is_empty() {
                all_items[0].truncated = kept.len() < all_items[0].text.len();
                all_items[0].text = kept;
                let summary_text = render_items(&all_items);
                let estimated_tokens = estimate_tokens(&summary_text);
                return SelectedHistory {
                    summary_text,
                    included_items: all_items,
                    omitted_item_ids: Vec::new(),
                    omitted_count: 0,
                    estimated_tokens,
                    token_budget: budget.available_tokens,
                };
            }
        }
    }

    let reserved_header_bytes =
        compute_reserved_header_bytes(thread_id, &all_items, effective_available_bytes);
    let items_byte_budget = effective_available_bytes.saturating_sub(reserved_header_bytes);
    let prioritized = build_priority_order(&all_items, pinned_count, plan_idx);

    let mut selected = vec![false; all_items.len()];
    let mut used_bytes = 0usize;

    for (tier, idx) in prioritized {
        let rendered = format_item(&all_items[idx]);
        let sep = usize::from(used_bytes > 0);
        if used_bytes + sep + rendered.len() <= items_byte_budget {
            selected[idx] = true;
            used_bytes += sep + rendered.len();
        } else if tier <= 2 && used_bytes == 0 && items_byte_budget > 0 {
            let label_len = rendered.len().saturating_sub(all_items[idx].text.len());
            if items_byte_budget > label_len {
                let kept_text =
                    truncate_utf8_prefix(&all_items[idx].text, items_byte_budget - label_len)
                        .to_owned();
                if !kept_text.is_empty() {
                    if kept_text.len() < all_items[idx].text.len() {
                        all_items[idx].truncated = true;
                    }
                    all_items[idx].text = kept_text;
                    let truncated_len = format_item(&all_items[idx]).len();
                    if truncated_len <= items_byte_budget {
                        selected[idx] = true;
                        used_bytes = truncated_len;
                    }
                }
            }
        }
    }

    let mut included_items = Vec::new();
    let mut omitted: Vec<&HistoricalItem> = Vec::new();
    for (idx, item) in all_items.iter().enumerate() {
        if selected[idx] {
            included_items.push(item.clone());
        } else {
            omitted.push(item);
        }
    }
    omitted.sort_by_key(|a| std::cmp::Reverse(a.seq));
    let omitted_count = omitted.len() as u64;
    let omitted_item_ids: Vec<String> = omitted
        .iter()
        .take(MAX_OMITTED_ITEM_IDS)
        .map(|item| item.id.clone())
        .collect();

    let body = render_items(&included_items);
    let mut summary_text = if omitted_count > 0 {
        let header = render_coverage_header(
            thread_id,
            omitted_count,
            &omitted_item_ids,
            reserved_header_bytes,
        );
        if body.is_empty() {
            header
        } else {
            format!("{header}{body}")
        }
    } else {
        body
    };

    if summary_text.len() > effective_available_bytes {
        summary_text = truncate_utf8_prefix(&summary_text, effective_available_bytes).to_owned();
    }
    let estimated_tokens = estimate_tokens(&summary_text);

    SelectedHistory {
        summary_text,
        included_items,
        omitted_item_ids,
        omitted_count,
        estimated_tokens,
        token_budget: budget.available_tokens,
    }
}
