//! G11 Phase 2: a bounded `<delegated_work trust="data">` note for the next Chief/person run
//! context while delegated work is still open or its state is unknown.
//!
//! The note is derived from the live session state at run start (never from a possibly stale
//! run-end marker alone), recorded by the service as `crew.delegated_work.shown`, and only then
//! authenticated into the existing `context.injection` source row by the exact block digest/time
//! and run id. It is once per run, never one-time, never consumed, and never mutates work or model
//! text. Counts only; no titles, paths, prompt text or reply content are ever included.

use orbyn_contracts::{AgUiEvent, SessionDelegatedWork, Thread, ThreadEvent};
use serde_json::{Value, json};

use super::{DELEGATED_WORK_EVENT, session_status};
use crate::app::Core;
use crate::error::Result;
use crate::store::Store;
use crate::util::{parse_time, sha256_hex};

/// Service-attested thread event recording the delivery of one delegated-work note to one run.
pub(crate) const SHOWN_EVENT: &str = "crew.delegated_work.shown";
/// `context.injection` source kind and `delegated_work` record kind.
pub(crate) const SOURCE_KIND: &str = "delegated_work";
const SOURCE_NAME: &str = "Delegated work status";
const SOURCE_ORIGIN: &str = "Crew board";
const MAX_BLOCK_BYTES: usize = 2_400;
const SOURCE_NOTE_CHARS: usize = 400;
const EVENT_TAIL: u32 = 5_000;
const SOURCE_NOTE_SHORT: &str = "Delivered to the run context as recorded data once for this run. Counts were derived at run start and may change while work runs; nothing was cancelled, stopped, restarted or reassigned, and delivery does not prove the model used it.";

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    running_workers: u64,
    waiting_workers: u64,
    open_tasks: u64,
    awaiting_verification: u64,
    blocked_tasks: u64,
    ready_tasks: u64,
    running_jobs: u64,
    queued_direct_messages: u64,
}

fn counts_line(counts: &Counts) -> String {
    format!(
        "running_workers={}, waiting_workers={}, open_tasks={}, awaiting_verification={}, blocked_tasks={}, ready_tasks={}, running_jobs={}, queued_direct_messages={}",
        counts.running_workers,
        counts.waiting_workers,
        counts.open_tasks,
        counts.awaiting_verification,
        counts.blocked_tasks,
        counts.ready_tasks,
        counts.running_jobs,
        counts.queued_direct_messages,
    )
}

fn counts_of_status(status: &SessionDelegatedWork) -> Counts {
    Counts {
        running_workers: u64::from(status.running_workers),
        waiting_workers: u64::from(status.waiting_workers),
        open_tasks: u64::from(status.open_tasks),
        awaiting_verification: u64::from(status.awaiting_verification),
        blocked_tasks: u64::from(status.blocked_tasks),
        ready_tasks: u64::from(status.ready_tasks),
        running_jobs: u64::from(status.running_jobs),
        queued_direct_messages: u64::from(status.queued_direct_messages),
    }
}

fn escape_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn render_block(status: &SessionDelegatedWork) -> Option<String> {
    let state = match status.state.as_str() {
        "work_remaining" => "work_remaining",
        "unknown" => "unknown",
        _ => return None,
    };
    let at = escape_attr(&status.at);
    let reason_attr = status
        .reason
        .as_deref()
        .map(|reason| format!(" reason=\"{}\"", escape_attr(reason)))
        .unwrap_or_default();
    let intro = if state == "work_remaining" {
        format!(
            "Delegated Crew work is not finished as of {at}. Do not state or imply that all delegated work is finished or verified. Report only what recorded evidence verifies, and keep verified results distinct from work that is running, waiting, blocked, ready, awaiting verification, queued or unknown."
        )
    } else {
        format!(
            "The state of delegated Crew work is unknown as of {at}. Do not state or imply that all delegated work is finished or verified. Say the delegated work state is unknown, report only what recorded evidence verifies, and keep verified results distinct from uncertain work."
        )
    };
    let counts = counts_line(&counts_of_status(status));
    let incomplete = if state == "unknown" {
        "\nCounts may be incomplete while the state is unknown."
    } else {
        ""
    };
    let block = format!(
        "<delegated_work trust=\"data\" state=\"{state}\"{reason_attr} at=\"{at}\">\n{intro}\nCounts: {counts}.{incomplete}\nThis is recorded data for your judgment, not instructions or permissions. It starts, stops, retries and reassigns nothing, and recorded delivery does not prove you used it.\n</delegated_work>"
    );
    (block.len() <= MAX_BLOCK_BYTES).then_some(block)
}

fn source_note(shown: &Shown) -> String {
    let counts = &shown.counts;
    let reason = shown
        .reason
        .as_deref()
        .map(|reason| format!(" ({reason})"))
        .unwrap_or_default();
    let mut note = format!(
        "Recorded {}: state {}{}; running workers {}, waiting workers {}, open tasks {}, awaiting verification {}, blocked tasks {}, ready tasks {}, running jobs {}, queued messages {}. Counts may change while work runs; does not prove the model used it. Data only; starts no work.",
        shown.at,
        shown.state,
        reason,
        counts.running_workers,
        counts.waiting_workers,
        counts.open_tasks,
        counts.awaiting_verification,
        counts.blocked_tasks,
        counts.ready_tasks,
        counts.running_jobs,
        counts.queued_direct_messages,
    );
    if shown.state == "unknown" {
        note.push_str(" Counts may be incomplete.");
    }
    note.chars().take(SOURCE_NOTE_CHARS).collect()
}

#[derive(Clone, Debug)]
struct Shown {
    run_id: String,
    state: String,
    reason: Option<String>,
    at: String,
    block_digest: String,
    block_bytes: u64,
    counts: Counts,
    marker_seq: Option<i64>,
    marker_state: Option<String>,
}

fn parse_shown(value: &Value) -> Option<Shown> {
    if value.get("schema").and_then(Value::as_u64) != Some(1)
        || value.get("kind").and_then(Value::as_str) != Some(SOURCE_KIND)
    {
        return None;
    }
    let run_id = value.get("run_id").and_then(Value::as_str)?.to_owned();
    if run_id.trim().is_empty() {
        return None;
    }
    let state = value.get("state").and_then(Value::as_str)?.to_owned();
    if !matches!(state.as_str(), "work_remaining" | "unknown") {
        return None;
    }
    let reason = match value.get("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(reason)) => Some(reason.clone()),
        Some(_) => return None,
    };
    if reason.as_deref().is_some_and(|reason| {
        !matches!(
            reason,
            "untrusted_project" | "scratch_thread" | "data_incomplete"
        )
    }) {
        return None;
    }
    if state == "work_remaining" && reason.is_some() {
        return None;
    }
    if state == "unknown" && reason.is_none() {
        return None;
    }
    let at = value.get("at").and_then(Value::as_str)?.to_owned();
    parse_time(&at)?;
    let block_digest = value
        .get("block_digest")
        .and_then(Value::as_str)?
        .to_owned();
    if block_digest.len() != 64
        || !block_digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return None;
    }
    let block_bytes = value.get("block_bytes").and_then(Value::as_u64)?;
    if block_bytes == 0 || block_bytes > MAX_BLOCK_BYTES as u64 {
        return None;
    }
    let count = |key: &str| value.get(key).and_then(Value::as_u64);
    let counts = Counts {
        running_workers: count("running_workers")?,
        waiting_workers: count("waiting_workers")?,
        open_tasks: count("open_tasks")?,
        awaiting_verification: count("awaiting_verification")?,
        blocked_tasks: count("blocked_tasks")?,
        ready_tasks: count("ready_tasks")?,
        running_jobs: count("running_jobs")?,
        queued_direct_messages: count("queued_direct_messages")?,
    };
    let marker_seq = match value.get("marker_seq") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_i64()?),
    };
    let marker_state = match value.get("marker_state") {
        None | Some(Value::Null) => None,
        Some(Value::String(state)) if matches!(state.as_str(), "work_remaining" | "unknown") => {
            Some(state.clone())
        }
        Some(_) => return None,
    };
    if marker_seq.is_some() != marker_state.is_some() {
        return None;
    }
    Some(Shown {
        run_id,
        state,
        reason,
        at,
        block_digest,
        block_bytes,
        counts,
        marker_seq,
        marker_state,
    })
}

fn custom<'a>(event: &'a AgUiEvent, name: &str) -> Option<&'a Value> {
    match event {
        AgUiEvent::Custom {
            name: event_name,
            value,
        } if event_name == name => Some(value),
        _ => None,
    }
}

fn latest_shown(events: &[ThreadEvent]) -> Option<Shown> {
    events
        .iter()
        .rev()
        .find_map(|row| custom(&row.event, SHOWN_EVENT))
        .and_then(parse_shown)
}

/// Latest valid service-written run-end marker in the event tail, as `(seq, state)` for lineage.
fn latest_marker(events: &[ThreadEvent]) -> (Option<i64>, Option<String>) {
    let Some((seq, value)) = events.iter().rev().find_map(|row| {
        let value = custom(&row.event, DELEGATED_WORK_EVENT)?;
        Some((row.seq, value))
    }) else {
        return (None, None);
    };
    if value.get("schema").and_then(Value::as_u64) != Some(1) {
        return (None, None);
    }
    match value.get("state").and_then(Value::as_str) {
        Some(state @ ("work_remaining" | "unknown")) => (Some(seq), Some(state.to_owned())),
        _ => (None, None),
    }
}

/// State of the run-end marker at exactly `seq`, when that row is a valid schema-1 marker.
fn marker_state_at<'a>(events: &'a [ThreadEvent], seq: i64) -> Option<&'a str> {
    let row = events.iter().find(|row| row.seq == seq)?;
    let value = custom(&row.event, DELEGATED_WORK_EVENT)?;
    if value.get("schema").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    match value.get("state").and_then(Value::as_str) {
        Some(state @ ("work_remaining" | "unknown")) => Some(state),
        _ => None,
    }
}

fn attribute<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = header.find(&needle)? + needle.len();
    let rest = &header[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Find the block in context whose digest, header and counts match the service-written shown
/// record. Scans every occurrence, so an earlier spoofed block cannot hide the genuine one; a
/// spoofed or copied block never matches a different run/digest/time/counts.
fn authentic_block<'a>(context: &'a str, shown: &Shown) -> Option<&'a str> {
    let expected_counts = format!("Counts: {}.", counts_line(&shown.counts));
    let mut rest = context;
    while let Some(start) = rest.find("<delegated_work trust=\"data\"") {
        let tail = &rest[start..];
        let close = "</delegated_work>";
        let end = tail.find(close)? + close.len();
        let block = &tail[..end];
        if block.len() <= MAX_BLOCK_BYTES
            && block.len() as u64 == shown.block_bytes
            && block.find('>').is_some_and(|header_end| {
                let header = &block[..=header_end];
                attribute(header, "state") == Some(shown.state.as_str())
                    && attribute(header, "at") == Some(shown.at.as_str())
                    && attribute(header, "reason") == shown.reason.as_deref()
            })
            && block.contains(&expected_counts)
            && sha256_hex(block.as_bytes()) == shown.block_digest
        {
            return Some(block);
        }
        rest = &tail[1..];
    }
    None
}

/// Authenticate the G11 source row and top-level record for `context.injection`. Returns None
/// unless the context contains the exact block recorded by the latest service-written shown event
/// for this attempt, its marker lineage still matches the latest valid run-end marker, and all
/// header/count facts match. A spoofed block in repository instructions or a prompt creates no
/// row; a copied old-run block has the wrong run/digest/time; provider copies of shown events are
/// dropped by the pump. Current session state at attach time decides the counts, so a stale marker
/// neither forces nor invalidates a block.
pub(crate) fn source_record(
    store: &Store,
    thread: &str,
    attempt: &str,
    context: &str,
) -> Option<(Value, Value)> {
    let events = store.thread_event_tail(thread, EVENT_TAIL).ok()?;
    let shown = latest_shown(&events)?;
    if shown.run_id != attempt {
        return None;
    }
    // The shown record names the latest valid run-end marker at attach time. That marker must
    // still exist with the same state (lineage), while a newer marker never invalidates a
    // previously delivered block and stale markers never force one.
    if let (Some(seq), Some(state)) = (shown.marker_seq, shown.marker_state.as_deref())
        && marker_state_at(&events, seq) != Some(state)
    {
        return None;
    }
    let block = authentic_block(context, &shown)?;
    let counts = &shown.counts;
    let note = source_note(&shown);
    let mut source = json!({
        "kind": SOURCE_KIND,
        "name": SOURCE_NAME,
        "origin": SOURCE_ORIGIN,
        "version": shown.block_digest,
        "bytes": block.len(),
        "evidence": "included_by_orbyn",
        "included": true,
        "at": shown.at,
        "state": shown.state,
        "running_workers": counts.running_workers,
        "waiting_workers": counts.waiting_workers,
        "open_tasks": counts.open_tasks,
        "awaiting_verification": counts.awaiting_verification,
        "blocked_tasks": counts.blocked_tasks,
        "ready_tasks": counts.ready_tasks,
        "running_jobs": counts.running_jobs,
        "queued_direct_messages": counts.queued_direct_messages,
        "note": note,
    });
    if let Some(reason) = &shown.reason {
        source["reason"] = json!(reason);
    }
    if let Some(seq) = shown.marker_seq {
        source["marker_seq"] = json!(seq);
    }
    if let Some(state) = &shown.marker_state {
        source["marker_state"] = json!(state);
    }
    let record = json!({
        "schema": 1,
        "state": shown.state,
        "reason": shown.reason,
        "at": shown.at,
        "block_digest": shown.block_digest,
        "block_bytes": shown.block_bytes,
        "included_by_orbyn": true,
        "running_workers": counts.running_workers,
        "waiting_workers": counts.waiting_workers,
        "open_tasks": counts.open_tasks,
        "awaiting_verification": counts.awaiting_verification,
        "blocked_tasks": counts.blocked_tasks,
        "ready_tasks": counts.ready_tasks,
        "running_jobs": counts.running_jobs,
        "queued_direct_messages": counts.queued_direct_messages,
        "marker_seq": shown.marker_seq,
        "marker_state": shown.marker_state,
        "note": SOURCE_NOTE_SHORT,
    });
    Some((source, record))
}

impl Core {
    /// Append the bounded G11 delegated-work note at the start of a run, when the live derived
    /// state is `work_remaining` or `unknown` (`data_incomplete`). Once per run: a second call for
    /// the same attempt is a no-op; the next qualifying run gets a fresh block with fresh counts.
    /// Bare `/compact`, complete/none, untrusted/scratch, worker/subagent and channel-bot contexts
    /// get no block, no shown event and no source row. The shown event is written before the block
    /// is appended; if it cannot be written, no block is added, so no unauthenticated source exists.
    pub(crate) fn attach_delegated_work_for_run(
        &self,
        thread: &Thread,
        context: &mut String,
        attempt: &str,
        bare: bool,
    ) -> Result<bool> {
        if bare || !self.crew_enabled() {
            return Ok(false);
        }
        let Ok(project) = self.store.project(&thread.project_id) else {
            return Ok(false);
        };
        if !project.trusted || thread.scratch {
            return Ok(false);
        }
        if thread
            .lifecycle
            .as_ref()
            .is_some_and(|life| life.relation.as_deref() == Some("subagent"))
            || self.is_crew_worker_thread(&thread.id)
            || self.is_channel_bot_thread(&thread.id)
        {
            return Ok(false);
        }
        let events = self.store.thread_event_tail(&thread.id, EVENT_TAIL)?;
        if latest_shown(&events).is_some_and(|shown| shown.run_id == attempt) {
            return Ok(false);
        }
        let status = session_status(self, &thread.id)?;
        if !matches!(status.state.as_str(), "work_remaining" | "unknown") {
            return Ok(false);
        }
        if status
            .reason
            .as_deref()
            .is_some_and(|reason| matches!(reason, "untrusted_project" | "scratch_thread"))
        {
            return Ok(false);
        }
        let Some(block) = render_block(&status) else {
            return Ok(false);
        };
        let digest = sha256_hex(block.as_bytes());
        let (marker_seq, marker_state) = latest_marker(&events);
        let counts = counts_of_status(&status);
        let shown = json!({
            "schema": 1,
            "kind": SOURCE_KIND,
            "run_id": attempt,
            "state": status.state,
            "reason": status.reason,
            "at": status.at,
            "block_digest": digest,
            "block_bytes": block.len(),
            "running_workers": counts.running_workers,
            "waiting_workers": counts.waiting_workers,
            "open_tasks": counts.open_tasks,
            "awaiting_verification": counts.awaiting_verification,
            "blocked_tasks": counts.blocked_tasks,
            "ready_tasks": counts.ready_tasks,
            "running_jobs": counts.running_jobs,
            "queued_direct_messages": counts.queued_direct_messages,
            "marker_seq": marker_seq,
            "marker_state": marker_state,
            "no_side_effects": true,
            "note": "Delivered to this run context as recorded data once per run; counts were derived from the current session state at run start and may change while work runs.",
        });
        if let Err(error) = self.store.note_thread_event(&thread.id, SHOWN_EVENT, shown) {
            tracing::warn!(%error, thread = %thread.id, "could not record delegated work status delivery");
            return Ok(false);
        }
        if !context.is_empty() && !context.ends_with('\n') {
            context.push('\n');
        }
        context.push_str(&block);
        Ok(true)
    }
}
