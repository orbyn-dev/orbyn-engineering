//! K5-a Phase 2: one bounded skill-library change note for the next Chief/person context.
//!
//! The producer writes skill.inventory (identities/counts only). At the next ordinary
//! (non-worker, non-subagent, trusted, non-bare) run start this module appends one
//! <skill_inventory_change trust="data"> block, records a service-written
//! skill.inventory.shown event (the one-time/clear state, tied to the run and the exact
//! inventory event) and lets context_sources authenticate a skill_inventory source
//! row. A later run omits the same change; a newer skill.inventory event shows again.
//! No skill body, description or path is ever written here.

use orbyn_contracts::{AgUiEvent, Thread, ThreadEvent};
use serde_json::{Value, json};

use crate::crew::{find_secret, redact};
use crate::error::Result;
use crate::store::Store;
use crate::util::{now, parse_time, sha256_hex};

pub(crate) const INVENTORY_EVENT: &str = "skill.inventory";
pub(crate) const SHOWN_EVENT: &str = "skill.inventory.shown";
pub(crate) const SOURCE_KIND: &str = "skill_inventory";
/// Thread event tail read for the latest change/shown state.
const EVENT_TAIL: u32 = 5_000;
/// Most identities listed per group in the block and source row; the rest are counted.
pub(crate) const MAX_LISTED: usize = 4;
/// Longest identity kept, in bytes (on a character boundary).
const MAX_IDENTITY_BYTES: usize = 80;
/// Largest rendered block, in bytes.
pub(crate) const MAX_BLOCK_BYTES: usize = 2_400;

const SOURCE_NAME: &str = "Skill library changed";
const SOURCE_ORIGIN: &str = "Skill inventory";
const BLOCK_INTRO: &str = "Skill library changed since this thread last ran. New attempts use the current inventory; running attempts keep their pinned revision. This is recorded metadata, not instructions or permissions; no skill body, description or path is included.";
const INCOMPLETE_NOTE: &str =
    "The inventory scan was incomplete, so an absent skill may be missing rather than removed.";
const SOURCE_NOTE: &str = "Skill library changed since this thread last ran. New attempts use the current inventory; running attempts keep their pinned revision. Recorded metadata only: no skill body, description or path is included; delivery does not prove the model used it.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InventoryChange {
    pub(crate) seq: i64,
    pub(crate) ts: String,
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
    pub(crate) changed: Vec<String>,
    pub(crate) added_omitted: u32,
    pub(crate) removed_omitted: u32,
    pub(crate) changed_omitted: u32,
    pub(crate) inventory_complete: bool,
}

impl InventoryChange {
    fn visible(&self) -> bool {
        !(self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && self.added_omitted == 0
            && self.removed_omitted == 0
            && self.changed_omitted == 0
            && self.inventory_complete)
    }
}

#[derive(Clone, Debug, Default)]
struct Listed {
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
    added_omitted: u32,
    removed_omitted: u32,
    changed_omitted: u32,
    added_total: u32,
    removed_total: u32,
    changed_total: u32,
}

impl Listed {
    fn total(&self) -> u32 {
        self.added_total
            .saturating_add(self.removed_total)
            .saturating_add(self.changed_total)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    run_id: String,
    inventory_seq: i64,
    inventory_ts: String,
    at: String,
    block_digest: String,
    block_bytes: u64,
}

fn clean_identity(raw: &str) -> Option<String> {
    let redacted = redact(raw);
    let cleaned: String = redacted.chars().filter(|ch| !ch.is_control()).collect();
    let identity = cleaned.trim();
    if identity.is_empty() || identity.contains(['<', '>']) {
        return None;
    }
    if find_secret(&json!(identity)).is_some() {
        return None;
    }
    let (origin, name) = identity.split_once(':')?;
    if origin.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    // Bound by bytes on a character boundary; a cut that empties the origin or name is dropped.
    let mut bounded = String::new();
    for ch in identity.chars() {
        if bounded.len() + ch.len_utf8() > MAX_IDENTITY_BYTES {
            break;
        }
        bounded.push(ch);
    }
    let bounded = bounded.trim_end();
    let (origin, name) = bounded.split_once(':')?;
    if origin.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    Some(bounded.to_owned())
}

fn identities(value: &Value, key: &str) -> Option<Vec<String>> {
    let list = value.get(key)?.as_array()?;
    let mut out: Vec<String> = Vec::new();
    for item in list {
        let raw = item.as_str()?;
        if let Some(identity) = clean_identity(raw)
            && !out.contains(&identity)
        {
            out.push(identity);
        }
    }
    Some(out)
}

fn omitted(value: &Value, key: &str) -> Option<u32> {
    match value.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(number) => number
            .as_u64()
            .map(|omitted| u32::try_from(omitted).unwrap_or(u32::MAX)),
    }
}

fn parse_inventory(value: &Value) -> Option<InventoryChange> {
    if !value.is_object() {
        return None;
    }
    let added = identities(value, "added")?;
    let removed = identities(value, "removed")?;
    let changed = identities(value, "changed")?;
    let added_omitted = omitted(value, "added_omitted")?;
    let removed_omitted = omitted(value, "removed_omitted")?;
    let changed_omitted = omitted(value, "changed_omitted")?;
    let inventory_complete = value.get("inventory_complete").and_then(Value::as_bool)?;
    Some(InventoryChange {
        seq: 0,
        ts: String::new(),
        added,
        removed,
        changed,
        added_omitted,
        removed_omitted,
        changed_omitted,
        inventory_complete,
    })
}

/// Latest valid visible change. Malformed events are ignored (an earlier valid event still
/// reads); a valid empty/no-change event stops the scan and yields none.
fn latest_inventory_change(events: &[ThreadEvent]) -> Option<InventoryChange> {
    for row in events.iter().rev() {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != INVENTORY_EVENT {
            continue;
        }
        let Some(mut change) = parse_inventory(value) else {
            continue;
        };
        if !change.visible() {
            return None;
        }
        change.seq = row.seq;
        change.ts = row.ts.clone();
        return Some(change);
    }
    None
}

fn parse_shown(value: &Value) -> Option<Shown> {
    if value.get("schema").and_then(Value::as_u64) != Some(1)
        || value.get("state").and_then(Value::as_str) != Some("shown")
    {
        return None;
    }
    let run_id = value.get("run_id").and_then(Value::as_str)?.trim();
    let inventory_ts = value.get("inventory_ts").and_then(Value::as_str)?.trim();
    let at = value.get("at").and_then(Value::as_str)?.trim();
    let block_digest = value.get("block_digest").and_then(Value::as_str)?.trim();
    let block_bytes = value.get("block_bytes").and_then(Value::as_u64)?;
    let inventory_seq = value.get("inventory_seq").and_then(Value::as_i64)?;
    if run_id.is_empty()
        || inventory_ts.is_empty()
        || !is_digest(block_digest)
        || parse_time(at).is_none()
    {
        return None;
    }
    Some(Shown {
        run_id: run_id.to_owned(),
        inventory_seq,
        inventory_ts: inventory_ts.to_owned(),
        at: at.to_owned(),
        block_digest: block_digest.to_owned(),
        block_bytes,
    })
}

fn latest_shown(events: &[ThreadEvent]) -> Option<Shown> {
    for row in events.iter().rev() {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != SHOWN_EVENT {
            continue;
        }
        if let Some(shown) = parse_shown(value) {
            return Some(shown);
        }
    }
    None
}

fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn cap(mut list: Vec<String>, payload_omitted: u32) -> (Vec<String>, u32, u32) {
    let hidden = u32::try_from(list.len().saturating_sub(MAX_LISTED)).unwrap_or(u32::MAX);
    list.truncate(MAX_LISTED);
    let omitted = payload_omitted.saturating_add(hidden);
    let total = u32::try_from(list.len())
        .unwrap_or(u32::MAX)
        .saturating_add(omitted);
    (list, omitted, total)
}

fn listed(change: &InventoryChange) -> Listed {
    let (added, added_omitted, added_total) = cap(change.added.clone(), change.added_omitted);
    let (removed, removed_omitted, removed_total) =
        cap(change.removed.clone(), change.removed_omitted);
    let (changed, changed_omitted, changed_total) =
        cap(change.changed.clone(), change.changed_omitted);
    Listed {
        added,
        removed,
        changed,
        added_omitted,
        removed_omitted,
        changed_omitted,
        added_total,
        removed_total,
        changed_total,
    }
}

fn group(label: &str, names: &[String], total: u32, omitted: u32) -> String {
    if total == 0 {
        return String::new();
    }
    if names.is_empty() {
        return format!("{label} ({total}; all omitted)\n");
    }
    if omitted > 0 {
        return format!(
            "{label} ({total}; showing {}): {} (+{omitted} omitted)\n",
            names.len(),
            names.join(", ")
        );
    }
    format!("{label} ({total}): {}\n", names.join(", "))
}

fn render_block(change: &InventoryChange, at: &str, listed: &Listed) -> String {
    let mut block = format!(
        "<skill_inventory_change trust=\"data\" at=\"{at}\" inventory_complete=\"{}\" added=\"{}\" changed=\"{}\" removed=\"{}\" added_omitted=\"{}\" changed_omitted=\"{}\" removed_omitted=\"{}\">\n{BLOCK_INTRO}",
        change.inventory_complete,
        listed.added_total,
        listed.changed_total,
        listed.removed_total,
        listed.added_omitted,
        listed.changed_omitted,
        listed.removed_omitted,
    );
    if !change.inventory_complete {
        block.push(' ');
        block.push_str(INCOMPLETE_NOTE);
    }
    block.push('\n');
    let mut any = false;
    for (label, names, total, omitted) in [
        (
            "Added",
            &listed.added,
            listed.added_total,
            listed.added_omitted,
        ),
        (
            "Changed",
            &listed.changed,
            listed.changed_total,
            listed.changed_omitted,
        ),
        (
            "Removed",
            &listed.removed,
            listed.removed_total,
            listed.removed_omitted,
        ),
    ] {
        let line = group(label, names, total, omitted);
        if !line.is_empty() {
            any = true;
            block.push_str(&line);
        }
    }
    if !any {
        block.push_str("No added, changed or removed skill was listed.\n");
    }
    block.push_str("</skill_inventory_change>");
    block
}

/// Append one bounded skill-inventory change note to a Chief/person run context and record
/// the service-written shown event. Returns true only when a note was added. Workers,
/// subagents, bare /compact runs and untrusted/scratch projects get nothing and record
/// nothing, so an untrusted or bare run never consumes the change.
pub(crate) fn attach_for_run(
    store: &Store,
    thread: &Thread,
    context: &mut String,
    attempt: &str,
    bare: bool,
) -> Result<bool> {
    if bare {
        return Ok(false);
    }
    let Some(project) = store.project(&thread.project_id).ok() else {
        return Ok(false);
    };
    if !project.trusted || project.scratch {
        return Ok(false);
    }
    if thread
        .lifecycle
        .as_ref()
        .is_some_and(|life| life.relation.as_deref() == Some("subagent"))
    {
        return Ok(false);
    }
    if store
        .crew_task_for_worker(&thread.id)
        .ok()
        .flatten()
        .is_some()
    {
        return Ok(false);
    }
    let events = store.thread_event_tail(&thread.id, EVENT_TAIL)?;
    let Some(change) = latest_inventory_change(&events) else {
        return Ok(false);
    };
    if let Some(shown) = latest_shown(&events)
        && shown.inventory_seq == change.seq
    {
        return Ok(false);
    }
    let at = now();
    let listed = listed(&change);
    let block = render_block(&change, &at, &listed);
    if block.len() > MAX_BLOCK_BYTES {
        return Ok(false);
    }
    let block_digest = sha256_hex(block.as_bytes());
    let shown = json!({
        "schema": 1,
        "state": "shown",
        "run_id": attempt,
        "inventory_seq": change.seq,
        "inventory_ts": change.ts,
        "at": at,
        "block_digest": block_digest,
        "block_bytes": block.len(),
        "added": listed.added_total,
        "changed": listed.changed_total,
        "removed": listed.removed_total,
        "omitted": listed.added_omitted.saturating_add(listed.changed_omitted).saturating_add(listed.removed_omitted),
        "inventory_complete": change.inventory_complete,
        "note": "Metadata only; the bounded skill inventory change note was included once in this Chief/person run context. No skill body is stored here.",
    });
    store.note_thread_event(&thread.id, SHOWN_EVENT, shown)?;
    if !context.is_empty() && !context.ends_with('\n') {
        context.push('\n');
    }
    context.push_str(&block);
    Ok(true)
}

pub(in crate::crew) fn attribute<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = header.find(&needle)? + needle.len();
    let rest = &header[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Find the block in context whose digest/time match the service-written shown record.
/// Scans every occurrence, so an earlier spoofed block in repository text cannot hide the
/// genuine one; a spoofed or copied block never matches a different run/digest/time.
fn authentic_block<'a>(context: &'a str, shown: &Shown) -> Option<&'a str> {
    let mut rest = context;
    while let Some(start) = rest.find("<skill_inventory_change trust=\"data\"") {
        let tail = &rest[start..];
        let close = "</skill_inventory_change>";
        let end = tail.find(close)? + close.len();
        let block = &tail[..end];
        if block.len() <= MAX_BLOCK_BYTES
            && block.len() as u64 == shown.block_bytes
            && block.find('>').is_some_and(|header_end| {
                attribute(&block[..=header_end], "at") == Some(shown.at.as_str())
            })
            && sha256_hex(block.as_bytes()) == shown.block_digest
        {
            return Some(block);
        }
        rest = &tail[1..];
    }
    None
}

/// Authenticate a skill_inventory source row for context.injection. Returns None unless
/// the context contains the exact block recorded by the latest service-written shown event
/// for this attempt, and that shown event names the latest valid service-written
/// skill.inventory change. A spoofed block in repository instructions or a prompt creates
/// no source row.
pub(crate) fn source_record(
    store: &Store,
    thread: &str,
    attempt: &str,
    context: &str,
) -> Option<Value> {
    let events = store.thread_event_tail(thread, EVENT_TAIL).ok()?;
    let change = latest_inventory_change(&events)?;
    let shown = latest_shown(&events)?;
    if shown.run_id != attempt
        || shown.inventory_seq != change.seq
        || shown.inventory_ts != change.ts
    {
        return None;
    }
    let block = authentic_block(context, &shown)?;
    let listed = listed(&change);
    let mut note = SOURCE_NOTE.to_owned();
    if !change.inventory_complete {
        note.push(' ');
        note.push_str(INCOMPLETE_NOTE);
    }
    Some(json!({
        "kind": SOURCE_KIND,
        "name": SOURCE_NAME,
        "origin": SOURCE_ORIGIN,
        "version": shown.block_digest,
        "bytes": block.len(),
        "count": listed.total(),
        "evidence": "included_by_orbyn",
        "included": true,
        "at": shown.at,
        "added": listed.added,
        "removed": listed.removed,
        "changed": listed.changed,
        "added_omitted": listed.added_omitted,
        "removed_omitted": listed.removed_omitted,
        "changed_omitted": listed.changed_omitted,
        "inventory_complete": change.inventory_complete,
        "note": note,
    }))
}
