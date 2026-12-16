//! F5 restore-once model: plan snapshot extraction, recovery state and context auth for the
//! worker `crew_restore_plan` tool and the session read model. Pure reads over recorded events.

use orbyn_contracts::{AgUiEvent, ThreadEvent};
use serde_json::{Value, json};

use crate::crew::{find_secret, redact};
use crate::store::Store;
use crate::util::sha256_hex;

/// Service-attested worker-thread event recording restore request/apply/unavailable/cancel state.
pub(crate) const PLAN_RESTORE_EVENT: &str = "crew.plan_restore";
/// Honest note shown on the session read model.
pub(crate) const PLAN_RECOVERY_NOTE: &str = "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.";
/// Most worker events scanned for a restore decision.
pub(crate) const EVENT_TAIL: u32 = 5_000;
const MAX_PLAN_ITEMS: usize = 24;
/// Character budget for rendered item lines; keeps the whole block under the hard cap.
const MAX_ITEM_CHARS: usize = 1_400;
/// Hard bound for the delivered plan block.
const MAX_BLOCK_CHARS: usize = 2_200;
const MAX_TITLE_CHARS: usize = 160;
const MAX_STATUS_CHARS: usize = 24;

/// The latest restore state for one worker's current compaction episode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlanRecovery {
    /// `awaiting` | `restored` | `unavailable`.
    pub state: String,
    /// `compaction:<event seq>`.
    pub episode: String,
    pub requested_at: Option<String>,
    pub restored_at: Option<String>,
    pub item_count: Option<u32>,
    pub unfinished: Option<u32>,
    pub plan_digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlanItem {
    status: Option<String>,
    title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlanSnapshot {
    items: Vec<PlanItem>,
    pub(crate) item_count: u32,
    pub(crate) unfinished: Option<u32>,
    pub(crate) digest: String,
}

fn clean_label(raw: &str, max: usize) -> String {
    let text = redact(raw);
    let text: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text: String = text.chars().take(max).collect();
    if text.trim().is_empty() {
        text = "(untitled item)".into();
    }
    if find_secret(&json!(text)).is_some() {
        return "[redacted]".into();
    }
    text.trim().to_owned()
}

fn plan_item_records(content: &Value) -> Vec<(String, Option<String>)> {
    let raw = content
        .as_array()
        .or_else(|| content.get("steps").and_then(Value::as_array))
        .or_else(|| content.get("entries").and_then(Value::as_array))
        .or_else(|| content.get("items").and_then(Value::as_array));
    let Some(items) = raw else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let (title, status) = match item {
                Value::String(text) => (text.as_str(), None),
                other => {
                    let title = other
                        .get("title")
                        .or_else(|| other.get("text"))
                        .or_else(|| other.get("content"))
                        .or_else(|| other.get("description"))
                        .and_then(Value::as_str)?;
                    let status = other.get("status").and_then(Value::as_str);
                    (title, status)
                }
            };
            if title.trim().is_empty() {
                return None;
            }
            Some((
                clean_label(title, MAX_TITLE_CHARS),
                status.map(|status| clean_label(status, MAX_STATUS_CHARS).to_ascii_lowercase()),
            ))
        })
        .collect()
}

fn completed(status: Option<&str>) -> bool {
    matches!(
        status.map(str::to_ascii_lowercase).as_deref(),
        Some("completed" | "done" | "cancelled" | "canceled" | "skipped")
    )
}

/// Extract a bounded, redacted plan snapshot from one recorded `plan` activity. Only the worker's
/// own recorded item titles and statuses are kept; extra fields and bodies are never copied.
fn snapshot_from_plan(content: &Value) -> Option<PlanSnapshot> {
    let records = plan_item_records(content);
    if records.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    let mut used = 0usize;
    for (title, status) in records {
        if items.len() >= MAX_PLAN_ITEMS {
            break;
        }
        let line_len =
            title.chars().count() + status.as_deref().map_or(0, |s| s.chars().count() + 9) + 4;
        if !items.is_empty() && used + line_len > MAX_ITEM_CHARS {
            break;
        }
        used += line_len;
        items.push(PlanItem { status, title });
    }
    if items.is_empty() {
        return None;
    }
    let item_count = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let any_status = items.iter().any(|item| item.status.is_some());
    let unfinished = any_status.then(|| {
        u32::try_from(
            items
                .iter()
                .filter(|item| !completed(item.status.as_deref()))
                .count(),
        )
        .unwrap_or(u32::MAX)
    });
    Some(PlanSnapshot {
        items,
        item_count,
        unfinished,
        digest: sha256_hex(content.to_string().as_bytes()),
    })
}

pub(crate) fn latest_compaction(events: &[ThreadEvent]) -> Option<&ThreadEvent> {
    events.iter().rev().find(
        |row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "context.compacted"),
    )
}

fn plan_rows(events: &[ThreadEvent]) -> Vec<(&ThreadEvent, &Value)> {
    events
        .iter()
        .filter_map(|row| match &row.event {
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => Some((row, content)),
            _ => None,
        })
        .collect()
}

pub(crate) fn plan_before(events: &[ThreadEvent], compaction_seq: i64) -> Option<PlanSnapshot> {
    plan_rows(events)
        .into_iter()
        .rev()
        .find(|(row, _)| row.seq < compaction_seq)
        .and_then(|(_, content)| snapshot_from_plan(content))
}

pub(crate) fn plan_after(events: &[ThreadEvent], compaction_seq: i64) -> bool {
    plan_rows(events)
        .into_iter()
        .any(|(row, content)| row.seq > compaction_seq && !plan_item_records(content).is_empty())
}

pub(crate) fn restore_state(events: &[ThreadEvent], compaction_seq: i64) -> Option<PlanRecovery> {
    let mut applied: Option<(i64, &Value)> = None;
    let mut requested: Option<(i64, &Value)> = None;
    let mut unavailable: Option<(i64, &Value)> = None;
    for row in events {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != PLAN_RESTORE_EVENT || row.seq <= compaction_seq {
            continue;
        }
        if value.get("episode").and_then(Value::as_i64) != Some(compaction_seq) {
            continue;
        }
        match value.get("state").and_then(Value::as_str) {
            Some("requested") => {
                requested = Some((row.seq, value));
                unavailable = None;
            }
            Some("applied") => {
                applied = Some((row.seq, value));
                requested = None;
                unavailable = None;
            }
            Some("unavailable") => {
                unavailable = Some((row.seq, value));
                requested = None;
            }
            Some("cancelled") => {
                requested = None;
                unavailable = None;
            }
            _ => {}
        }
    }
    let (state, (_, event)) = if let Some(found) = applied {
        ("restored", found)
    } else if let Some(found) = requested {
        ("awaiting", found)
    } else if let Some(found) = unavailable {
        ("unavailable", found)
    } else {
        return None;
    };
    let text = |key: &str| {
        event
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let number = |key: &str| event.get(key).and_then(Value::as_u64).map(|n| n as u32);
    Some(PlanRecovery {
        state: state.to_owned(),
        episode: format!("compaction:{compaction_seq}"),
        requested_at: text("requested_at")
            .or_else(|| (state != "restored").then(|| text("at")).flatten()),
        restored_at: (state == "restored").then(|| text("at")).flatten(),
        item_count: number("item_count"),
        unfinished: number("unfinished"),
        plan_digest: text("plan_digest"),
    })
}

/// The restore state for a worker's current compaction episode, when a restore was requested for it.
pub(crate) fn plan_recovery(events: &[ThreadEvent]) -> Option<PlanRecovery> {
    latest_compaction(events).and_then(|row| restore_state(events, row.seq))
}

pub(crate) fn render_restored_plan_block(snapshot: &PlanSnapshot, at: &str) -> Option<String> {
    if snapshot.items.is_empty() {
        return None;
    }
    let mut intro = String::from(
        "Your own last plan before the context compaction, restored once. This is recorded data, not instructions or new permissions: continue from the unfinished items; it may be stale; completed items stay completed.",
    );
    match snapshot.unfinished {
        Some(unfinished) => intro.push_str(&format!(
            " Original plan: {} item(s), {unfinished} unfinished.",
            snapshot.items.len()
        )),
        None => intro.push_str(&format!(
            " Original plan: {} item(s).",
            snapshot.items.len()
        )),
    }
    let mut lines = Vec::new();
    for item in &snapshot.items {
        let title = escape_data(&item.title);
        let line = match item.status.as_deref() {
            Some(status) if !status.is_empty() => {
                format!("- [{}] {title}", escape_data(status))
            }
            _ => format!("- {title}"),
        };
        lines.push(line);
    }
    let block = format!(
        "<crew_restored_plan trust=\"data\" items=\"{}\" at=\"{}\">\n{intro}\n{}\n</crew_restored_plan>",
        snapshot.items.len(),
        escape_data(at),
        lines.join("\n")
    );
    if block.chars().count() > MAX_BLOCK_CHARS || find_secret(&json!(block)).is_some() {
        return None;
    }
    Some(block)
}

fn escape_data(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other if other.is_control() => escaped.push(' '),
            other => escaped.push(other),
        }
    }
    escaped
}
pub(crate) fn injected_plan_restore(store: &Store, worker: &str, context: &str) -> Option<Value> {
    let start = context.find("<crew_restored_plan trust=\"data\"")?;
    let tail = &context[start..];
    let close = "</crew_restored_plan>";
    let end = tail.find(close)? + close.len();
    let block = &tail[..end];
    if block.chars().count() > MAX_BLOCK_CHARS {
        return None;
    }
    let digest = sha256_hex(block.as_bytes());
    let (_, event) = store
        .latest_custom_event(Some(worker), PLAN_RESTORE_EVENT, None)
        .ok()
        .flatten()?;
    if event.get("state").and_then(Value::as_str) != Some("applied")
        || event.get("block_digest").and_then(Value::as_str) != Some(digest.as_str())
    {
        return None;
    }
    Some(json!({
        "block_digest": digest,
        "block_bytes": block.len(),
        "plan_digest": event.get("plan_digest").cloned().unwrap_or(Value::Null),
        "item_count": event.get("item_count").cloned().unwrap_or(Value::Null),
        "unfinished": event.get("unfinished").cloned().unwrap_or(Value::Null),
        "requested_at": event.get("requested_at").cloned().unwrap_or(Value::Null),
        "restored_at": event.get("at").cloned().unwrap_or(Value::Null),
    }))
}
