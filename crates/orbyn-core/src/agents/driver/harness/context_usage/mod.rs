//! Core durable-history context assembly and `ThreadUsage` mapping for `orbyn-harness`.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, btree_map::Entry};

use orbyn_contracts::{AgUiEvent, ApprovalState, QuestionState, ThreadUsage};
use orbyn_harness::{
    AssembledContext, ContextBudget, ContextItem, ContextItemKind, NormalizedUsage, OmissionRecord,
    assemble_context,
};
use orbyn_redaction::Redactor;
use orbyn_store::Store;
use serde_json::{Map, Value, json};

use crate::error::Result;

const EVENT_PAGE_SIZE: u32 = 1_000;
const MAX_EVENT_SCAN_PAGES: u32 = 10;

struct MessageAcc {
    role: String,
    first_seq: i64,
    text: String,
}

/// Reads durable thread events, `harness_step_receipts`, pending questions, approved
/// grants (reference-only), and changed files from `Store` without mutating or
/// duplicating stored history.
pub fn build_harness_context_from_store(
    store: &Store,
    thread_id: &str,
    run_id: &str,
    active_goal: Option<&str>,
    constraints: &[String],
    budget: &ContextBudget,
) -> Result<AssembledContext> {
    build_harness_context_from_store_with_scan_limits(
        store,
        thread_id,
        run_id,
        active_goal,
        constraints,
        budget,
        EVENT_PAGE_SIZE,
        MAX_EVENT_SCAN_PAGES,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_harness_context_from_store_with_scan_limits(
    store: &Store,
    thread_id: &str,
    run_id: &str,
    active_goal: Option<&str>,
    constraints: &[String],
    budget: &ContextBudget,
    page_size: u32,
    max_pages: u32,
) -> Result<AssembledContext> {
    let _thread = store.thread(thread_id)?;
    let mut items = Vec::new();

    if let Some(goal) = active_goal.map(str::trim).filter(|g| !g.is_empty()) {
        items.push(ContextItem::new(
            format!("goal:{run_id}"),
            ContextItemKind::ActiveGoal,
            goal,
            format!("run:{run_id}:active_goal"),
            true,
        ));
    }
    for (idx, c) in constraints.iter().enumerate() {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            items.push(ContextItem::new(
                format!("constraint:{run_id}:{idx}"),
                ContextItemKind::Constraint,
                trimmed,
                format!("run:{run_id}:constraint:{idx}"),
                true,
            ));
        }
    }

    for req in store.list_questions(Some(thread_id), Some(QuestionState::Pending))? {
        let lines: Vec<String> = req
            .questions
            .iter()
            .map(|q| {
                if q.header.trim().is_empty() {
                    q.question.clone()
                } else {
                    format!("{}: {}", q.header, q.question)
                }
            })
            .collect();
        let body = if lines.is_empty() {
            format!("pending question {}", req.id)
        } else {
            lines.join(" | ")
        };
        items.push(ContextItem::new(
            format!("question:{}", req.id),
            ContextItemKind::UnresolvedQuestion,
            body,
            format!("store:question_requests:{}", req.id),
            true,
        ));
    }

    // Attach approved grants strictly as references — never raw credentials or detail payloads.
    for approval in store
        .approvals_for_thread(thread_id)?
        .into_iter()
        .filter(|a| a.state == ApprovalState::Allowed)
    {
        items.push(ContextItem::grant_ref(
            format!("grant:{}", approval.id),
            format!(
                "grant_ref:approval:{}:kind={:?}:state=allowed",
                approval.id, approval.kind
            ),
            format!("store:approvals:{}", approval.id),
        ));
    }

    for file in store.changed_files(run_id)? {
        items.push(ContextItem::new(
            format!("file_rev:{run_id}:{}", file.path),
            ContextItemKind::FileRevision,
            format!("{} ({:?})", file.path, file.status),
            format!("store:changed_files:{run_id}"),
            true,
        ));
    }

    let redactor = Redactor::locked();
    for receipt in store.list_harness_receipts(run_id)? {
        let prov = format!(
            "store:harness_step_receipts:{}:{}:{}",
            receipt.key.run_id, receipt.key.step_index, receipt.key.call_id
        );
        if let Some(rev) = receipt
            .observed_revision
            .as_deref()
            .or(receipt.target_revision.as_deref())
        {
            items.push(ContextItem::new(
                format!(
                    "receipt_rev:{}:{}:{}",
                    receipt.key.run_id, receipt.key.step_index, receipt.key.call_id
                ),
                ContextItemKind::FileRevision,
                format!("{}@{rev}", receipt.tool_name),
                prov.clone(),
                true,
            ));
        }
        let body = receipt
            .redacted_result
            .as_deref()
            .map(|r| redactor.labelled(r))
            .unwrap_or_else(|| format!("state={:?}", receipt.state));
        items.push(ContextItem::new(
            format!(
                "tool_pair:{}:{}:{}",
                receipt.key.run_id, receipt.key.step_index, receipt.key.call_id
            ),
            ContextItemKind::ToolPair,
            format!(
                "tool={} call_id={} state={:?} digest={} result={body}",
                receipt.tool_name, receipt.key.call_id, receipt.state, receipt.request_digest
            ),
            prov,
            true,
        ));
    }

    let mut order = Vec::new();
    let mut msgs: BTreeMap<String, MessageAcc> = BTreeMap::new();
    let page_size = page_size.max(1);
    let mut last_seq = 0i64;
    let mut hit_scan_cap = false;

    for _page in 0..max_pages {
        let batch = store.events_after(thread_id, last_seq, page_size)?;
        let count = batch.len();
        for ev in batch {
            last_seq = ev.seq;
            match ev.event {
                AgUiEvent::TextMessageStart { message_id, role } => {
                    if let Entry::Vacant(entry) = msgs.entry(message_id.clone()) {
                        order.push(message_id);
                        entry.insert(MessageAcc {
                            role,
                            first_seq: ev.seq,
                            text: String::new(),
                        });
                    }
                }
                AgUiEvent::TextMessageContent { message_id, delta } => {
                    if let Some(acc) = msgs.get_mut(&message_id) {
                        acc.text.push_str(&delta);
                    } else {
                        order.push(message_id.clone());
                        msgs.insert(
                            message_id,
                            MessageAcc {
                                role: "assistant".to_owned(),
                                first_seq: ev.seq,
                                text: delta,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        if count < page_size as usize {
            hit_scan_cap = false;
            break;
        }
        hit_scan_cap = true;
    }

    let truncated_after_seq =
        if hit_scan_cap && !store.events_after(thread_id, last_seq, 1)?.is_empty() {
            Some(last_seq)
        } else {
            None
        };

    for id in order {
        if let Some(acc) = msgs.remove(&id).filter(|a| !a.text.is_empty()) {
            items.push(ContextItem::new(
                format!("msg:{id}"),
                ContextItemKind::HistoryMessage,
                format!("{}: {}", acc.role, acc.text),
                format!("store:thread_events:{thread_id}:seq={}", acc.first_seq),
                false,
            ));
        }
    }

    let mut assembled = assemble_context(&items, budget);
    if let Some(seq) = truncated_after_seq {
        assembled.omissions.push(OmissionRecord {
            item_id: format!("thread_events:{thread_id}:after_seq:{seq}"),
            kind: ContextItemKind::HistoryMessage,
            reason: format!(
                "thread event scan reached cap ({} events); events after seq {seq} were not scanned",
                u64::from(page_size).saturating_mul(u64::from(max_pages))
            ),
            original_bytes: 0,
        });
    }
    Ok(assembled)
}

/// Maps harness [`NormalizedUsage`] into Orbyn's [`ThreadUsage`] preserving `None`/unknown.
pub fn to_thread_usage(usage: &NormalizedUsage) -> ThreadUsage {
    let mut raw = Map::new();
    raw.insert("schema".to_owned(), json!("orbyn-harness-usage-v1"));
    for (k, v) in [
        ("input_tokens", usage.input_tokens),
        ("output_tokens", usage.output_tokens),
        ("cached_read_tokens", usage.cached_read_tokens),
        ("cache_write_tokens", usage.cache_write_tokens),
        ("reasoning_tokens", usage.reasoning_tokens),
        ("total_tokens", usage.total_tokens),
    ] {
        if let Some(val) = v {
            raw.insert(k.to_owned(), json!(val));
        }
    }
    for (k, v) in [
        ("price_source", &usage.price_source),
        ("currency", &usage.currency),
        ("price_effective_date", &usage.price_effective_date),
    ] {
        if let Some(val) = v {
            raw.insert(k.to_owned(), json!(val));
        }
    }
    if !usage.has_unknown_required_usage
        && let Some(cost) = usage
            .estimated_cost_usd
            .filter(|c| c.is_finite() && *c >= 0.0)
    {
        raw.insert("estimated_cost_usd".to_owned(), json!(cost));
    }
    ThreadUsage {
        total_tokens: usage.total_tokens,
        context_window: None,
        raw: Value::Object(raw),
    }
}

/// Repeated prompts count towards billing on every tool continuation, but
/// occupy only the latest request's context.
#[derive(Default)]
pub(super) struct TurnMeter {
    pub totals: Option<NormalizedUsage>,
    last_step: Option<u64>,
}

impl TurnMeter {
    pub fn record(
        &mut self,
        step: Option<(
            orbyn_harness::UsageDelta,
            orbyn_harness::CacheInputAccounting,
        )>,
    ) {
        self.last_step = None;
        if let Some((delta, accounting)) = step
            && !delta.is_empty()
        {
            let mut current = NormalizedUsage::default();
            current.merge_turn_usage_with_accounting(&delta, accounting);
            self.last_step = current.total_tokens;
            self.totals
                .get_or_insert_with(NormalizedUsage::default)
                .merge_turn_usage_with_accounting(&delta, accounting);
        }
    }

    pub fn finish(self, window: Option<u64>) -> ThreadUsage {
        let mut usage = to_thread_usage(&self.totals.unwrap_or_default());
        usage.context_window = window;
        usage.raw["context_used_tokens"] = json!(self.last_step);
        usage
    }
}
