//! Issue write requests, links, reactions, work items, and tracker scopes.

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use super::{IssueCloseReason, IssueReaction, TrackerKind};

wire! {
/// The first message of a thread started from an issue, framed so the issue's text is data (docs/issues.md).
pub struct IssueDraft {
    pub message: String,
}
}

wire! {
/// Creates a thread, links it to the issue and queues `message`, in one write.
pub struct StartIssueThread {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    pub message: String,
    pub project_id: String,
}
}

wire! {
/// A new issue (docs/issues.md, "Create, comment, react"). `title` is one line, 1 to 256 characters and `body`
/// at most 64 KiB, both the person's own text; `labels` (at most 50) are names and `assignees` (at most 25) are
/// the `id`s a tracker's candidates give, never a login typed by hand. `template` names a template from the
/// templates read, which fills a missing body (R15 PR2); `title` and `body` are the new issue's text and are
/// untrusted as every issue's text is.
pub struct CreateIssue {
    pub tracker: TrackerKind,
    pub scope: String,
    pub title: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub body: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    /// The id of one of the tracker's templates for this scope; an id the tracker does not report is `400 invalid_input`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub template: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub project_id: Option<String>,
}
}

wire! {
/// One comment on one issue (docs/issues.md, "Create, comment, react"): `body` is 1 to 64 KiB and not blank.
pub struct CommentIssue {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    pub body: String,
}
}

wire! {
/// Adds (`on: true`) or takes back (`on: false`) one reaction, on a comment when `comment_id` is present and on
/// the issue itself when it is absent. Both directions are idempotent (docs/issues.md, "Create, comment, react").
pub struct ReactIssue {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    /// A comment id as `IssueDetail.comments` carried it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub comment_id: Option<String>,
    pub reaction: IssueReaction,
    pub on: bool,
}
}

wire! {
/// One issue write's new values (docs/issues.md, "Issue writes and list controls"). Every field is optional and
/// only the present ones are written; `labels` (at most 50 names) and `assignees` (at most 25 candidate `id`s)
/// are the whole new set, so an empty list clears them. A body with none of the four present is `400 invalid_input`.
pub struct IssueUpdateInput {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    /// One line, 1 to 256 characters. The person's own text, sent as a field value.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub title: Option<String>,
    /// At most 64 KiB. The person's own text, sent as a field value.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub body: Option<String>,
    /// The whole new set of label names, at most 50.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub labels: Option<Vec<String>>,
    /// The whole new set of people, at most 25, each the `id` a candidate gives. `id` is how the tracker
    /// addresses a person on a write, which is not always the login.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub assignees: Option<Vec<String>>,
}
}

wire! {
/// Moves one issue to one of the states its detail declares (docs/issues.md, "Issue writes and list controls").
/// `close_reason` is `completed` or `not_planned` and only for a closed state; a tracker that cannot say
/// `not_planned` closes as completed and its answer says what it stored.
pub struct IssueSetStateInput {
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    /// The `name` of one of the issue's `states`.
    pub state: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub close_reason: Option<IssueCloseReason>,
}
}

wire! {
/// One label a picker may offer (docs/issues.md, "Issue writes and list controls").
pub struct IssueCandidateLabel {
    pub name: String,
    /// The tracker's own colour for it, when it reports one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub color: Option<String>,
}
}

wire! {
/// One person a picker may offer, as the tracker addresses them on a write.
pub struct IssueAssigneeCandidate {
    pub login: String,
    /// The person's own name, when the tracker reports one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub name: Option<String>,
    /// What a write sends: the tracker's own id for the person, which is not always the login.
    pub id: String,
}
}

wire! {
/// What a label or assignee picker offers, read when the picker opens: at most 200 of each, `truncated` when
/// there were more, so a missing name is not proof the person is ineligible.
pub struct IssueCandidates {
    pub labels: Vec<IssueCandidateLabel>,
    pub assignees: Vec<IssueAssigneeCandidate>,
    pub truncated: bool,
}
}

wire! {
/// One starting point the tracker offers for a new issue (docs/issues.md, "Create, comment, react, templates and
/// project binding"). The text is the tracker's own and as untrusted as any issue text: it only ever fills the
/// person's own create form.
pub struct IssueTemplate {
    pub id: String,
    pub name: String,
    /// The one-line description the tracker gives the template, when it gives one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub description: Option<String>,
    pub body: String,
    pub labels: Vec<String>,
}
}

/// A required field that may be `null`: a present `null` is `None`, a missing field is refused (serde would
/// otherwise read a missing `Option` as `None`).
fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

wire! {
/// Binds a project to the connected tracker and scope its issues come from, or unbinds it (docs/issues.md,
/// "Create, comment, react, templates and project binding"). `tracker: null` unbinds; a binding names one scope.
pub struct SetProjectIssueTracker {
    /// The tracker to bind; `null` unbinds. The field is required: a body without it is refused rather than read as
    /// an unbind a client did not ask for.
    #[serde(deserialize_with = "required")]
    pub tracker: Option<TrackerKind>,
    /// The one scope of the connection the project's issues come from; required when binding.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub scope: Option<String>,
}
}

wire! {
/// The tracker and scope a project's issues now come from.
pub struct ProjectIssueTracker {
    pub tracker: TrackerKind,
    pub scope: String,
}
}

wire! {
/// A project's issue tracker binding as the Repository row reads it, from stored state only (no tracker is asked).
pub struct ProjectIssueBinding {
    pub tracker: TrackerKind,
    pub scope: String,
    /// The host the tracker is connected to: the address the service reads it from (`https://api.linear.app` for Linear, the saved
    /// host for GitLab, Forgejo and Azure DevOps); absent for GitHub, which reads through the person's own `gh`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub host: Option<String>,
    /// Whether the tracker is connected now (a bound project can outlive its connection).
    pub connected: bool,
}
}

wire! {
/// `GET /api/projects/{id}/issue-tracker`: the project's current binding, or `null` when it has none.
pub struct ProjectIssueBindingRead {
    pub binding: Option<ProjectIssueBinding>,
}
}

wire! {
/// `GET /api/issues/trackers/{tracker}/scopes`: the scopes a binding may name for this connection (the scopes the
/// connection was made with, the repositories of the person's own projects for a forge, a workspace's teams for Linear),
/// at most 100, filtered by the optional search text.
pub struct TrackerScopes {
    pub tracker: TrackerKind,
    pub scopes: Vec<String>,
    /// Whether this tracker's reachable scopes can be listed here. When `false` the list is empty and the person types
    /// the scope instead.
    pub can_list: bool,
    /// More scopes matched than were returned.
    pub truncated: bool,
}
}
