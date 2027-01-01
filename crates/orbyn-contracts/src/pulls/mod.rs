//! Pull requests: lists, details, reviews, guides and forge status.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

wire! {
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `open`, `merged` or `closed`.
    pub state: String,
    pub head: String,
    pub base: String,
    pub author: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub updated_at: Option<String>,
    /// The forge's merge timestamp, if reported.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub merged_at: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// `approved`, `changes_requested`, `review_required` or `none`.
    #[serde(default)]
    pub review_state: Option<String>,
    /// `pass`, `fail`, `pending` or `none`.
    #[serde(default)]
    pub checks_state: Option<String>,
    /// Check counts, read from the check data the list already carries; `None` when
    /// the forge's list has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checks: Option<PullChecks>,
}
}

wire! {
/// A branch of a project's repository, as its forge sees it: whether the remote already has
/// it, and the pull request that already comes from it or none. This is the read a pull request
/// page makes before a pull request exists (issue 506, frame `pr-detail-none`), so `pull_request`
/// being `None` is an answer, not an error.
pub struct BranchDetail {
    /// The repository of the project the branch was read in: the one asked for, else the project's own folder.
    pub repo_id: String,
    pub branch: String,
    /// The `origin` remote-tracking ref that holds the branch, such as `origin/feat/login`. `None`
    /// means the branch is not pushed; it is as fresh as the last fetch.
    pub remote_ref: Option<String>,
    /// The pull request whose head is this branch: the open one with the highest number, else the
    /// latest of any state. `None` means none was opened from it: a pull request needs a branch the
    /// remote has, so a branch that is not pushed is answered without asking the forge.
    pub pull_request: Option<PullRequest>,
    /// The title a pull request from this branch would carry: the subject of the branch's first
    /// commit past its base, else the branch name spelled as words. The branch itself supplies it,
    /// so a branch no thread works on has one too.
    pub title: String,
    /// What the branch changes against its base; `None` when no base branch could be found.
    pub changes: Option<BranchChanges>,
}
}

wire! {
/// What a branch changes against the branch it would merge into, from its own commits
/// (`git diff base...branch`): committed work only, so no thread or checkout is needed to count it.
pub struct BranchChanges {
    /// The branch compared against, such as `origin/main`.
    pub base: String,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}
}

wire! {
/// Push a branch and open a pull request from it, without a thread: the branch is named, not the
/// checkout a thread works in (issue 2751, frame `pr-detail-none`). Phases run in this order.
pub struct BranchAction {
    pub branch: String,
    /// A repository of a multi-repository project; absent is the project's own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repo_id: Option<String>,
    /// Push the branch to `origin` first.
    #[serde(default)]
    pub push: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pull_request: Option<crate::PullRequestDraft>,
}
}

wire! {
pub struct RequestedReviewer {
    /// A login, or a team's slug.
    pub name: String,
    /// `user` or `team`.
    pub kind: String,
}
}

wire! {
/// Per-state counts over a pull request's checks. Skipped and neutral checks count
/// only in `total`.
pub struct PullChecks {
    pub total: u32,
    pub passing: u32,
    pub failing: u32,
    pub running: u32,
    /// Names of failing checks, at most 20.
    pub failing_names: Vec<String>,
}
}

wire! {
/// Asks for the details of listed pull requests, all projects in one call.
pub struct PullDetailsRequest {
    pub pulls: Vec<PullDetailsRef>,
    /// A refresh the person started: recount instead of reusing known details.
    #[serde(default)]
    pub fresh: bool,
}
}

wire! {
pub struct PullDetailsRef {
    pub project_id: String,
    /// A repository of a multi-repository project; absent is the project's own folder. A pull
    /// request number belongs to one repository, so the same number may be asked in two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repo_id: Option<String>,
    pub number: u64,
    /// The row's `updated_at`, which says whether known details still hold.
    #[serde(default)]
    pub updated_at: Option<String>,
}
}

wire! {
/// What the base list leaves out, for one pull request. A field is absent when it is
/// unknown, never zero or partial.
pub struct PullDetails {
    pub project_id: String,
    /// The repository the entry asked for; absent for the project's own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repo_id: Option<String>,
    pub number: u64,
    /// When the pull request was opened, as the forge writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub created_at: Option<String>,
    /// Users and teams whose review is still asked for; empty when nobody is asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub requested_reviewers: Option<Vec<RequestedReviewer>>,
    /// Conversation comments plus inline review comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub comment_count: Option<u32>,
    /// Approved latest opinionated reviews, only when the host's connection is complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub approval_count: Option<u32>,
    /// The signed-in viewer's latest review: `approved`, `changes_requested`,
    /// `commented`, `dismissed`, `pending` or `none`. Absent when the read could not
    /// see every review, so the viewer's may be past it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewer_review_state: Option<String>,
    /// Whether the forge can merge the pull request: `mergeable`, `conflicting` or
    /// `unknown`. Absent when the forge does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mergeable: Option<String>,
}
}

wire! {
pub struct PullDetailsResponse {
    pub details: Vec<PullDetails>,
    /// Detail fields withheld because GitHub's rate limit is spent, named as they
    /// appear on `PullDetails`; empty otherwise. No row carries a paused field.
    pub paused: Vec<String>,
    /// When the pause ends, as an RFC 3339 time, while `paused` is not empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resume_at: Option<String>,
}
}

wire! {
pub struct PullRequestDetail {
    /// Source control host. Omitted for clients using the original provider defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub forge: Option<String>,
    /// Adapter actions for this connection. The host still enforces permissions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capabilities: Option<Vec<String>>,
    pub pull: PullRequest,
    pub body: String,
    /// The forge's own records, which differ by forge.
    pub checks: Value,
    pub comments: Value,
    /// `mergeable`, `conflicting`, `blocked` or `unknown`.
    #[serde(default)]
    pub mergeable: Option<String>,
    #[serde(default)]
    pub reviewers: Vec<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub additions: Option<u64>,
    #[serde(default)]
    pub deletions: Option<u64>,
    #[serde(default)]
    pub changed_files: Option<u64>,
    #[serde(default)]
    pub maintainer_can_modify: Option<bool>,
    #[serde(default)]
    pub auto_merge: bool,
}
}

wire! {
pub struct PullCheck {
    /// False only for explicitly advisory evidence, including optional Azure policies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blocking: Option<bool>,
    /// Opaque identity for a verified CI action. Display the original check name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub action_selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub can_view_log: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub can_rerun: Option<bool>,
    pub name: String,
    /// `pass`, `fail`, `pending`, `skipped` or `neutral`.
    pub state: String,
    pub url: Option<String>,
    pub workflow: Option<String>,
    pub description: Option<String>,
}
}

wire! {
pub struct PullComment {
    pub id: String,
    /// `issue` or `review` on GitHub, `note` on GitLab.
    pub kind: String,
    pub author: Option<String>,
    pub body: String,
    pub created_at: Option<String>,
    pub path: Option<String>,
    pub line: Option<u64>,
}
}

wire! {
pub struct PullThread {
    pub id: String,
    pub resolved: bool,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub comments: Vec<PullComment>,
}
}

wire! {
pub struct PullConversation {
    pub comments: Vec<PullComment>,
    pub threads: Vec<PullThread>,
}
}

wire! {
pub struct PullFile {
    pub path: String,
    pub previous_path: Option<String>,
    /// `added`, `modified`, `deleted` or `renamed`.
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    pub patch: Option<String>,
    /// Marked viewed. On a GitHub pull request this is GitHub's own `viewerViewedState` for the
    /// file; on a forge without viewed files, or while GitHub cannot be asked, it is this
    /// service's mark. Azure and gt Forgejo marks belong to a verified viewer and revision.
    pub viewed: bool,
    /// The mark is GitHub's own. False when this service keeps the mark itself: on a forge with no
    /// viewed files, while GitHub's state cannot be read, or when GitHub did not save a mark the
    /// person made here (the mark is then still shown, never dropped).
    pub viewed_synced: bool,
    /// Opaque viewer and revision identity. Echo it unchanged when marking this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewed_scope: Option<String>,
}
}

wire! {
/// Counts by change kind over one pull request's changed files. A kind the forge
/// names that is none of the four below counts only in `files`.
pub struct PullChangeBreakdown {
    pub files: u64,
    pub added: u64,
    pub modified: u64,
    pub deleted: u64,
    pub renamed: u64,
    /// Lines added over every file.
    pub additions: u64,
    /// Lines deleted over every file.
    pub deletions: u64,
}
}

wire! {
/// One commit of a pull request, oldest first.
pub struct PullRevision {
    pub sha: String,
    pub message: String,
    pub author: Option<String>,
    pub committed_at: Option<String>,
}
}

wire! {
pub struct PullTimelineEvent {
    pub id: String,
    /// The forge's own event name, such as `reviewed` or `labeled`.
    pub kind: String,
    pub actor: Option<String>,
    pub created_at: Option<String>,
    pub text: Option<String>,
}
}

wire! {
pub struct PullCandidate {
    pub name: String,
    pub description: Option<String>,
}
}

mod actions;
mod forge_identity;
mod guide;

pub use actions::*;
pub use forge_identity::*;
pub use guide::*;
