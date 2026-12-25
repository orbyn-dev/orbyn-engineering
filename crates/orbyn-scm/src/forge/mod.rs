//! Forge reads and writes through each forge's own CLI, so a login stays the
//! user's and Orbyn holds no credential. No shell parses an argument. GitHub and
//! GitLab use `gh` and `glab`, Azure DevOps uses `az`, and Forgejo uses `gt api`
//! or the basic `tea` commands. Bitbucket has no supported CLI.

pub mod access;
pub mod auth_context;
mod azure;
pub mod cache;
mod create;
pub mod crew;
pub use crew::review as crew_review;
mod details;
mod forgejo;
pub mod identity;
mod lifecycle;
mod merge;
mod parse;
pub mod process;
mod providers;
pub mod publish;
mod pulls;
mod review;
mod status;
pub mod viewed;

use std::path::Path;

use crate::git::{git, text};
pub use azure::{pull_work_items, set_pull_work_item};
pub use create::{create_draft_in, create_pull_in};
pub use create::{create_pull, number_from_url, publish};
pub use details::{
    DETAIL_FIELDS, DETAILS_ROW_LIMIT, DetailsOutcome, github_details, github_graphql_reset,
    graphql_reset,
};
pub use merge::merge_in;
pub use merge::{
    check_head, current_head, head_changed, head_in, head_precheck_needed, merge, pull_action,
    strip_agent_credits, update_pull,
};
use orbyn_util::error::{CoreError, Result};
pub use parse::github_checks;
pub use parse::parse_pull;
pub use process::call_input;
#[cfg(any(test, feature = "test-support"))]
pub use process::with_crew_input_fixture;
pub use process::{call, no_such_pull};
#[cfg(any(test, feature = "test-support"))]
pub use process::{current_crew_fixture, with_crew_fixture, with_crew_fixture_if};
pub use pulls::{
    PullFilter, approve_workflow, check_log, conversation, fetch_pull, list_pulls, pull_checks,
    pull_detail, pull_files, pull_node_id, pull_revisions, pull_viewed, rerun_failed,
    revision_files, run_id_of, set_file_viewed, timeline,
};
pub use pulls::{pull_checks_at, rerun_verified_job, verified_job_log};
pub use review::{
    add_comment, edit_comment, label_candidates, react, reply_to_thread, reviewer_candidates,
    set_labels, set_reviewers, set_thread_resolved, submit_review,
};
pub use status::{forge_status, repository_star_status, starred_repositories, viewer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    GitLab,
    Azure,
    Forgejo,
    Bitbucket,
}

pub const ALL_FORGES: [Forge; 5] = [
    Forge::GitHub,
    Forge::GitLab,
    Forge::Azure,
    Forge::Forgejo,
    Forge::Bitbucket,
];

impl Forge {
    /// Reads the host from a remote URL. A word in the path does not count. An
    /// unknown host is GitHub, so GitHub Enterprise works through `gh`.
    pub fn of_remote(url: &str) -> Self {
        let host = remote_host(url);
        if host.contains("gitlab") {
            Self::GitLab
        } else if host == "dev.azure.com"
            || host.ends_with(".dev.azure.com")
            || host.ends_with(".visualstudio.com")
        {
            Self::Azure
        } else if host.contains("bitbucket") {
            Self::Bitbucket
        } else if host.contains("codeberg") || host.contains("forgejo") || host.contains("gitea") {
            Self::Forgejo
        } else {
            Self::GitHub
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Azure => "azure",
            Self::Forgejo => "forgejo",
            Self::Bitbucket => "bitbucket",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Azure => "Azure DevOps",
            Self::Forgejo => "Forgejo",
            Self::Bitbucket => "Bitbucket",
        }
    }

    pub fn program(self) -> Option<&'static str> {
        match self {
            Self::GitHub => Some("gh"),
            Self::GitLab => Some("glab"),
            Self::Azure => Some("az"),
            Self::Forgejo if process::use_gt() => Some("gt"),
            Self::Forgejo => Some("tea"),
            Self::Bitbucket => None,
        }
    }

    pub fn unsupported(self, what: &str) -> CoreError {
        CoreError::Unsupported(format!("{} cannot {what} from Orbyn.", self.name()))
    }
}

pub async fn forge_of(cwd: &Path) -> Result<Forge> {
    forge_if_origin(cwd)
        .await?
        .ok_or_else(|| CoreError::Invalid("This project has no origin remote.".into()))
}

/// Aggregate reads can skip a missing origin without running the origin probe twice.
pub async fn forge_if_origin(cwd: &Path) -> Result<Option<Forge>> {
    let Ok(url) = git(cwd, &["remote", "get-url", "origin"]).await else {
        return Ok(None);
    };
    let remote = text(&url);
    if is_custom_forgejo(cwd, &remote).await? {
        return Ok(Some(Forge::Forgejo));
    }
    Ok(Some(Forge::of_remote(&remote)))
}

/// Use the same origin and classification for interactive and Crew operations.
async fn is_custom_forgejo(cwd: &Path, remote: &str) -> Result<bool> {
    Ok(Forge::of_remote(remote) == Forge::GitHub
        && custom_host_candidate(remote)
        && (access::mapped(cwd, remote).await?
            || (process::gt_ready(cwd).await && forgejo::active_login_at(cwd, remote).await?)))
}

fn remote_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/')
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

// Never consult gt for known GitHub hosts or local remotes. For an otherwise
// unknown domain, only a login matching its complete instance URL can opt in.
fn custom_host_candidate(remote: &str) -> bool {
    let url = remote.trim();
    let host = remote_host(url);
    !host.is_empty()
        && !host.contains("github")
        && !host.ends_with(".ghe.com")
        && (url.starts_with("https://")
            || url.starts_with("ssh://")
            || url
                .split_once(':')
                .is_some_and(|(prefix, _)| !prefix.contains('/') && prefix.contains('@')))
}

#[cfg(test)]
mod tests;
