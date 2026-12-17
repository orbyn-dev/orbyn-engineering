//! K9-a candidate collection for person-selected recorded-context restoration.
//!
//! Everything here is read from durable local records: live `thread_messages` (rewound text is
//! already gone), recorded `ToolCallResult` content, active decisions, a provider-recorded
//! compaction `summary`, the F5 pre-compaction plan snapshot, and current instruction files. No
//! provider history, reasoning, raw payloads, tool-call replay or attachment bytes are read, and
//! no full recorded text leaves this module except into the escaped restored block at apply.

use std::collections::HashSet;
use std::path::Path;

use orbyn_contracts::{
    AgUiEvent, ContextRestoreCandidates, SessionRestoreCandidate, Thread, ThreadEvent,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::plan_restore::{
    latest_compaction, plan_before, render_restored_plan_block, restore_state,
};
use crate::crew::{find_secret, redact};
use crate::error::{CoreError, Result};
use crate::project::instructions::{InstructionReadState, discover};
use crate::util::sha256_hex;

mod apply;
mod select;

pub(crate) use apply::read_state;

/// Service-attested audit/selection event on the worker thread.
pub(crate) const EVENT: &str = "crew.context_restore";
/// Candidate list cap.
pub(crate) const CANDIDATES_MAX: usize = 40;
/// Selection item cap.
pub(crate) const SELECTION_MAX: usize = 8;
/// Per recorded item cap (UTF-8 bytes); larger items are listed `too_large`, never trimmed.
pub(crate) const ITEM_MAX_BYTES: usize = 4 * 1024;
/// Whole restored selection block cap including the wrapper and any plan-via-F5 block.
pub(crate) const BLOCK_MAX_BYTES: usize = 12 * 1024;
/// Redacted preview cap in characters.
pub(crate) const PREVIEW_CHARS: usize = 160;
/// Longest selection id accepted.
pub(crate) const SELECTION_ID_CHARS: usize = 120;
/// How many recorded messages are scanned for candidates.
const MESSAGE_SCAN: usize = 2_000;
/// Honest note for the read model and applied state.
pub(crate) const NOTE: &str = "Selected recorded context is restored once into the next sent worker run. It is recorded data, not instructions or permissions; provider history is untouched and no tool calls are replayed; the provider may or may not have retained or used it.";

/// One collected candidate with the exact recorded text kept only for digest verification and the
/// escaped applied block.
#[derive(Clone)]
pub(super) struct CandidateRecord {
    pub candidate: SessionRestoreCandidate,
    pub text: String,
}

pub(super) struct Collected {
    pub records: Vec<CandidateRecord>,
    /// Ids of secret-bearing recorded items omitted from `records` (never their text).
    pub secret_ids: HashSet<String>,
    pub secret_omitted: u32,
}

impl Collected {
    pub(super) fn find(&self, id: &str) -> Option<&CandidateRecord> {
        self.records.iter().find(|record| record.candidate.id == id)
    }
}

/// Parse `compaction:<seq>` or a bare decimal seq into the compaction event seq.
pub(super) fn parse_episode(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let seq = text.strip_prefix("compaction:").unwrap_or(text);
    if seq.is_empty() || !seq.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    seq.parse().ok()
}

pub(super) fn episode_name(seq: i64) -> String {
    format!("compaction:{seq}")
}

pub(super) fn latest_completed_compaction(events: &[ThreadEvent]) -> Option<i64> {
    latest_compaction(events).map(|row| row.seq)
}

pub(super) fn compaction_row(events: &[ThreadEvent], seq: i64) -> Option<&ThreadEvent> {
    events.iter().find(|row| {
        row.seq == seq
            && matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "context.compacted")
    })
}

/// Escape recorded text as data inside the restored block: tags, attributes and quotes can never
/// close `<restored-item>` or the wrapper, and control characters are spaces.
pub(super) fn escape_data(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other if other.is_control() && other != '\n' && other != '\t' => escaped.push(' '),
            other => escaped.push(other),
        }
    }
    escaped
}

pub(super) fn escape_attr(text: &str) -> String {
    escape_data(text).replace('\n', " ").replace('\t', " ")
}

/// A redacted, single-line preview of at most 160 characters; never full content.
pub(super) fn preview(text: &str) -> String {
    let cleaned = redact(text);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= PREVIEW_CHARS {
        return collapsed;
    }
    let mut short: String = collapsed.chars().take(PREVIEW_CHARS - 1).collect();
    short.push('…');
    short
}

fn reference(kind: &str, reference: String) -> String {
    format!("{kind}:{reference}")
}

/// Build one candidate + internal record; secret-bearing items return `Secret`, empty items
/// `None`. A non-selectable pre-reason (`already_restored`) is kept. Text over the 4 KiB cap is
/// listed `too_large`, never trimmed.
fn candidate(
    kind: &str,
    source: &str,
    reference_text: String,
    label: Option<String>,
    text: String,
    at: Option<String>,
    role: Option<String>,
    pre_reason: Option<&str>,
) -> Option<Result<CandidateRecord, String>> {
    if text.trim().is_empty() {
        return None;
    }
    let id = reference(kind, reference_text.clone());
    if find_secret(&json!(text)).is_some() {
        return Some(Err(id));
    }
    let bytes = text.len() as u64;
    let too_large = text.len() > ITEM_MAX_BYTES;
    let reason = if too_large {
        Some("too_large".to_owned())
    } else {
        pre_reason.map(str::to_owned)
    };
    let digest = sha256_hex(text.as_bytes());
    Some(Ok(CandidateRecord {
        candidate: SessionRestoreCandidate {
            id,
            kind: kind.to_owned(),
            source: source.to_owned(),
            reference: reference_text,
            label,
            preview: Some(preview(&text)),
            bytes,
            source_digest: digest,
            at,
            role,
            selectable: reason.is_none(),
            reason,
        },
        text,
    }))
}

fn decision_text(decision: &orbyn_contracts::CrewDecision) -> Option<String> {
    let version = decision.current_version.as_ref()?;
    Some(format!(
        "{} ({}) — {}",
        decision.title.trim(),
        version.choice_kind.trim(),
        version.rule_summary.trim()
    ))
}

/// Collect every candidate for one worker thread and completed compaction episode, newest first
/// within recorded groups. Secret items are counted/recorded by id only; over-cap items stay listed
/// as `too_large`; plan items are routed through F5 and marked `already_restored` when F5 already
/// restored that episode.
pub(super) fn collect(
    core: &Core,
    worker: &Thread,
    worker_id: &str,
    episode_seq: i64,
    events: &[ThreadEvent],
) -> Result<Collected> {
    let mut records = Vec::new();
    let mut secret_ids = HashSet::new();
    let mut secret_omitted = 0u32;
    let mut push = |item: Option<Result<CandidateRecord, String>>,
                    records: &mut Vec<CandidateRecord>| {
        match item {
            Some(Ok(record)) => records.push(record),
            Some(Err(id)) => {
                secret_ids.insert(id);
                secret_omitted = secret_omitted.saturating_add(1);
            }
            None => {}
        }
    };

    // User/assistant message text from the live thread_messages table; rewound text is already
    // absent, and only messages recorded before this compaction episode are offered.
    let messages = core.store.thread_messages(worker_id, MESSAGE_SCAN)?;
    for message in messages.into_iter().rev() {
        if message.seq >= episode_seq || !matches!(message.role.as_str(), "user" | "assistant") {
            continue;
        }
        let kind = if message.role == "user" {
            "user_text"
        } else {
            "assistant_text"
        };
        let label = if message.role == "user" {
            "User message"
        } else {
            "Assistant text"
        };
        let item = candidate(
            kind,
            "thread_message",
            format!("message:{}", message.message_id),
            Some(label.to_owned()),
            message.text,
            Some(message.ts),
            Some(message.role),
            None,
        );
        push(item, &mut records);
    }

    // Recorded tool result content only; never tool arguments, reasoning, raw payloads or calls.
    for row in events.iter().rev() {
        if row.seq >= episode_seq {
            continue;
        }
        let AgUiEvent::ToolCallResult {
            tool_call_id,
            content,
            ..
        } = &row.event
        else {
            continue;
        };
        let item = candidate(
            "tool_result",
            "event",
            format!("tool:{tool_call_id}"),
            Some("Tool result".to_owned()),
            content.clone(),
            Some(row.ts.clone()),
            Some("tool".to_owned()),
            None,
        );
        push(item, &mut records);
    }

    // Active project decisions by decision id; re-read and digest-checked at apply.
    let mut decisions = core
        .store
        .list_active_decisions_if_trusted(&worker.project_id)?;
    decisions.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    for decision in decisions {
        let Some(text) = decision_text(&decision) else {
            continue;
        };
        let item = candidate(
            "decision",
            "decision",
            format!("decision:{}", decision.id),
            Some(decision.title.clone()),
            text,
            Some(decision.updated_at.clone()),
            None,
            None,
        );
        push(item, &mut records);
    }

    // A provider-recorded compaction summary only; never generated by Orbyn.
    if let Some(row) = compaction_row(events, episode_seq)
        && let AgUiEvent::Custom { value, .. } = &row.event
        && let Some(summary) = value.get("summary").and_then(Value::as_str)
    {
        let item = candidate(
            "compaction_summary",
            "event",
            episode_name(episode_seq),
            Some("Compaction summary".to_owned()),
            summary.to_owned(),
            Some(row.ts.clone()),
            None,
            None,
        );
        push(item, &mut records);
    }

    // The worker's own pre-compaction plan snapshot is routed through F5; the digest is over the
    // deterministic F5 block so it is stable between list, select and apply.
    if let Some(row) = compaction_row(events, episode_seq)
        && let Some(snapshot) = plan_before(events, episode_seq)
        && let Some(block) = render_restored_plan_block(&snapshot, &row.ts)
    {
        let unfinished = snapshot
            .unfinished
            .map(|count| format!(", {count} unfinished"))
            .unwrap_or_default();
        let already =
            restore_state(events, episode_seq).is_some_and(|recovery| recovery.state == "restored");
        let item = candidate(
            "plan_snapshot",
            "plan",
            episode_name(episode_seq),
            Some(format!(
                "Worker plan snapshot ({} item(s){unfinished})",
                snapshot.item_count
            )),
            block,
            Some(row.ts.clone()),
            None,
            already.then_some("already_restored"),
        );
        push(item, &mut records);
    }

    // Current instruction files in the worker's checkout only; no historical body is stored, and
    // each file is re-read and digest-checked at apply.
    let checkout = Path::new(&worker.cwd);
    let discovery = discover(checkout, &[]);
    for file in discovery.files {
        if file.state != InstructionReadState::Available {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(checkout.join(&file.path)) else {
            continue;
        };
        let item = candidate(
            "instruction",
            "instruction",
            file.path.clone(),
            Some(file.path.clone()),
            content,
            None,
            None,
            None,
        );
        push(item, &mut records);
    }
    // Keep message/tool/decision/summary group order; within each group items are newest first.
    Ok(Collected {
        records,
        secret_ids,
        secret_omitted,
    })
}

/// Build the bounded candidate-list response (40 listed, total before cap, secret count separate).
pub(super) fn candidates_response(
    worker_id: &str,
    episode_seq: i64,
    collected: Collected,
) -> ContextRestoreCandidates {
    let total = u32::try_from(collected.records.len()).unwrap_or(u32::MAX);
    let truncated = collected.records.len() > CANDIDATES_MAX;
    let candidates = collected
        .records
        .into_iter()
        .take(CANDIDATES_MAX)
        .map(|record| record.candidate)
        .collect();
    ContextRestoreCandidates {
        worker_thread_id: worker_id.to_owned(),
        episode: episode_name(episode_seq),
        candidates,
        total,
        truncated,
        secret_omitted: collected.secret_omitted,
    }
}

/// Validate a selection id: 1..=120 printable characters, no control characters.
pub(super) fn valid_selection_id(raw: &str) -> Result<String> {
    let text = raw.trim();
    if text.is_empty()
        || text.chars().count() > SELECTION_ID_CHARS
        || text.chars().any(char::is_control)
    {
        return Err(CoreError::Refused {
            status: 422,
            code: "restore_invalid_request",
            message: "A selection id must be 1 to 120 printable characters.".into(),
            detail: Value::Null,
        });
    }
    Ok(text.to_owned())
}

/// Refusal helper for validation/cap responses.
pub(super) fn refuse(status: u16, code: &'static str, message: &str) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message: message.into(),
        detail: Value::Null,
    }
}

/// One applied selected item as recorded in `crew.context_restore` (includes its ref/label).
pub(super) fn event_items(value: &Value) -> Vec<Value> {
    value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The authenticated selected-context record in `context.injection`. Only an applied
/// `crew.context_restore` event whose `block_digest` matches the exact block in run context
/// authenticates it; a spoofed block creates no record, source rows or restore facts.
pub(crate) fn injected_context_restore(
    store: &crate::store::Store,
    worker: &str,
    context: &str,
) -> Option<Value> {
    let block = restored_block(context)?;
    let digest = sha256_hex(block.as_bytes());
    let (_, event) = store
        .latest_custom_event(Some(worker), EVENT, None)
        .ok()
        .flatten()?;
    if event.get("state").and_then(Value::as_str) != Some("applied")
        || event.get("block_digest").and_then(Value::as_str) != Some(digest.as_str())
    {
        return None;
    }
    let selected: Vec<Value> = event_items(&event)
        .into_iter()
        .filter(|item| item_string(item, "kind").as_deref() != Some("plan_snapshot"))
        .map(|item| {
            json!({
                "kind": item_string(&item, "kind"),
                "ref": item_string(&item, "ref"),
                "source_digest": item_string(&item, "source_digest"),
                "bytes": item.get("bytes").cloned().unwrap_or(json!(0)),
                "label": item_string(&item, "label"),
            })
        })
        .collect();
    if selected.is_empty() {
        return None;
    }
    Some(json!({
        "selection_id": event.get("selection_id").cloned().unwrap_or(Value::Null),
        "episode": event.get("episode").cloned().unwrap_or(Value::Null),
        "block_bytes": block.len(),
        "items": selected,
    }))
}

/// Add K9 restore facts and per-item sources to an existing `context.injection` record.
pub(crate) fn push_context_restore_sources(sources: &mut Vec<Value>, record: &Value) {
    let Some(items) = record.get("items").and_then(Value::as_array) else {
        return;
    };
    for item in items {
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("recorded_context");
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .filter(|label| !label.trim().is_empty())
            .unwrap_or(kind);
        sources.push(json!({
            "kind": "restored_item",
            "name": label,
            "origin": "orbyn",
            "version": item.get("source_digest").cloned().unwrap_or(Value::Null),
            "bytes": item.get("bytes").cloned().unwrap_or(Value::Null),
            "evidence": "included_by_orbyn",
            "included": true,
            "note": "selected recorded context; included by Orbyn, provider confirmation unknown",
        }));
    }
}

pub(crate) fn merge_restore(restore: &mut Value, record: &Value) {
    let items: Vec<Value> = record
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    json!({
                        "kind": item.get("kind").cloned().unwrap_or(Value::Null),
                        "ref": item.get("ref").cloned().unwrap_or(Value::Null),
                        "source_digest": item.get("source_digest").cloned().unwrap_or(Value::Null),
                        "bytes": item.get("bytes").cloned().unwrap_or(json!(0)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(required) = restore
        .get_mut("required_restored")
        .and_then(Value::as_array_mut)
    {
        required.push(json!("recorded_context"));
    }
    restore["selected_restored"] = json!(items);
}
