//! Issue trackers beside the code (docs/issues.md): the issues a tracker reports, the connections that read
//! them, and a thread's links to them. Field names follow the T3 Code issue schema (MIT, 9168ca73d).
//! Everything a tracker returns (titles, bodies, labels, names) is untrusted text.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

use crate::PullChecks;

wire_enum! {
pub enum TrackerKind {
    Github,
    Gitlab,
    AzureDevops,
    Forgejo,
    Linear,
}
}

wire! {
/// One tracker as the picker lists it. A connection never carries its token.
pub struct TrackerRow {
    pub tracker: TrackerKind,
    pub connected: bool,
    /// What it is connected to: a repository, a team, a project.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub scope: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub host: Option<String>,
    /// Why it is not connected, in the service's words ("gh is not installed").
    #[serde(default)]
    #[ts(optional = nullable)]
    pub detail: Option<String>,
}
}

/// Connects a tracker. `token` is absent for GitHub, which reads through the person's own `gh`.
#[derive(Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct ConnectTracker {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub host: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub scope: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub token: Option<String>,
}

/// The token is a secret: this type never prints it, as `SetEnvValue` does. The host and scope are shown,
/// because they are the person's own words and carry no secret.
impl std::fmt::Debug for ConnectTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectTracker")
            .field("host", &self.host)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

wire_enum! {
pub enum IssueStateCategory {
    Open,
    Closed,
}
}

wire_enum! {
pub enum IssueCloseReason {
    Completed,
    NotPlanned,
}
}

wire_enum! {
/// The reaction a person adds or takes back (docs/issues.md, "Create, comment, react"). Every tracker that
/// writes issues has this set or a smaller one; a smaller one refuses a value it lacks and names the ones it has.
pub enum IssueReaction {
    ThumbsUp,
    ThumbsDown,
    Laugh,
    Hooray,
    Confused,
    Heart,
    Rocket,
    Eyes,
}
}

wire! {
/// One reaction the tracker reports on an issue, as a count. `content` is the tracker's own word for it
/// (`HEART` on GitHub), so a reader that does not recognize one still shows the tracker's word and its count.
pub struct IssueReactionCount {
    pub content: String,
    pub count: u32,
}
}

wire! {
/// The tracker's own word for where an issue stands, and the category it falls in.
pub struct IssueState {
    pub category: IssueStateCategory,
    pub name: String,
    /// How it closed, when the tracker says.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub close_reason: Option<IssueCloseReason>,
}
}

wire! {
pub struct IssueActor {
    pub login: String,
}
}

wire! {
pub struct IssueLabel {
    pub name: String,
}
}

wire! {
/// Addresses one issue: `scope` is the tracker's container (`owner/repo`, a team key) and `key` its native id.
pub struct IssueKey {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
}
}

wire! {
/// One thread's active watch on an issue.
pub struct IssueWatch {
    pub thread_id: String,
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub last_state: Option<String>,
    pub last_comment_count: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub last_checked_at: Option<String>,
    pub failures: u32,
    pub comment_wakes: u32,
    pub created_at: String,
}
}

wire! {
pub struct IssueSummary {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    /// How the tracker writes the key: `#412`, `ORB-87`.
    pub display_key: String,
    pub title: String,
    pub url: String,
    pub author: Option<IssueActor>,
    pub state: IssueState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub closed_at: Option<String>,
    pub assignees: Vec<IssueActor>,
    pub labels: Vec<IssueLabel>,
    pub comment_count: u32,
}
}

wire! {
pub struct IssueComment {
    pub id: String,
    pub author: Option<IssueActor>,
    pub body: String,
    pub created_at: String,
}
}

wire_enum! {
/// What one event on an issue's own timeline says happened. The beta reads only the tracker's state changes: the
/// closed event the activity shows, and a reopen after it (docs/issues.md).
pub enum IssueActivityKind {
    Closed,
    Reopened,
}
}

wire! {
/// One thing that happened to an issue, as its tracker's own timeline reports it. Read only, oldest first.
pub struct IssueActivity {
    pub kind: IssueActivityKind,
    /// Who did it, when the tracker names them: a deleted account, or a tracker that does not say, is absent.
    pub actor: Option<IssueActor>,
    /// When the tracker says it happened, in the tracker's own spelling of an RFC 3339 UTC instant.
    pub at: String,
    /// How it closed, for a `closed` event whose tracker says so; never on a reopen (docs/issues.md).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub close_reason: Option<IssueCloseReason>,
}
}

wire_enum! {
pub enum LinkedPullState {
    Open,
    Closed,
    Merged,
}
}

wire! {
/// A change request the tracker says closes or mentions the issue. Read only.
pub struct IssueLinkedPull {
    pub repository: String,
    pub number: u32,
    pub title: String,
    pub url: String,
    pub state: LinkedPullState,
    pub is_draft: bool,
    pub closes_issue: bool,
    /// Where its CI checks stand, the same counts the pull request list carries. Absent when the tracker does
    /// not report them or the read did not answer: absent is unknown, never "no checks" (docs/issues.md).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub checks: Option<PullChecks>,
}
}

wire! {
pub struct IssueDetail {
    #[serde(flatten)]
    #[ts(flatten)]
    pub summary: IssueSummary,
    pub body: String,
    /// The first 50, oldest first.
    pub comments: Vec<IssueComment>,
    /// The issue's own state changes, oldest first: the closed event, and a reopen after it. Empty for a tracker that
    /// reports no timeline, for an issue nothing happened to, and when the read did not answer (docs/issues.md).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<IssueActivity>>")]
    pub activity: Vec<IssueActivity>,
    pub linked_pull_requests: Vec<IssueLinkedPull>,
    /// Threads that link this issue.
    pub linked_threads: Vec<String>,
    /// The reactions on the issue as the tracker reports them, in the tracker's own words. Absent when the
    /// tracker does not report them; a write route answers them for a tracker that does (docs/issues.md).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reactions: Option<Vec<IssueReactionCount>>,
    /// The states this issue can move to, in the tracker's own words and order (docs/issues.md, "Issue writes and
    /// list controls"). Absent when the tracker offers no state change here; `[]` when it offers one but has no
    /// state to name.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub states: Option<Vec<IssueState>>,
}
}

wire! {
/// What a thread's link keeps of an issue: enough for a chip, a list and a row marker.
pub struct IssueRef {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    pub display_key: String,
    pub title: String,
    pub state: IssueState,
    pub labels: Vec<IssueLabel>,
}
}

wire! {
pub struct IssueCounts {
    pub open: u32,
    pub closed: u32,
}
}

wire! {
/// A tracker that did not answer while others did.
pub struct IssueListFailure {
    pub tracker: TrackerKind,
    pub message: String,
}
}

wire! {
/// The detailed answer of `GET /api/issues/find?detail=1`: the issues found, and each tracker that did not answer while
/// others did (an answer of "no such issue" is an answer). The plain answer stays the issue list alone.
pub struct IssueFind {
    pub issues: Vec<IssueRef>,
    pub failed: Vec<IssueListFailure>,
}
}

wire! {
pub struct IssueList {
    pub issues: Vec<IssueSummary>,
    /// Totals before label, assignee and text filters; absent when the tracker cannot say.
    pub counts: Option<IssueCounts>,
    pub failed: Vec<IssueListFailure>,
    /// Where each tracker and scope carries on, keyed `"<tracker> <scope>"`.
    pub next_cursors: BTreeMap<String, String>,
}
}

mod matching;
#[cfg(test)]
mod tests;
mod writes;

pub use matching::*;
pub use writes::*;
