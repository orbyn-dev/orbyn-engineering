//! Threads, queued messages, mentions, slash commands and message search.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use ts_rs::TS;

use crate::{ProfileApplication, Run, RunState, Worktree};

wire! {
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub engine: String,
    pub model: Option<String>,
    pub cwd: String,
    pub worktree: Option<Worktree>,
    pub skill_profile: Option<String>,
    pub active_run: Option<Run>,
    pub last_run_state: Option<RunState>,
    pub created_at: String,
    pub updated_at: String,
    /// Always present from the service; optional so older payloads still parse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lifecycle: Option<ThreadLifecycle>,
    /// Reasoning effort for this thread's turns; `None` is the engine's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    /// Choices beyond model and effort, by `ModelOption` id, such as `service_tier`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
    /// The goal the engine is working toward, as last reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub goal: Option<ThreadGoal>,
    /// This thread works in a scratch folder rather than a project.
    #[serde(default)]
    pub scratch: bool,
    /// The project was removed from Orbyn. The thread stays, archived, and cannot be
    /// unarchived until the folder is added back. Absent unless true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub project_removed: bool,
    /// The removed project's name, kept so the archive can still say where it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub removed_project_name: Option<String>,
    /// Set on a transcript-imported thread: `orbyn-transcript`. Absent on a thread made here or from an engine's history. The "Imported" pill reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source: Option<String>,
    /// When the thread was imported, from a transcript file or an engine's history. Absent on a thread made here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub imported_at: Option<String>,
    /// Last execution profile applied to this thread, if any and not cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_application: Option<ProfileApplication>,
    /// True when the latest run ended as a silent Chief handoff with active delegated work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_run_silent_handoff: Option<bool>,
}
}

wire! {
pub struct ThreadGoal {
    pub objective: String,
    /// `active`, `paused`, `blocked`, `usage_limited`, `budget_limited` or `complete`.
    pub status: String,
    pub tokens_used: Option<u64>,
    pub token_budget: Option<u64>,
    pub seconds_used: Option<u64>,
}
}

wire! {
pub struct ThreadLifecycle {
    pub pinned_at: Option<String>,
    pub archived_at: Option<String>,
    pub settled_at: Option<String>,
    pub snoozed_until: Option<String>,
    pub unread: bool,
    /// `None` follows the settings; `Some` is the thread's own choice.
    pub auto_settle: Option<bool>,
    /// Lower sorts first. Thread activity never changes it.
    pub position: f64,
    pub parent_thread_id: Option<String>,
    /// `fork`, `side` or `subagent` when `parent_thread_id` is set.
    pub relation: Option<String>,
    pub permission_mode: PermissionMode,
    /// Set when something ended a snooze before its time, until you dismiss it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub woke_at: Option<String>,
    /// The engine stopped on a usage or rate limit and nothing has run since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub limit: Option<ThreadLimit>,
    /// When you were last in this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub visited_at: Option<String>,
    /// A pull request is being watched for this thread.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub watching: bool,
}
}

wire! {
pub struct ThreadLimit {
    pub message: String,
    pub stopped_at: String,
    /// When the engine says the allowance returns; `None` if it did not say.
    pub resets_at: Option<String>,
    /// When a continuation is scheduled; `None` means it waits for you.
    pub resume_at: Option<String>,
}
}

wire_enum! {
pub enum PermissionMode {
    /// Asks before commands and edits.
    Supervised,
    /// Accepts edits inside the checkout.
    AutoEdits,
    /// Also accepts commands.
    Auto,
    /// Accepts everything policy does not refuse. Writes stay in the checkout.
    FullAccess,
    /// The one mode of an engine that never asks before acting (Cursor). It is not in `ALL`: an
    /// engine offers it only by naming it in its `permission_modes`.
    NoApprovals,
}
}

impl PermissionMode {
    /// Every mode, loosest last.
    pub const ALL: [PermissionMode; 4] = [
        PermissionMode::Supervised,
        PermissionMode::AutoEdits,
        PermissionMode::Auto,
        PermissionMode::FullAccess,
    ];

    /// Whether `self` accepts more than `other` without asking. No approvals accepts everything an
    /// engine can do, so it is the loosest.
    pub fn looser_than(self, other: PermissionMode) -> bool {
        let rank = |mode| {
            Self::ALL
                .iter()
                .position(|one| *one == mode)
                .unwrap_or(Self::ALL.len())
        };
        rank(self) > rank(other)
    }
}

wire! {
/// A thread's whole family. The one stored edge is `parent_thread_id`, which a
/// fork, a side chat and a subagent each set and `relation` names, so this is one
/// parent/child tree rather than a separate fork lineage.
pub struct ThreadFamily {
    /// The thread asked for, which may be the root or any member.
    pub thread_id: String,
    /// The topmost thread. Any member asks for the same family.
    pub root_thread_id: String,
    /// The root and everything below it, every parent before its children.
    /// Archived, settled and snoozed members stay: the family is the stored tree.
    pub threads: Vec<Thread>,
}
}

wire! {
pub struct QueuedMessage {
    pub id: String,
    pub thread_id: String,
    pub prompt: String,
    pub attachment_ids: Vec<String>,
    /// Held messages wait for a resume after a stop, failure or restart.
    pub held: bool,
    pub created_at: String,
    /// What this message sets on the thread when it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}

wire! {
pub struct EnqueueMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_harness: Option<crate::ExpectedHarness>,
    pub prompt: String,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    /// Set on the thread when this message starts, and it stays for later turns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}

wire! {
pub struct EditQueuedMessage {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_prompt: Option<String>,
}
}

wire! {
pub struct SteerRun {
    /// The client's own id for this steer. It is echoed in `SteerResult` and used
    /// for the logged message, so a timeline can find the message it sent. Absent
    /// lets the service make one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message_id: Option<String>,
    pub prompt: String,
    /// A running turn keeps its own model; these apply from the next turn on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}

wire! {
/// Where an attachment came from, when the page knows more than the upload did.
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttachmentSource {
    /// A Snap Shot the desktop shell captured (docs/snapshots.md).
    SnapShot {
        captured_at: String,
        app_name: String,
        window_title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        app_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        accessible_text: Option<String>,
    },
}
}

wire! {
pub struct Attachment {
    pub id: String,
    pub thread_id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub created_at: String,
    /// Absent for an ordinary upload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source: Option<AttachmentSource>,
}
}

wire! {
/// One engine item as the engine reported it, for the item inspector.
pub struct ThreadItemRecord {
    pub item_id: String,
    pub run_id: Option<String>,
    pub kind: String,
    pub raw: Value,
    pub exit_code: Option<i64>,
    pub updated_at: String,
}
}

wire! {
pub struct ThreadUsage {
    pub total_tokens: Option<u64>,
    pub context_window: Option<u64>,
    /// The engine's own report, which varies by engine.
    pub raw: Value,
}
}

wire! {
pub struct ForkThread {
    /// Fork after this run; absent forks the whole conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    /// A side chat: allowed while the parent runs, and kept out of the thread list.
    #[serde(default)]
    pub side: bool,
    /// Forks from just before `run_id` rather than just after it.
    #[serde(default)]
    pub before: bool,
}
}

wire! {
pub struct SwitchEngine {
    pub engine: String,
    /// Absent uses what was last chosen on that engine.
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}

mod messages;
#[cfg(test)]
mod tests;

pub use messages::*;
