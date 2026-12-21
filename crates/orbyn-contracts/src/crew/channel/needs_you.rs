//! The Crew "needs you" inbox over HTTP (Crew Preview): one list of everything, across every crew, that waits for the person.
//! An item names only ids, a kind, a time and at most one redacted line: it carries no task content, no answer key, no check
//! and no path; only a `task_needs_person` item carries its lead thread's id. The read is built from what Crew already keeps
//! (its records and the open holds), so it holds no state of its own; a dismissal is the person's local choice and changes
//! nothing behind it. Times are RFC 3339.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Why an item is in the inbox: the first matching rule for a task, or the wait of a held command, a merge (before or
/// after it lands), a background run or a watch.
pub enum NeedsYouKind {
    TaskNeedsPerson,
    CouldNotStart,
    ManualCheck,
    /// A merge that reached the branch and waits for the person's review decision.
    MergeWaiting,
    /// A merge the queue holds for the person before it lands: the person releases it, or turns the task down.
    MergeGateWaiting,
    /// A command Autopilot held for the person: approve it once, deny it or dismiss it.
    CommandApproval,
    BackgroundReview,
    /// A watch's command turned failing and asked for the person (or its template could not start).
    WatchFailing,
    /// Three checks in a row of a watch could not run. A check that runs again resolves it.
    WatchCouldNotRun,
    TripwireStop,
    WorkerStoppedTwice,
    /// The task's last cancel attempt could not stop its worker; the task keeps its state and the stop is tried again.
    CouldNotStop,
    /// A watched feature has an open bounded repair proposal waiting for the person.
    RepairProposal,
}
}

wire! {
/// One thing that waits for the person. `id` is the task's id, a background run's id, a watch crew's id or a held
/// command's id; `since` is when it began to wait. `name` is the item's human title (see its field); `engine`, `model` and
/// `task_kind` are set only for a `could_not_stop` item.
pub struct NeedsYouItem {
    /// The task's id, a background run's id, a watch crew's id, or a held command's id.
    pub id: String,
    pub kind: NeedsYouKind,
    /// The project the item belongs to, when its task or run still names one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub project_id: Option<String>,
    /// The crew the item belongs to: a task's crew, a merge's or held command's crew, a background crew, or a watch crew.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub crew_id: Option<String>,
    /// When the item began to wait, as RFC 3339.
    pub since: String,
    /// The person may dismiss it on this device; the others are settled by answering them.
    pub dismissible: bool,
    /// One redacted line, at most 160 characters, never task content: a task's own latest scrubbed `needs_person` reason when
    /// it has one (the question, the refusal that kept it from starting, a manual check), and the core's fixed words for a
    /// kind whose task has none (a merge that waits, a background run's review, a stop).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// The item's human title: the task's brief outcome, one scrubbed line of at most 160 characters, for every kind that has a
    /// task (a merge's too, since the merge record keeps no pull request title). Absent for a watch or a background run, and
    /// for a task with no brief; never an id. A window words an item without one itself and never draws `id` as a title.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub name: Option<String>,
    /// The engine routed to build the task, for a `could_not_stop` item whose task is routed.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine: Option<String>,
    /// The routed model, set with `engine`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// The brief's kind as its wire name, set only for a `could_not_stop` item.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub task_kind: Option<String>,
    /// The question a `task_needs_person` item waits on (a task's own sentence, or a crew worker's open question: its first
    /// question, with "(and N more)" when it asked several), redacted and on one line, at most 600 characters. Absent when the
    /// secret scan hides it (`question_hidden`) and for every other kind.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub question: Option<String>,
    /// True when the secret scan refused to show this item's question: a built-in secret format, one of the person's own
    /// patterns or a crew's answer key was in it. `question` is then absent and `reason` falls back to the kind's fixed words,
    /// so no part of the text is shown.
    #[serde(default)]
    pub question_hidden: bool,
    /// True for a `task_needs_person` item that is not a question: the checks ran and none of them could decide the task, so
    /// a person decides. `reason` carries the core's sentence for it. Absent for every other item and from an older service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub checks_undecided: Option<bool>,
    /// The thread a `task_needs_person` item's question is asked in, so a window can open it: the lead thread that leads the
    /// task (crew_runs.lead_thread_id) for a task that waits on a person, and the worker's own thread
    /// (crew_runs.worker_thread_id) for a crew worker's open `AskUserQuestion`, where its card is answered. Absent for every
    /// other kind and when the task has no such thread.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub thread_id: Option<String>,
    /// The `crew_messages.id` of an open `crew_ask` question waiting on the lead/person (`task_needs_person`), so a window can
    /// answer it directly from the Inbox. Absent for `AskUserQuestion`, `checks_undecided` and every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub question_id: Option<String>,
    /// The asking worker's scrubbed role or member label, set for an open `crew_ask` question. Never an internal task or thread id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_role: Option<String>,
    /// Structured refusal code (for example `disk_low`) when a `could_not_start` item carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub code: Option<String>,
    /// Free bytes measured on the refused volume when `code` is `disk_low`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number | null")]
    pub free_bytes: Option<u64>,
    /// Configured free-space floor in GB when `code` is `disk_low`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number | null")]
    pub floor_gb: Option<u64>,
    /// Deterministic version token for this wait (`since` + authoritative source identity), used for stale-write checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub version: Option<String>,
}
}

wire! {
/// Everything that waits for the person, newest first, at most 200 items.
pub struct NeedsYouList {
    pub items: Vec<NeedsYouItem>,
    /// How many items there are (the length of `items`).
    pub count: u32,
}
}

wire! {
/// A person's dismissal of one item on this device.
pub struct NeedsYouDismissBody {
    pub kind: NeedsYouKind,
    pub id: String,
    /// Optional optimistic-concurrency check: the `since` timestamp the caller saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub expected_since: Option<String>,
    /// Optional optimistic-concurrency check: the `version` token the caller saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub expected_version: Option<String>,
}
}

wire! {
/// The answer to a dismissal: it is hidden on this device, and nothing behind it changed.
pub struct NeedsYouDismissed {
    pub dismissed: bool,
}
}

wire! {
/// One item a window wants to announce: its kind and id, as the list names them.
pub struct NeedsYouRef {
    pub kind: NeedsYouKind,
    pub id: String,
}
}

wire! {
/// A window asks to announce these items (at most 50) with a desktop notification.
pub struct NeedsYouNotifyBody {
    pub items: Vec<NeedsYouRef>,
}
}

wire! {
/// The items this window may announce: the ones that are current items of the list, not dismissed, and not announced yet at
/// their current wait. Each is marked announced before the answer, so no other window is given the same item.
pub struct NeedsYouNotified {
    pub claimed: Vec<NeedsYouRef>,
}
}

wire! {
/// A person's reply to an open `crew_ask` question from the Needs you inbox (`POST /api/crew/needs-you/answer`).
#[serde(deny_unknown_fields)]
pub struct NeedsYouAnswerBody {
    /// The `crew_messages.id` of the open question being answered.
    pub question_id: String,
    /// The person's reply text: 1 to 4000 characters once trimmed.
    pub answer: String,
}
}

wire! {
/// The answer to `POST /api/crew/needs-you/answer`: the stored answer message id and how it reached the worker.
pub struct NeedsYouAnswered {
    /// The `crew_messages.id` of the stored `answer` message.
    pub message_id: String,
    /// `live` when handed directly to the waiting `crew_ask` or running turn, else `held`.
    pub delivery: String,
}
}
