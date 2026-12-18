//! Context-source rows from W4's service-attested `context.injection` events.
//!
//! The event records metadata only: relative names, origins, digests, byte counts and evidence
//! levels. This read keeps only that metadata, capped and redacted; it never reads a file body,
//! prompt text, hidden context or credentials.

use orbyn_contracts::{
    AgUiEvent, SessionContext, SessionContextAttempt, SessionContextSource, ThreadEvent,
};
use serde_json::Value;

use crate::crew::guard::redact;

/// The event name W4's context-sources module appends for each attempt.
pub(super) const EVENT: &str = "context.injection";
/// Most source rows kept from one record; the rest are dropped rather than summarised.
const MAX_SOURCES: usize = 60;
/// Most characters kept for one name, note or list entry.
const MAX_CHARS: usize = 240;
/// Most listed names kept for one list field.
const MAX_NAMES: usize = 50;

fn clipped(value: &str) -> Option<String> {
    let text: String = redact(value).chars().take(MAX_CHARS).collect();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).and_then(clipped)
}

fn names(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(clipped)
                .take(MAX_NAMES)
                .collect()
        })
        .unwrap_or_default()
}

fn source(value: &Value) -> Option<SessionContextSource> {
    let kind = text(value, "kind")?;
    let name = text(value, "name")?;
    Some(SessionContextSource {
        kind,
        name,
        origin: text(value, "origin"),
        evidence: text(value, "evidence").unwrap_or_else(|| "unknown".into()),
        version: text(value, "version"),
        bytes: value.get("bytes").and_then(Value::as_u64),
        count: value.get("count").and_then(Value::as_u64),
        included: value.get("included").and_then(Value::as_bool),
        unchanged: value.get("unchanged").and_then(Value::as_bool),
        required: names(value, "required"),
        note: text(value, "note"),
    })
}

/// Most earlier context-injection attempts kept in `SessionContext.attempts`.
const MAX_ATTEMPTS: usize = 5;

fn count(value: &Value, key: &str) -> u32 {
    value
        .get(key)
        .and_then(Value::as_array)
        .and_then(|items| u32::try_from(items.len()).ok())
        .unwrap_or(0)
}

fn digest_of(sources: &[SessionContextSource], kind: &str) -> Option<String> {
    sources
        .iter()
        .find(|source| source.kind == kind)
        .and_then(|source| source.version.clone())
}

/// Parse one `context.injection` event into the latest record plus its bounded attempt summary.
/// Malformed records (missing/invalid sources, non-array instructions, wrong field types) return
/// `None`; nothing is partially reported.
fn parse_record(row: &ThreadEvent) -> Option<(SessionContext, SessionContextAttempt)> {
    let AgUiEvent::Custom { value, .. } = &row.event else {
        return None;
    };
    let sources_value = value.get("sources").and_then(Value::as_array)?;
    let instructions = value.get("instructions");
    let restore = value.get("restore");
    let sources: Vec<SessionContextSource> = sources_value
        .iter()
        .filter_map(source)
        .take(MAX_SOURCES)
        .collect();
    let attempt_id = text(value, "attempt").or_else(|| row.run_id.clone());
    let engine = text(value, "engine");
    let context_sent = value
        .get("context_sent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let after_compaction = value
        .get("after_compaction")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let instructions_state = instructions.and_then(|item| text(item, "state"));
    let instructions_complete = instructions
        .and_then(|item| item.get("complete"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let omitted = instructions
        .map(|item| names(item, "omitted"))
        .unwrap_or_default();
    let required_restored = restore
        .map(|item| names(item, "required_restored"))
        .unwrap_or_default();
    let (added_count, changed_count, removed_count) = match instructions {
        Some(item) => (
            count(item, "added"),
            count(item, "changed"),
            count(item, "removed"),
        ),
        None => (0, 0, 0),
    };
    let attempt = SessionContextAttempt {
        attempt_id: attempt_id.clone(),
        at: row.ts.clone(),
        engine: engine.clone(),
        context_sent,
        after_compaction,
        instructions_state: instructions_state.clone(),
        instructions_complete,
        added_count,
        changed_count,
        removed_count,
        omitted: omitted.clone(),
        required_restored: required_restored.clone(),
        source_count: u32::try_from(sources.len()).unwrap_or(u32::MAX),
        brief_digest: digest_of(&sources, "brief"),
        inventory_digest: digest_of(&sources, "skills"),
    };
    let context = SessionContext {
        at: row.ts.clone(),
        schema: value.get("schema").and_then(Value::as_u64).unwrap_or(1) as u32,
        attempt_id,
        engine,
        context_sent,
        after_compaction,
        instructions_state,
        instructions_complete,
        omitted,
        required_restored,
        sources,
        attempts: Vec::new(),
        history_complete: false,
        attempts_omitted: 0,
    };
    Some((context, attempt))
}

/// The newest well-formed `context.injection` record in `events`, if any, plus the thread's own
/// newest five earlier attempts (oldest first; never merged across threads or workers). A malformed
/// latest record makes the context unavailable rather than partially reported; malformed earlier
/// records are skipped in the history. `history_complete` is true only when the event tail reaches
/// the thread's first event.
pub(super) fn latest_context(events: &[ThreadEvent]) -> Option<SessionContext> {
    let latest = events
        .iter()
        .rev()
        .find(|row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == EVENT))?;
    let (mut context, _) = parse_record(latest)?;
    let mut attempts_newest_first = Vec::new();
    let mut attempts_omitted = 0u32;
    for row in events.iter().rev() {
        if !matches!(&row.event, AgUiEvent::Custom { name, .. } if name == EVENT) {
            continue;
        }
        let Some((_, attempt)) = parse_record(row) else {
            continue;
        };
        if attempts_newest_first.len() < MAX_ATTEMPTS {
            attempts_newest_first.push(attempt);
        } else {
            attempts_omitted = attempts_omitted.saturating_add(1);
        }
    }
    attempts_newest_first.reverse();
    context.attempts = attempts_newest_first;
    context.attempts_omitted = attempts_omitted;
    context.history_complete = events.first().is_none_or(|row| row.seq <= 1);
    Some(context)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seq: i64, ts: &str, value: Value) -> ThreadEvent {
        ThreadEvent {
            seq,
            thread_id: "worker".into(),
            run_id: Some("run-1".into()),
            ts: ts.into(),
            event: AgUiEvent::Custom {
                name: EVENT.into(),
                value,
            },
        }
    }

    fn record(engine: &str) -> Value {
        serde_json::json!({
            "schema": 1,
            "worker": "worker",
            "attempt": "run-1",
            "task": "task-1",
            "engine": engine,
            "sources": [
                { "kind": "instruction", "name": "AGENTS.md", "origin": "repo", "version": "abc", "bytes": 42, "evidence": "included_by_orbyn" },
                { "kind": "context", "name": "orbyn_context", "origin": "orbyn", "version": "def", "bytes": 100, "evidence": "included_by_orbyn", "included": true },
                { "kind": "brief", "name": "attempt_brief", "origin": "person", "version": "ghi", "bytes": 10, "evidence": "included_by_orbyn" },
                { "kind": "skills", "name": "selected_skills", "origin": "skills_inventory", "version": "jkl", "count": 2, "evidence": "selected", "required": ["orbyn-workflow"] },
                { "kind": "provider", "name": "provider_context", "origin": "alpha", "evidence": "unknown", "note": "The provider owns its prompt." }
            ],
            "instructions": { "state": "complete", "complete": true, "omitted": ["docs/skip.md"] },
            "context_sent": true,
            "after_compaction": true,
            "restore": { "required_restored": ["instructions", "brief"] }
        })
    }

    #[test]
    fn latest_well_formed_injection_is_read_as_metadata_only() {
        let events = [
            at(1, "2026-12-16T10:00:00Z", record("old-engine")),
            at(2, "2026-12-16T10:05:00Z", record("alpha")),
        ];
        let context = latest_context(&events).expect("a context record");
        assert_eq!(context.at, "2026-12-16T10:05:00Z");
        assert_eq!(context.engine.as_deref(), Some("alpha"));
        assert_eq!(context.attempt_id.as_deref(), Some("run-1"));
        assert!(context.context_sent && context.after_compaction);
        assert_eq!(context.instructions_state.as_deref(), Some("complete"));
        assert!(context.instructions_complete);
        assert_eq!(context.omitted, vec!["docs/skip.md".to_owned()]);
        assert_eq!(
            context.required_restored,
            vec!["instructions".to_owned(), "brief".to_owned()]
        );
        assert_eq!(context.sources.len(), 5);
        assert_eq!(context.sources[0].kind, "instruction");
        assert_eq!(context.sources[0].origin.as_deref(), Some("repo"));
        assert_eq!(context.sources[0].bytes, Some(42));
        assert_eq!(context.sources[0].evidence, "included_by_orbyn");
        assert_eq!(context.sources[2].name, "attempt_brief");
        assert_eq!(context.sources[3].count, Some(2));
        assert_eq!(
            context.sources[3].required,
            vec!["orbyn-workflow".to_owned()]
        );
        assert_eq!(context.sources[4].evidence, "unknown");
    }

    #[test]
    fn malformed_or_missing_records_are_unavailable_not_invented() {
        assert!(latest_context(&[]).is_none());
        // A record without a sources array is ignored; an older valid one is not merged.
        let events = [
            at(1, "2026-12-16T10:00:00Z", record("alpha")),
            at(
                2,
                "2026-12-16T10:05:00Z",
                serde_json::json!({ "schema": 1 }),
            ),
        ];
        assert!(latest_context(&events).is_none());
        // A source without kind or name is dropped; the rest stay.
        let mut value = record("alpha");
        value["sources"] = serde_json::json!([
            { "kind": "instruction", "name": "AGENTS.md", "evidence": "available" },
            { "kind": "instruction", "name": "" },
            { "name": "nameless" },
        ]);
        let context = latest_context(&[at(1, "2026-12-16T10:00:00Z", value)]).unwrap();
        assert_eq!(context.sources.len(), 1);
        assert_eq!(context.sources[0].name, "AGENTS.md");
        assert_eq!(context.sources[0].evidence, "available");
    }

    #[test]
    fn long_names_notes_and_lists_are_capped_and_redacted() {
        let long = "x".repeat(600);
        let value = serde_json::json!({
            "schema": 1,
            "engine": "alpha",
            "sources": [{ "kind": "instruction", "name": long, "evidence": "available", "origin": format!("repo {long}"), "note": long }],
            "instructions": { "state": "complete", "complete": true, "omitted": [] },
            "context_sent": false,
        });
        let context = latest_context(&[at(1, "2026-12-16T10:00:00Z", value)]).unwrap();
        let source = &context.sources[0];
        assert!(source.name.chars().count() <= MAX_CHARS);
        assert!(
            source
                .note
                .as_deref()
                .is_some_and(|note| note.chars().count() <= MAX_CHARS)
        );
        assert!(
            source
                .origin
                .as_deref()
                .is_some_and(|origin| origin.chars().count() <= MAX_CHARS)
        );
    }
    fn attempt_record(index: usize) -> Value {
        let added: Vec<String> = (0..index).map(|n| format!("added-{n}")).collect();
        let changed = vec!["changed-0".to_owned()];
        let removed = vec!["removed-0".to_owned()];
        serde_json::json!({
            "schema": 1,
            "attempt": format!("run-{index}"),
            "engine": format!("alpha-{index}"),
            "sources": [
                { "kind": "instruction", "name": "AGENTS.md", "origin": "repo", "version": "agents", "bytes": 10, "evidence": "included_by_orbyn" },
                { "kind": "brief", "name": "attempt_brief", "origin": "person", "version": format!("brief-{index}"), "bytes": 10, "evidence": "included_by_orbyn" },
                { "kind": "skills", "name": "selected_skills", "origin": "skills_inventory", "version": format!("inv-{index}"), "count": 2, "evidence": "selected" }
            ],
            "instructions": {
                "state": "complete",
                "complete": true,
                "added": added,
                "changed": changed,
                "removed": removed,
                "omitted": ["docs/skip.md"]
            },
            "context_sent": true,
            "after_compaction": index.is_multiple_of(2),
            "restore": { "required_restored": ["instructions", "worker_plan"] }
        })
    }

    #[test]
    fn newest_five_attempts_are_summarized_oldest_first_with_counts_and_digests() {
        let events: Vec<ThreadEvent> = (0..7)
            .map(|index| {
                at(
                    index as i64 + 1,
                    &format!("2026-12-16T10:0{index}:00Z"),
                    attempt_record(index),
                )
            })
            .collect();
        let context = latest_context(&events).expect("the latest attempt");
        assert_eq!(context.attempt_id.as_deref(), Some("run-6"));
        assert_eq!(context.engine.as_deref(), Some("alpha-6"));
        assert!(context.after_compaction);
        assert!(
            context.history_complete,
            "the tail starts at the first event"
        );
        assert_eq!(
            context.attempts_omitted, 2,
            "two older valid attempts are not listed"
        );
        let ids: Vec<&str> = context
            .attempts
            .iter()
            .map(|attempt| attempt.attempt_id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, vec!["run-2", "run-3", "run-4", "run-5", "run-6"]);
        let oldest = &context.attempts[0];
        assert_eq!(oldest.at, "2026-12-16T10:02:00Z");
        assert_eq!(oldest.engine.as_deref(), Some("alpha-2"));
        assert_eq!(oldest.added_count, 2);
        assert_eq!(oldest.changed_count, 1);
        assert_eq!(oldest.removed_count, 1);
        assert_eq!(oldest.source_count, 3);
        assert_eq!(oldest.brief_digest.as_deref(), Some("brief-2"));
        assert_eq!(oldest.inventory_digest.as_deref(), Some("inv-2"));
        assert_eq!(oldest.omitted, vec!["docs/skip.md".to_owned()]);
        assert_eq!(
            oldest.required_restored,
            vec!["instructions".to_owned(), "worker_plan".to_owned()]
        );
        assert!(
            oldest.after_compaction,
            "index 2 records the after-compaction flag"
        );
        assert!(oldest.context_sent);
        let newest = context.attempts.last().unwrap();
        assert_eq!(newest.attempt_id.as_deref(), Some("run-6"));
        assert_eq!(
            newest.brief_digest,
            context
                .sources
                .iter()
                .find(|s| s.kind == "brief")
                .and_then(|s| s.version.clone())
        );
    }

    #[test]
    fn truncated_tail_is_marked_incomplete_and_malformed_older_records_are_skipped() {
        // A synthetic tail that starts at seq 100: events before it are outside the read window.
        let events = [
            at(100, "2026-12-16T10:00:00Z", attempt_record(0)),
            at(
                101,
                "2026-12-16T10:01:00Z",
                serde_json::json!({ "schema": 1 }),
            ),
            at(102, "2026-12-16T10:02:00Z", attempt_record(2)),
        ];
        let context = latest_context(&events).expect("the latest valid attempt");
        assert!(
            !context.history_complete,
            "the tail did not reach the first event"
        );
        assert_eq!(context.attempts_omitted, 0);
        let ids: Vec<&str> = context
            .attempts
            .iter()
            .map(|attempt| attempt.attempt_id.as_deref().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec!["run-0", "run-2"],
            "the malformed middle record is skipped"
        );
        // A malformed latest record still makes the whole context unavailable (existing rule).
        let events = [
            at(1, "2026-12-16T10:00:00Z", attempt_record(0)),
            at(
                2,
                "2026-12-16T10:01:00Z",
                serde_json::json!({ "schema": 1 }),
            ),
        ];
        assert!(latest_context(&events).is_none());
    }
}
