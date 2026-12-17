//! K9-a candidate collection for person-selected recorded-context restoration: durable local
//! records only (messages, tool results, decisions, approvals, verification evidence, summary, plan,
//! instructions; facts in `facts`). No provider history or raw payloads; full text only in the block.
use std::collections::HashSet;
use std::path::Path;

use orbyn_contracts::{
    AgUiEvent, ContextRestoreCandidates, SessionContextRestore, SessionRestoreCandidate,
    SessionRestoreItem, Thread, ThreadEvent,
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
mod block;
mod facts;
mod inject;
mod select;
mod target;
mod tools;

pub(crate) use tools::{
    context_candidates_tool_spec, restore_context_chief_tool_spec, restore_context_worker_tool_spec,
};

pub(crate) use inject::{injected_context_restore, merge_restore, push_context_restore_sources};

/// Service-attested audit/selection event on the worker thread.
pub(crate) const EVENT: &str = "crew.context_restore";
/// The three actors that may initiate a selection: the person (routes), the Chief (Crew tool)
/// and the worker (own MCP tool).
pub(crate) const ACTOR_PERSON: &str = "person";
pub(crate) const ACTOR_CHIEF: &str = "chief";
pub(crate) const ACTOR_WORKER: &str = "worker";

/// The actor recorded on a `crew.context_restore` event; older events without one read `person`.
pub(crate) fn event_actor(value: &Value) -> &str {
    value
        .get("actor")
        .and_then(Value::as_str)
        .filter(|actor| matches!(*actor, ACTOR_PERSON | ACTOR_CHIEF | ACTOR_WORKER))
        .unwrap_or(ACTOR_PERSON)
}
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
    /// Ids of secret-bearing recorded items omitted from `records` (never their text); read by
    /// the apply layer in the stacked apply PR to report `secret` unavailability.
    #[allow(dead_code)]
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
    escape_data(text).replace(['\n', '\t'], " ")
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

/// Where a recorded candidate came from: its recorded time (when any) and message/tool role.
struct Origin {
    at: Option<String>,
    role: Option<String>,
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
    origin: Origin,
    pre_reason: Option<&str>,
) -> Option<Result<CandidateRecord, String>> {
    let Origin { at, role } = origin;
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
    let push = |item: Option<Result<CandidateRecord, String>>,
                records: &mut Vec<CandidateRecord>,
                secret_ids: &mut HashSet<String>,
                secret_omitted: &mut u32| {
        match item {
            Some(Ok(record)) => records.push(record),
            Some(Err(id)) => {
                secret_ids.insert(id);
                *secret_omitted = secret_omitted.saturating_add(1);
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
            Origin {
                at: Some(message.ts),
                role: Some(message.role),
            },
            None,
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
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
            Origin {
                at: Some(row.ts.clone()),
                role: Some("tool".to_owned()),
            },
            None,
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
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
            Origin {
                at: Some(decision.updated_at.clone()),
                role: None,
            },
            None,
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
    }

    facts::collect(
        core,
        worker_id,
        &mut records,
        &mut secret_ids,
        &mut secret_omitted,
    )?;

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
            Origin {
                at: Some(row.ts.clone()),
                role: None,
            },
            None,
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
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
            Origin {
                at: Some(row.ts.clone()),
                role: None,
            },
            already.then_some("already_restored"),
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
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
            Origin {
                at: None,
                role: None,
            },
            None,
        );
        push(item, &mut records, &mut secret_ids, &mut secret_omitted);
    }
    // Keep message/tool/decision/approval/verification/summary group order; within each group items
    // are newest first.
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

fn item_string(item: &Value, key: &str) -> Option<String> {
    item.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn read_items(value: &Value) -> Vec<SessionRestoreItem> {
    event_items(value)
        .iter()
        .filter_map(|item| {
            Some(SessionRestoreItem {
                id: item_string(item, "id")?,
                kind: item_string(item, "kind")?,
                label: item_string(item, "label"),
                source: item_string(item, "source")?,
                source_digest: item_string(item, "source_digest"),
                bytes: item.get("bytes").and_then(Value::as_u64),
            })
        })
        .collect()
}

pub(super) fn restore_event(row: &ThreadEvent) -> Option<&Value> {
    match &row.event {
        AgUiEvent::Custom { name, value } if name == EVENT => Some(value),
        _ => None,
    }
}

/// The latest selection state for `episode_seq`. A pending selection on an episode that is no longer
/// the worker's latest completed compaction reads `superseded` (and apply writes that audit event).
pub(super) fn read_state_for_episode(
    events: &[ThreadEvent],
    episode_seq: i64,
    latest_compaction_seq: Option<i64>,
) -> Option<SessionContextRestore> {
    let episode = episode_name(episode_seq);
    let mut latest: Option<(i64, &Value)> = None;
    for row in events {
        let Some(value) = restore_event(row) else {
            continue;
        };
        if value.get("episode").and_then(Value::as_str) != Some(episode.as_str()) {
            continue;
        }
        if latest.is_none_or(|(seq, _)| row.seq >= seq) {
            latest = Some((row.seq, value));
        }
    }
    let (_, value) = latest?;
    let state = value
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unavailable");
    let selection_id = value
        .get("selection_id")
        .and_then(Value::as_str)?
        .to_owned();
    let requested_at = events
        .iter()
        .filter_map(|row| restore_event(row).map(|value| (row, value)))
        .filter(|(_, value)| {
            value.get("selection_id").and_then(Value::as_str) == Some(selection_id.as_str())
                && value.get("state").and_then(Value::as_str) == Some("requested")
        })
        .map(|(row, _)| row.ts.clone())
        .next_back()
        .or_else(|| value.get("at").and_then(Value::as_str).map(str::to_owned))?;
    let stale =
        state == "requested" && latest_compaction_seq.is_some_and(|latest| latest != episode_seq);
    let effective = if stale { "superseded" } else { state };
    let reason = if stale {
        Some("episode_superseded".to_owned())
    } else {
        value
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Some(SessionContextRestore {
        state: effective.to_owned(),
        episode,
        selection_id,
        actor: event_actor(value).to_owned(),
        requested_at,
        applied_at: (effective == "applied")
            .then(|| value.get("at").and_then(Value::as_str).map(str::to_owned))
            .flatten(),
        item_count: value.get("item_count").and_then(Value::as_u64).unwrap_or(0) as u32,
        bytes: value.get("bytes").and_then(Value::as_u64).unwrap_or(0),
        items: read_items(value),
        reason,
        note: NOTE.to_owned(),
    })
}

/// The worker's latest selection state (for `SessionWorker.context_restore`), using the latest
/// completed compaction episode as the current one.
pub(crate) fn read_state(events: &[ThreadEvent]) -> Option<SessionContextRestore> {
    let latest = latest_completed_compaction(events)?;
    // The newest selection event overall wins. A pending or superseded selection on an older
    // episode still reads (as superseded) so the UI can show why it did not apply; an older applied/
    // cancelled/unavailable selection is history and the current episode has no state yet.
    let newest = events.iter().rev().find_map(|row| {
        let value = restore_event(row)?;
        let state = value.get("state").and_then(Value::as_str)?;
        let episode = value
            .get("episode")
            .and_then(Value::as_str)
            .and_then(parse_episode)?;
        Some((episode, state))
    });
    match newest {
        Some((episode, state))
            if episode != latest && matches!(state, "requested" | "superseded") =>
        {
            read_state_for_episode(events, episode, Some(latest))
        }
        _ => read_state_for_episode(events, latest, Some(latest)),
    }
}
