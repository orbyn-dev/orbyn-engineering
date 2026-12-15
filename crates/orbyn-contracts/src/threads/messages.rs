//! Thread mentions, slash commands, updates, message search, batch actions, and creation.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

use super::{PermissionMode, Thread};
use crate::{AutoSettleChoice, RunState};

wire! {
pub struct Mentions {
    pub skills: Vec<String>,
    /// Paths relative to the checkout, best match first.
    pub files: Vec<String>,
    /// Other threads in this project.
    #[serde(default)]
    pub threads: Vec<ThreadMention>,
}
}

wire! {
pub struct ThreadMention {
    pub id: String,
    pub title: String,
}
}

wire! {
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    /// `orbyn` commands the service or client handles, `engine` commands sent to
    /// the engine as typed, `agent` for a subagent reached by mentioning it, or
    /// `skill`.
    #[serde(default)]
    pub source: String,
}
}

wire! {
/// `PATCH /api/threads/:id`. Absent fields are left alone.
#[derive(Default)]
pub struct UpdateThread {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub archived: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub settled: Option<bool>,
    /// RFC 3339 time in the future.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub snoozed_until: Option<String>,
    /// True ends a snooze early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wake: Option<bool>,
    /// True records that you are reading the thread now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub visited: Option<bool>,
    /// True clears the note that a snooze ended early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dismiss_woke: Option<bool>,
    /// True schedules a continuation for the limit's reset; false cancels it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resume_at_reset: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unread: Option<bool>,
    /// `null` clears the thread's own choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub auto_settle: Option<AutoSettleChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub permission_mode: Option<PermissionMode>,
    /// An empty string goes back to the engine's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    /// An empty string goes back to the engine's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    /// Merged by key; an empty value goes back to the engine's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub options: Option<BTreeMap<String, String>>,
}
}

wire! {
pub struct ReorderThreads {
    /// Thread ids in their new order. Ids left out keep their position.
    pub ids: Vec<String>,
}
}

wire! {
/// A message that holds every word. `seq` is its place in the thread's log, and
/// `message_id` the message clients draw, so a client can open right at it.
pub struct MessageHit {
    pub thread_id: String,
    pub thread_title: String,
    pub project_id: String,
    pub message_id: String,
    pub seq: i64,
    pub role: String,
    pub ts: String,
    /// The text around the first word found.
    pub snippet: String,
}
}

wire! {
pub struct ThreadMessage {
    pub message_id: String,
    pub seq: i64,
    pub role: String,
    pub ts: String,
    pub text: String,
}
}

wire! {
pub struct MessageSearch {
    pub hits: Vec<MessageHit>,
    /// The words to highlight, lower-cased.
    pub words: Vec<String>,
    /// No word was long enough to search for, so nothing was searched.
    pub too_short: bool,
    /// More matched, or too many messages to read them all. Narrow the search.
    pub truncated: bool,
}
}

wire! {
/// One frame of `GET /api/search/messages/events`: the same matches, in the same
/// newest-first order, as `GET /api/search/messages`, sent while the read runs.
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageSearchEvent {
    /// One match.
    Hit { hit: MessageHit },
    /// The read finished and these are all its matches. Carries what the whole read
    /// says about it.
    Done {
        /// The words to highlight, lower-cased.
        words: Vec<String>,
        /// No word was long enough to search for, so nothing was searched.
        too_short: bool,
        /// More matched, or too many messages to read them all. Narrow the search.
        truncated: bool,
    },
    /// The read failed after the frames above, so the matches are incomplete. The
    /// stream ends; `code` is the same stable code the whole read would answer with.
    Failed { code: String, message: String },
}
}

wire! {
/// `run_id` is what was stopped, and empty when nothing was running.
pub struct ForcedStop {
    pub run_id: Option<String>,
    pub state: Option<RunState>,
}
}

wire! {
pub struct BatchThread {
    pub thread: CreateThread,
    pub prompt: String,
}
}

wire! {
pub struct BatchThreads {
    pub threads: Vec<BatchThread>,
}
}

wire! {
pub struct BatchThreadResult {
    pub thread: Option<Thread>,
    pub error: Option<String>,
}
}

wire! {
/// Moves a thread with no runs yet. No `project_id` gives it a scratch folder.
pub struct MoveThread {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<String>,
}
}

wire! {
pub struct CreateThread {
    /// Absent starts the thread in its own scratch folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<String>,
    pub engine: String,
    pub model: Option<String>,
    pub title: Option<String>,
    /// Purpose slug for an isolated worktree; `None` works in the project root.
    pub worktree: Option<String>,
    /// A seed for the new worktree's branch name only, such as a first message's title
    /// seed. It never becomes the thread title; `None` names the branch from the purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub branch_name_seed: Option<String>,
    pub skill_profile: Option<String>,
    /// Where a new worktree starts; absent follows the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_branch: Option<String>,
    /// Absent effort and options follow what was last chosen for this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}
