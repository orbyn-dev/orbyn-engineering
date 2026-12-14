//! Pull request comments, reviews, updates, work items, lists, stacks, and checkout requests.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::PullRequest;

wire! {
pub struct AddPullComment {
    /// Displayed PR head. Required for Azure and Forgejo reviews and inline comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_head: Option<String>,
    pub body: String,
    /// With `line`, a comment on that line of the new file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<u64>,
    /// A comment or thread id to reply to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply_to: Option<String>,
}
}

wire! {
pub struct EditPullComment {
    pub kind: String,
    pub body: String,
}
}

wire! {
pub struct ReactPullComment {
    pub kind: String,
    /// GitHub's names: `+1`, `-1`, `laugh`, `hooray`, `confused`, `heart`,
    /// `rocket` or `eyes`.
    pub content: String,
}
}

wire! {
pub struct ResolvePullThread {
    pub resolved: bool,
}
}

wire! {
pub struct ReviewLineComment {
    pub path: String,
    pub line: u64,
    pub body: String,
}
}

wire! {
pub struct SubmitReview {
    /// Head commit reviewed. Required for Azure and Forgejo, optional for legacy GitHub and GitLab callers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_head: Option<String>,
    /// `approve`, `request_changes` or `comment`.
    pub event: String,
    #[serde(default)]
    pub body: String,
    /// Line comments sent with the review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ReviewLineComment>>")]
    pub comments: Vec<ReviewLineComment>,
}
}

wire! {
pub struct SetPullPeople {
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}
}

wire! {
/// `PATCH` on a pull request. Absent fields are left alone.
#[derive(Default)]
pub struct UpdatePull {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub draft: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub maintainer_can_modify: Option<bool>,
}
}

wire! {
pub struct PullAction {
    /// `close`, `reopen`, `revert`, `update_branch`, `rebase` or `delete_branch`.
    pub action: String,
}
}

wire! {
pub struct BulkClosePulls {
    pub numbers: Vec<u64>,
}
}

wire! {
pub struct PullBulkResult {
    pub number: u64,
    pub ok: bool,
    pub message: Option<String>,
}
}

wire! {
/// An Azure Boards item linked by the host to this pull request.
pub struct PullWorkItem {
    pub id: u32,
    pub title: String,
    pub state: String,
    pub url: String,
}
}

wire! {
pub struct PullWorkItems {
    pub items: Vec<PullWorkItem>,
    pub head_sha: String,
    /// Opaque identity for the organization, project, repository and pull request.
    pub scope: String,
    pub can_edit: bool,
}
}

wire! {
pub struct SetPullWorkItem {
    pub id: u32,
    /// Link when true, unlink when false. The work item itself is never deleted.
    pub linked: bool,
    /// Echo the displayed head and scope from the same work item list.
    pub head_sha: String,
    pub scope: String,
}
}

wire! {
pub struct SetFilesViewed {
    pub paths: Vec<String>,
    pub viewed: bool,
    /// Displayed PR head. Required for Azure and gt Forgejo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_head: Option<String>,
    /// Echo the scope returned by the files read for Azure and gt Forgejo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewed_scope: Option<String>,
}
}

wire! {
pub struct RerunPullCheck {
    pub check: String,
}
}

wire! {
pub struct PullCheckLog {
    pub check: String,
    pub log: String,
}
}

wire! {
pub struct PullListEntry {
    pub project_id: String,
    pub pull: PullRequest,
}
}

wire! {
pub struct PullList {
    pub pulls: Vec<PullListEntry>,
    /// Projects that could not be read, so a partial list is never silent.
    pub failed: Vec<PullListFailure>,
}
}

wire! {
pub struct PullListFailure {
    pub project_id: String,
    pub message: String,
}
}

wire! {
pub struct PullStack {
    /// Bottom layer first.
    pub layers: Vec<PullRequest>,
    /// Index of the pull request asked about.
    pub position: usize,
}
}

wire! {
pub struct StackAction {
    /// `merge` or `rebase`.
    pub action: String,
    /// `merge`, `squash` or `rebase`, for `merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub method: Option<String>,
}
}

wire! {
pub struct PullWatch {
    pub thread_id: String,
    /// The repository the watch belongs to: the project's id for the primary repository, as every `repo_id` here.
    pub repo_id: String,
    pub number: u64,
    pub created_at: String,
}
}

wire! {
pub struct CheckoutPull {
    /// True makes a worktree under the project, false checks out in place.
    pub worktree: bool,
}
}

wire! {
pub struct PullCheckout {
    pub path: String,
    pub branch: String,
    /// Set when the local head is not the pull request's latest commit.
    pub warning: Option<String>,
}
}

wire! {
pub struct WorkOnPull {
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
}
}
