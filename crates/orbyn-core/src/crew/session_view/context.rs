//! Context-source rows from W4's service-attested `context.injection` events.
//!
//! The event records metadata only: relative names, origins, digests, byte counts and evidence
//! levels. This read keeps only that metadata, capped and redacted; it never reads a file body,
//! prompt text, hidden context or credentials.

use orbyn_contracts::{AgUiEvent, SessionContext, SessionContextSource, ThreadEvent};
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

/// The newest well-formed `context.injection` record in `events`, if any. A malformed record is
/// ignored rather than partially reported, and older records are never merged in.
pub(super) fn latest_context(events: &[ThreadEvent]) -> Option<SessionContext> {
    let row = events
        .iter()
        .rev()
        .find(|row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == EVENT))?;
    let AgUiEvent::Custom { value, .. } = &row.event else {
        return None;
    };
    let sources = value.get("sources").and_then(Value::as_array)?;
    let instructions = value.get("instructions");
    let restore = value.get("restore");
    Some(SessionContext {
        at: row.ts.clone(),
        schema: value.get("schema").and_then(Value::as_u64).unwrap_or(1) as u32,
        attempt_id: text(value, "attempt").or_else(|| row.run_id.clone()),
        engine: text(value, "engine"),
        context_sent: value
            .get("context_sent")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        after_compaction: value
            .get("after_compaction")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        instructions_state: instructions.and_then(|item| text(item, "state")),
        instructions_complete: instructions
            .and_then(|item| item.get("complete"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        omitted: instructions
            .map(|item| names(item, "omitted"))
            .unwrap_or_default(),
        required_restored: restore
            .map(|item| names(item, "required_restored"))
            .unwrap_or_default(),
        sources: sources
            .iter()
            .filter_map(source)
            .take(MAX_SOURCES)
            .collect(),
    })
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
}
