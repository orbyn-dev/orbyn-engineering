use crate::IssueQuery;
use crate::{azure, forgejo, gitlab};
use async_trait::async_trait;
use orbyn_contracts::{
    IssueCandidates, IssueCloseReason, IssueComment, IssueCounts, IssueDetail, IssueReaction,
    IssueSummary, IssueTemplate, TrackerKind,
};
use orbyn_store::TrackerConnection;
use orbyn_util::error::{CoreError, Result};

pub const ALL: [TrackerKind; 5] = [
    TrackerKind::Github,
    TrackerKind::Gitlab,
    TrackerKind::AzureDevops,
    TrackerKind::Forgejo,
    TrackerKind::Linear,
];
pub const MAX_SCOPE_BYTES: usize = 200;
/// The issue templates one scope answers, and the most of a template's body that is kept (docs/issues.md,
/// "Create, comment, react, templates and project binding").
pub const MAX_TEMPLATES: usize = 50;
pub const MAX_TEMPLATE_BODY_BYTES: usize = 16 * 1024;
/// The most labels and the most people one candidates read answers (docs/issues.md, "Issue writes and list
/// controls"): a scope with more sets `truncated`, so a missing name is not proof the person is ineligible.
pub const MAX_CANDIDATES: usize = 200;
pub const GITLAB_DEFAULT_HOST: &str = "https://gitlab.com";
/// The one Linear connection's teams fallback, cached for 30 seconds like a listing.
pub const LINEAR_TEAMS: &str = "linear teams";

/// One scope's page of a listing.
#[derive(Clone, Debug)]
pub struct ScopeList {
    pub issues: Vec<IssueSummary>,
    pub counts: Option<IssueCounts>,
    pub next: Option<String>,
}

/// One dependency or advisory update a tracker reports for one scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyUpdate {
    /// A stable identity the tracker gives the update (an alert's number, or a package and version): the
    /// listener claims it first write wins, so the same update starts one run.
    pub key: String,
    /// The ecosystem the tracker names (`npm`, `cargo`, ...), when it names one. It is compared with the stored
    /// trigger's own `ecosystem` setting and never reaches a prompt.
    pub ecosystem: Option<String>,
}

/// What a tracker can report about dependency or advisory updates for one scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencyFeed {
    /// The tracker has no feed Orbyn reads for this scope. Nothing is claimed and no refusal is written: a
    /// tracker that cannot answer is not a refusal.
    Cannot,
    /// The updates the tracker reports for the scope. GitHub answers it from its Dependabot alerts; every other
    /// reader takes the trait's default.
    Updates(Vec<DependencyUpdate>),
}

/// One label event a tracker reports for one issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelEvent {
    /// A stable identity the tracker gives the event: the listener claims it first write wins, so a label removed
    /// and added again starts one run even though the issue's label set looks the same.
    pub id: String,
    /// The issue key the event belongs to.
    pub issue: String,
}

/// What a tracker can report about label events for one scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabelFeed {
    /// The tracker has no label event feed Orbyn reads for this scope. Nothing is claimed and no refusal is written:
    /// a tracker that cannot answer is not a refusal.
    Cannot,
    /// The label events the tracker reports for the scope, newest first. GitHub answers it from the repository's
    /// issue events; every other reader takes the trait's default.
    Events(Vec<LabelEvent>),
}

/// A create whose outcome nobody saw: the issue may exist now, so the answer says so and nothing retries (docs/issues.md,
/// "Issue writes"). Only the final create request goes through this; the reads before it create nothing. A refusal keeps
/// its own meaning.
pub fn possibly_created(tracker: &str, error: CoreError) -> CoreError {
    match error {
        CoreError::TrackerUnavailable(_) => CoreError::TrackerUnavailable(format!(
            "{tracker} did not answer, so the issue was possibly created. Re-read the list before writing it again."
        )),
        other => other,
    }
}

/// Whether a write's answer leaves one scope's cached listings unable to describe the tracker: the tracker accepted
/// the write, or its answer does not prove the write failed, so it may have applied it. Only an answer decided from
/// the request alone, or the tracker's own answer that it did not accept the input, proves nothing was stored: every
/// reader checks its fields before it sends anything, so `Invalid` came back without a request (or, for Linear, with
/// its "invalid input" refusal, which stored nothing), and `Unsupported` is a reader with no write path at all. A rate limit, a forbidden
/// answer, a `NotFound`, a broken connection, a timeout or an unreadable reply can each come back from the read that
/// answers a write the tracker already stored (GitHub patches the issue and then reads it back), so none of them
/// proves the edit was dropped, and each drops the scope's pages too.
pub fn write_may_have_changed<T>(written: &Result<T>) -> bool {
    !matches!(
        written,
        Err(CoreError::Invalid(_) | CoreError::Unsupported(_))
    )
}

/// A new issue as the owning tracker receives it: the person's validated text and the choices that name labels and
/// people. `Core::create_issue` checks every field before a source sees it.
pub struct NewIssue<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub labels: &'a [String],
    pub assignees: &'a [String],
}

/// The fields one edit writes, as the owning tracker receives them (docs/issues.md, "Issue writes and list
/// controls"). `None` means the field is not written at all, while `Some(&[])` clears a whole set: labels and
/// assignees are always the whole new set, never an addition. `Core::update_issue` checks every field before a
/// source sees it.
pub struct IssueEdit<'a> {
    pub title: Option<&'a str>,
    pub body: Option<&'a str>,
    pub labels: Option<&'a [String]>,
    pub assignees: Option<&'a [String]>,
}

/// What a tracker offers. A scope and a key are checked by the source before anything is sent.
#[async_trait]
pub trait IssueSource: Send + Sync {
    async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList>;
    /// Like [`Self::list`], when the caller discards `counts` and wants to avoid extra count queries.
    async fn list_without_counts(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
        self.list(scope, query).await
    }
    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail>;
    /// The scopes the tracker itself names when a connection stores none. Only Linear needs this: a team key
    /// cannot be read from a git remote (docs/issues.md, "Linear as built").
    async fn scopes(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    /// What this tracker can report about dependency or advisory updates for one scope. The default is
    /// [`DependencyFeed::Cannot`] and every reader but GitHub takes it: GitHub answers its Dependabot alerts feed,
    /// and a tracker that cannot answer spends no event.
    async fn dependency_updates(&self, _scope: &str) -> Result<DependencyFeed> {
        Ok(DependencyFeed::Cannot)
    }
    /// What this tracker can report about label events for one scope. The default is [`LabelFeed::Cannot`] and
    /// every reader but GitHub takes it: GitHub answers the repository's issue events feed, and a tracker that
    /// cannot answer spends no event.
    async fn label_events(&self, _scope: &str, _label: &str) -> Result<LabelFeed> {
        Ok(LabelFeed::Cannot)
    }
    /// Whether this reader also writes issues (docs/issues.md, "Create, comment, react"). Only the trackers whose
    /// own write is built say true; `Core` refuses a write for the others before anything is sent, and R15 PR1b
    /// adds them. The default is false.
    fn can_write(&self) -> bool {
        false
    }
    /// Creates one issue and answers it as the tracker has it. Only called when [`Self::can_write`] is true. A call
    /// whose outcome is unknown (a timeout) is `TrackerUnavailable` and says the issue was possibly created: the
    /// caller creates one issue per call and never retries.
    async fn create(&self, _scope: &str, _new: &NewIssue<'_>) -> Result<IssueDetail> {
        Err(CoreError::Unsupported(
            "This tracker cannot create issues from Orbyn yet.".into(),
        ))
    }
    /// Writes one comment on one issue and answers it as the tracker stored it. Only called when
    /// [`Self::can_write`] is true.
    async fn comment(&self, _scope: &str, _key: &str, _body: &str) -> Result<IssueComment> {
        Err(CoreError::Unsupported(
            "This tracker cannot comment on issues from Orbyn yet.".into(),
        ))
    }
    /// Adds (`on`) or takes back (`!on`) one reaction, on the issue when `comment` is none, and answers the issue
    /// with its reaction counts. Both directions are idempotent. Only called when [`Self::can_write`] is true.
    async fn react(
        &self,
        _scope: &str,
        _key: &str,
        _comment: Option<&str>,
        _reaction: IssueReaction,
        _on: bool,
    ) -> Result<IssueDetail> {
        Err(CoreError::Unsupported(
            "This tracker cannot react from Orbyn yet.".into(),
        ))
    }
    /// The tracker's own issue templates for one scope (docs/issues.md, "Create, comment, react, templates and
    /// project binding"). The default answers none: a tracker whose API has no template source answers `[]`, never
    /// 404. `Core::issue_templates` keeps at most 50 and cuts a body to 16 KiB.
    async fn template(&self, scope: &str, id: &str) -> Result<Option<IssueTemplate>> {
        Ok(self
            .templates(scope)
            .await?
            .into_iter()
            .find(|template| template.id == id))
    }

    async fn templates(&self, _scope: &str) -> Result<Vec<IssueTemplate>> {
        Ok(Vec::new())
    }
    /// Whether this reader also edits an issue's own fields (docs/issues.md, "Issue writes and list controls"):
    /// its title, body, labels and assignees, its state, and the labels and people a picker offers. Only the
    /// trackers whose edit is built say true; `Core` refuses the edits of the others before anything is sent.
    fn can_edit(&self) -> bool {
        false
    }
    /// Writes the fields an edit carries and answers the issue as the tracker stored it. Only called when
    /// [`Self::can_edit`] is true, and only with fields `Core::update_issue` has checked.
    async fn update(&self, _scope: &str, _key: &str, _edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        Err(CoreError::Unsupported(
            "This tracker cannot edit issues from Orbyn yet.".into(),
        ))
    }
    /// Moves one issue to one of the states its own detail declares, and answers it as the tracker stored it.
    /// Only called with a name the issue offered; a tracker that cannot say `not_planned` closes as completed and
    /// its answer says what it stored. Only called when [`Self::can_edit`] is true.
    async fn set_state(
        &self,
        _scope: &str,
        _key: &str,
        _state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        Err(CoreError::Unsupported(
            "This tracker cannot change an issue's state from Orbyn yet.".into(),
        ))
    }
    /// The labels and people a picker may offer for one scope, in the tracker's own words. `Core` keeps at most
    /// 200 of each and says whether there were more.
    async fn candidates(&self, _scope: &str) -> Result<IssueCandidates> {
        Err(CoreError::Unsupported(
            "This tracker cannot list its labels and people from Orbyn yet.".into(),
        ))
    }
}

/// `owner/repo` of a github.com remote, in either form `git` writes.
pub fn github_repo_of_remote(url: &str) -> Option<String> {
    let url = url.trim();
    let path = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        if authority.contains(['?', '#', '\\']) {
            return None;
        }
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        if host != "github.com" {
            return None;
        }
        path
    } else {
        url.strip_prefix("git@github.com:")?
    };
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && !owner.is_empty() && !repo.is_empty())
        .then(|| format!("{owner}/{repo}"))
}

/// The scope one tracker names for a project's origin remote, or none when the remote is on another host or names no
/// container. Shared by `issue_scopes` (a listing over every project the connection may read) and a listener's
/// `project_issue_reader` (the one project behind a crew), so the two mappings cannot drift. Linear names a team key
/// that a git remote cannot give, so it answers none.
pub fn scope_of_remote(connection: &TrackerConnection, remote: &str) -> Option<String> {
    let host = match connection.tracker {
        TrackerKind::Github | TrackerKind::Gitlab => {
            connection.host.as_deref().unwrap_or(GITLAB_DEFAULT_HOST)
        }
        TrackerKind::AzureDevops | TrackerKind::Forgejo => {
            connection.host.as_deref().unwrap_or_default()
        }
        TrackerKind::Linear => return None,
    };
    match connection.tracker {
        TrackerKind::Github => github_repo_of_remote(remote),
        TrackerKind::Gitlab => gitlab::gitlab_path_of_remote(remote, host),
        TrackerKind::AzureDevops => azure::azure_scope_of_remote(remote, host),
        TrackerKind::Forgejo => forgejo::forgejo_path_of_remote(remote, host),
        TrackerKind::Linear => None,
    }
}

/// The issue reader that can answer for one project: the tracker its checkout's origin remote names, and the
/// scope that remote maps to. Only a connected tracker whose host matches the remote can answer, and Linear reads
/// team keys that no git remote names, so it never answers for a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectReader {
    pub tracker: TrackerKind,
    pub scope: String,
}

pub fn display_name(kind: TrackerKind) -> &'static str {
    match kind {
        TrackerKind::Github => "GitHub",
        TrackerKind::Gitlab => "GitLab",
        TrackerKind::AzureDevops => "Azure DevOps",
        TrackerKind::Forgejo => "Forgejo",
        TrackerKind::Linear => "Linear",
    }
}

#[cfg(test)]
mod tests {
    use super::github_repo_of_remote;

    #[test]
    fn github_repo_of_remote_rejects_at_sign_in_path_of_other_hosts() {
        assert_eq!(
            github_repo_of_remote("https://github.com/owner/repo.git").as_deref(),
            Some("owner/repo")
        );
        assert_eq!(
            github_repo_of_remote("https://token@github.com/owner/repo").as_deref(),
            Some("owner/repo")
        );
        assert_eq!(
            github_repo_of_remote("ssh://git@github.com/owner/repo.git").as_deref(),
            Some("owner/repo")
        );
        assert_eq!(
            github_repo_of_remote("git@github.com:owner/repo.git").as_deref(),
            Some("owner/repo")
        );
        for spoofed in [
            "https://evil.com/@github.com/owner/repo",
            "ssh://evil.com/@github.com/owner/repo",
            "https://evil.com/path/@github.com/owner/repo.git",
            "https://evil.com?@github.com/owner/repo",
            "https://evil.com#@github.com/owner/repo",
            r"https://evil.com\@github.com/owner/repo",
            "ssh://evil.com?@github.com/owner/repo",
            "ssh://evil.com#@github.com/owner/repo",
            r"ssh://evil.com\@github.com/owner/repo",
        ] {
            assert_eq!(github_repo_of_remote(spoofed), None, "{spoofed}");
        }
    }
}
