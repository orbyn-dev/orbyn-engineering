//! Pull request review guides, forge access, merge/link, starred repositories, and step watches.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Thread;

wire! {
/// One file a guide stop covers, with what to look for in it.
pub struct PullGuideFile {
    pub path: String,
    pub note: String,
}
}

wire! {
/// One stop of a review guide, in reading order.
pub struct PullGuideStop {
    pub title: String,
    pub summary: String,
    pub files: Vec<PullGuideFile>,
    pub questions: Vec<String>,
}
}

wire! {
/// A review guide an agent wrote for one pull request. It is this service's own
/// and never reaches the forge.
pub struct PullGuide {
    pub number: u64,
    /// The commit the writing agent says it described.
    pub head_sha: Option<String>,
    pub stops: Vec<PullGuideStop>,
    /// The thread that wrote it.
    pub thread_id: Option<String>,
    pub written_at: String,
}
}

wire! {
/// What the guide tab shows: whether guides are on for the project, and the
/// stored guide if there is one.
pub struct PullGuideState {
    pub enabled: bool,
    pub guide: Option<PullGuide>,
}
}

wire! {
/// Starts a thread that writes the guide. An absent model uses the project's
/// review guide model, then the engine's default.
pub struct GeneratePullGuide {
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
}
}

wire! {
/// Opens a thread about one guide stop, counted from zero.
pub struct AskAboutStop {
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    pub stop: u32,
}
}

wire! {
/// The new thread and the composer draft that carries the stop.
pub struct AskedAboutStop {
    pub thread: Thread,
    pub draft: String,
}
}

wire! {
/// An explicit repository check. Read access never implies write permission.
pub struct RepositoryForgeAccess {
    pub forge: String,
    /// HTTPS instance or organization URL, without Git credentials.
    pub host: String,
    pub repository: String,
    /// The verified repository viewer, when available.
    pub account: Option<String>,
    pub readable: bool,
    pub problem: Option<String>,
    /// `auto` or `forgejo`.
    pub mapping: String,
    pub can_map: bool,
    /// Opaque identity of the checked origin. Send back unchanged when mapping.
    pub origin_id: String,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct SetRepositoryForge {
    /// `auto` removes the local override. `forgejo` pins this origin to Forgejo.
    /// A matching gt account is required to access this origin. The mapping can be saved before sign-in.
    pub mapping: String,
    pub origin_id: String,
}
}

wire! {
pub struct ForgeStatus {
    /// `github`, `gitlab`, `azure`, `forgejo` or `bitbucket`.
    pub id: String,
    pub name: String,
    /// The command this forge goes through; `None` when none exists.
    pub program: Option<String>,
    pub installed: bool,
    pub version: Option<String>,
    pub signed_in: bool,
    pub enabled: bool,
    pub accounts: Vec<String>,
    /// Signed-in accounts grouped with their host and active flag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<super::ForgeHostAccount>>")]
    pub host_accounts: Vec<super::ForgeHostAccount>,
    /// The login the CLI is signed in as; `None` when signed out or the forge has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewer: Option<String>,
    pub problem: Option<String>,
}
}

wire! {
pub struct MergePull {
    /// `merge`, `squash` or `rebase`.
    pub method: String,
    /// Merge when requirements pass, rather than now.
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub delete_branch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub body: Option<String>,
    /// Removes agent credit lines from the merge commit body.
    #[serde(default)]
    pub strip_credits: bool,
    /// This merge's own choice to remove agent credit lines. When present it wins over the account setting
    /// "Remove agent credits on merge", in both directions; absent, the setting (or `strip_credits`) applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remove_agent_credits: Option<bool>,
    /// The head commit the person saw. The forge refuses the merge if the branch has moved on.
    /// Azure and Forgejo via gt send this commit to the host. A GitLab rebase
    /// relies on a preflight read, leaving a race before the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_head: Option<String>,
}
}

wire! {
pub struct LinkPull {
    pub number: u64,
}
}

wire! {
pub struct RepositoryStarStatus {
    pub starred: bool,
}
}

wire! {
/// The person's starred GitHub repositories, read through their own `gh` CLI. One
/// bounded page is read; `unavailable` says why none was, and an empty list there is
/// never reported as "you starred nothing".
pub struct StarredRepositories {
    /// As the forge lists them, at most one page of 100.
    pub repositories: Vec<StarredRepository>,
    /// The forge holds more than the one page read.
    pub truncated: bool,
    /// Why no list could be read, in the person's words; `None` when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unavailable: Option<String>,
}
}

wire! {
/// One repository from the person's starred list. The app stores none of it.
pub struct StarredRepository {
    /// The owner's login, from `full_name`.
    pub owner: String,
    /// The repository's name, from `full_name`.
    pub name: String,
    /// `owner/name` as the forge spells it.
    pub full_name: String,
    pub url: String,
    pub description: Option<String>,
    pub private: bool,
    pub archived: bool,
    pub default_branch: Option<String>,
    pub language: Option<String>,
    /// Stars the forge reports.
    pub stars: u32,
}
}

#[cfg(test)]
mod tests {
    use super::super::PullDetails;
    use serde_json::json;

    #[test]
    fn approval_count_is_additive_and_distinguishes_unknown_from_zero() {
        let old = json!({"project_id":"p", "number":7});
        let unknown: PullDetails = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(unknown).unwrap(), old);
        for count in [0, 2] {
            let known = json!({"project_id":"p", "number":7, "approval_count":count});
            let details: PullDetails = serde_json::from_value(known.clone()).unwrap();
            assert_eq!(serde_json::to_value(details).unwrap(), known);
        }
    }
}

wire! {
/// Observation alone grants no permission to enqueue a turn.
#[serde(deny_unknown_fields)]
pub struct StartStepWatch {
    #[serde(deserialize_with = "Option::deserialize")]
    pub step: Option<crate::CrewPlanStepRef>,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct ReviewStepWatch {
    pub id: String,
    pub head: String,
}
}

wire! {
pub struct StepWatchCheck {
    pub name: String,
    // pass, fail, pending or neutral
    pub state: String,
    pub url: Option<String>,
    pub workflow: Option<String>,
}
}

wire! {
/// One durable observation card per watched pull request revision.
pub struct StepWatch {
    pub id: String,
    pub project_id: String,
    pub thread_id: String,
    pub repo_id: String,
    pub number: u32,
    pub step: Option<crate::CrewPlanStepRef>,
    pub step_title: Option<String>,
    pub device: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_checked_at: Option<String>,
    // First failure at this head. Repeated polls cannot move these timestamps.
    pub failed_at: Option<String>,
    pub recovered_at: Option<String>,
    pub active: bool,
    pub needs_you: bool,
    // waiting, pending, failing, passing, closed, stopped or superseded
    pub status: String,
    // waiting, current, limited, offline, degraded, stale, revoked, paused or stopped
    pub coverage: String,
    pub head: Option<String>,
    pub checks: Vec<StepWatchCheck>,
}
}
