//! Latest service-attested context-injection metadata and bounded cross-attempt history.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// One source recorded by a service-attested `context.injection` event. Metadata only: names,
/// origins, digests, byte counts, evidence and restore flags; never file bodies or prompt text.
pub struct SessionContextSource {
    /// `instruction` | `context` | `brief` | `skills` | `provider` (as recorded).
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub origin: Option<String>,
    /// `available` | `selected` | `included_by_orbyn` | `confirmed_by_provider` | `unknown`.
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub included: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub unchanged: Option<bool>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub required: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub note: Option<String>,
}
}

wire! {
/// One bounded metadata summary of an earlier context-injection record on this thread. Never
/// carries skill bodies, file bodies, prompt text or hidden context.
pub struct SessionContextAttempt {
    /// The injection record's attempt id (`attempt`, falling back to the event run id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_id: Option<String>,
    /// The injection event's time.
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    pub context_sent: bool,
    pub after_compaction: bool,
    /// Instruction discovery state (`complete`/`partial`/`unavailable`, as recorded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub instructions_state: Option<String>,
    pub instructions_complete: bool,
    /// Instruction files recorded as added on that attempt (count only; names are not copied).
    pub added_count: u32,
    /// Instruction files recorded as changed on that attempt (count only).
    pub changed_count: u32,
    /// Instruction files recorded as removed on that attempt (count only).
    pub removed_count: u32,
    /// Instruction paths omitted from that attempt's context (bounded, redacted names only).
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub omitted: Vec<String>,
    /// Names Orbyn re-sent after a compaction on that attempt (`worker_plan` when restored).
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub required_restored: Vec<String>,
    /// Number of parsed context sources on that attempt.
    pub source_count: u32,
    /// Digest/version of the attempt's brief source, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub brief_digest: Option<String>,
    /// Digest/version of the attempt's selected-skills inventory source, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub inventory_digest: Option<String>,
}
}

wire! {
/// The latest service-attested context-injection record for one thread or worker attempt, plus a
/// bounded history of that same thread's earlier attempts (oldest first; never merged across
/// threads or workers).
pub struct SessionContext {
    /// The injection event's time.
    pub at: String,
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    pub context_sent: bool,
    pub after_compaction: bool,
    /// Instruction discovery state (`complete`/`partial`/`unavailable`, as recorded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub instructions_state: Option<String>,
    pub instructions_complete: bool,
    /// Instruction paths omitted from this attempt's context (bounded, redacted names only).
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub omitted: Vec<String>,
    /// Names Orbyn re-sent after a compaction, when the record is a restore.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub required_restored: Vec<String>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionContextSource>>")]
    pub sources: Vec<SessionContextSource>,
    /// The newest five context-injection attempts for this thread, oldest first. When present the
    /// last entry is the current attempt and mirrors the fields above; never includes another
    /// thread's or worker's attempts.
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<SessionContextAttempt>>")]
    pub attempts: Vec<SessionContextAttempt>,
    /// True when the 5,000-event tail reaches the thread's first event; false means older events
    /// (and possibly earlier attempts) are outside the read window.
    pub history_complete: bool,
    /// Older valid context-injection records in the scanned tail not listed because of the
    /// five-attempt cap; a lower bound when `history_complete` is false.
    pub attempts_omitted: u32,
}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attempt_history_round_trips_metadata_only() {
        let context = SessionContext {
            at: "2026-12-17T09:00:00Z".into(),
            schema: 1,
            attempt_id: Some("run-2".into()),
            engine: Some("alpha".into()),
            context_sent: true,
            after_compaction: true,
            instructions_state: Some("complete".into()),
            instructions_complete: true,
            omitted: vec!["docs/skip.md".into()],
            required_restored: vec!["instructions".into(), "worker_plan".into()],
            sources: vec![SessionContextSource {
                kind: "brief".into(),
                name: "attempt_brief".into(),
                origin: Some("person".into()),
                evidence: "included_by_orbyn".into(),
                version: Some("brief-digest".into()),
                bytes: Some(12),
                count: None,
                included: None,
                unchanged: None,
                required: Vec::new(),
                note: None,
            }],
            attempts: vec![
                SessionContextAttempt {
                    attempt_id: Some("run-1".into()),
                    at: "2026-12-17T08:00:00Z".into(),
                    engine: Some("alpha".into()),
                    context_sent: true,
                    after_compaction: false,
                    instructions_state: Some("complete".into()),
                    instructions_complete: true,
                    added_count: 1,
                    changed_count: 2,
                    removed_count: 0,
                    omitted: Vec::new(),
                    required_restored: vec!["instructions".into()],
                    source_count: 2,
                    brief_digest: Some("brief-1".into()),
                    inventory_digest: Some("inv-1".into()),
                },
                SessionContextAttempt {
                    attempt_id: Some("run-2".into()),
                    at: "2026-12-17T09:00:00Z".into(),
                    engine: Some("alpha".into()),
                    context_sent: true,
                    after_compaction: true,
                    instructions_state: Some("complete".into()),
                    instructions_complete: true,
                    added_count: 0,
                    changed_count: 0,
                    removed_count: 1,
                    omitted: vec!["docs/skip.md".into()],
                    required_restored: vec!["instructions".into(), "worker_plan".into()],
                    source_count: 1,
                    brief_digest: Some("brief-digest".into()),
                    inventory_digest: None,
                },
            ],
            history_complete: true,
            attempts_omitted: 0,
        };
        let value = serde_json::to_value(&context).unwrap();
        assert_eq!(value["attempts"][0]["attempt_id"], "run-1");
        assert_eq!(value["attempts"][1]["at"], "2026-12-17T09:00:00Z");
        assert_eq!(value["attempts"][1]["required_restored"][1], "worker_plan");
        assert_eq!(value["history_complete"], true);
        assert_eq!(value["attempts_omitted"], 0);
        assert_eq!(value["attempts"][0]["source_count"], 2);
        assert_eq!(value["attempts"][0]["added_count"], 1);
        assert_eq!(value["attempts"][1]["removed_count"], 1);
        let text = value.to_string();
        assert!(!text.contains("body"));
        assert!(!text.contains("description"));
        let back: SessionContext = serde_json::from_value(value).unwrap();
        assert_eq!(back.attempts.len(), 2);
        assert_eq!(back.attempts[1].attempt_id.as_deref(), Some("run-2"));
        assert!(back.history_complete);
    }

    #[test]
    fn older_records_without_history_default_to_empty_incomplete_history() {
        let value = json!({
            "at": "2026-12-17T08:00:00Z",
            "schema": 1,
            "context_sent": true,
            "after_compaction": false,
            "instructions_complete": false,
            "history_complete": false,
            "attempts_omitted": 3,
        });
        let context: SessionContext = serde_json::from_value(value).unwrap();
        assert!(context.attempts.is_empty());
        assert!(!context.history_complete);
        assert_eq!(context.attempts_omitted, 3);
        assert!(context.sources.is_empty());
        assert!(context.omitted.is_empty());
    }
}
