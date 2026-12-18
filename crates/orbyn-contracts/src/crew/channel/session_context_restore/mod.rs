//! K9-a person-selected recorded-context restoration: candidates, selection state and requests.
//! Metadata only: ids, kinds, refs, digests, byte counts, redacted previews and reasons; never
//! recorded text, tool output bodies, reasoning, raw payloads or attachment bytes.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// One restored recorded item in a selection or its audit/read state (metadata only).
pub struct SessionRestoreItem {
    /// The stable candidate id the person selected.
    pub id: String,
    /// `assistant_text` | `user_text` | `tool_result` | `decision` | `approval` | `verification` |
    /// `compaction_summary` | `plan_snapshot` | `instruction`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub label: Option<String>,
    /// `thread_message` | `event` | `decision` | `approval` | `verification` | `plan` | `instruction`.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub source_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub bytes: Option<u64>,
}
}

wire! {
/// The latest person-selected context-restore state for one worker compaction episode.
pub struct SessionContextRestore {
    /// `requested` | `applied` | `cancelled` | `unavailable` | `superseded`.
    pub state: String,
    /// `compaction:<event seq>`.
    pub episode: String,
    pub selection_id: String,
    /// `person` in the MVP.
    pub actor: String,
    pub requested_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub applied_at: Option<String>,
    pub item_count: u32,
    /// Planned bytes when requested; applied selected-block (+ plan block) bytes when applied.
    pub bytes: u64,
    pub items: Vec<SessionRestoreItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    /// Why a selection is unavailable/cancelled/superseded (never content).
    pub reason: Option<String>,
    /// Honest reading note; the provider may or may not have retained or used the restored data.
    pub note: String,
}
}

wire! {
/// One selectable recorded item (or a listed non-selectable over-cap/plan item) for a worker
/// completed compaction episode. `preview` is redacted and bounded; the full text is never in a
/// list response.
pub struct SessionRestoreCandidate {
    /// Stable id: `<kind>:<ref>` (for example `assistant_text:message:<id>`).
    pub id: String,
    pub kind: String,
    pub source: String,
    /// Recorded reference: `message:<id>`, `tool:<id>`, `decision:<id>`, `approval:<id>`,
    /// `evidence:<id>`, `compaction:<seq>` or a checkout-relative instruction path.
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    /// Redacted preview, at most 160 characters; never the full recorded text.
    pub preview: Option<String>,
    /// Exact recorded UTF-8 byte length (before escaping).
    pub bytes: u64,
    /// SHA-256 hex of the exact recorded text (re-verified at apply).
    pub source_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub role: Option<String>,
    pub selectable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    /// `too_large` | `already_restored`; null when selectable.
    pub reason: Option<String>,
}
}

wire! {
/// Bounded candidates for one worker and its latest (or named) completed compaction episode.
pub struct ContextRestoreCandidates {
    pub worker_thread_id: String,
    /// `compaction:<event seq>`.
    pub episode: String,
    /// Up to 40 listed candidates, newest-first within each recorded group.
    pub candidates: Vec<SessionRestoreCandidate>,
    /// Listed candidates collected before the 40 cap.
    pub total: u32,
    /// True when more than 40 listed candidates existed.
    pub truncated: bool,
    /// Secret-bearing recorded items omitted from the list (count only; never ids or content).
    pub secret_omitted: u32,
}
}

wire! {
/// One selected candidate: the server re-verifies id + exact source digest at apply.
pub struct SelectContextRestoreItem {
    pub id: String,
    pub source_digest: String,
}
}

wire! {
/// Person selection for one worker compaction episode; never starts or queues a run.
pub struct SelectContextRestoreRequest {
    pub worker_thread_id: String,
    /// `compaction:<event seq>`; must be that worker latest completed compaction.
    pub episode: String,
    /// Client-chosen idempotency key (1..=120 printable characters).
    pub selection_id: String,
    pub items: Vec<SelectContextRestoreItem>,
}
}

wire! {
/// Cancels one pending selection by its idempotency id before it is applied.
pub struct CancelContextRestoreRequest {
    pub worker_thread_id: String,
    pub episode: String,
    pub selection_id: String,
}
}
