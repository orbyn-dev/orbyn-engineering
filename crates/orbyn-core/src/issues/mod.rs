//! Issue trackers beside the code (docs/issues.md): the list a tracker reports, the connections that read it,
//! a thread's links to issues, a thread started from one, and the person's own issue writes (create, comment and
//! react) through the tracker's own credential, with the edits and state moves built for GitHub, GitLab, Forgejo,
//! Azure DevOps and Linear. Everything a tracker returns is untrusted text and is never fed to an engine except in the framed
//! first message; issue text going in travels as a field value, never as an argument.

mod connect;
mod matching;
mod matching_scoring;
mod matching_signals;
mod read;
mod shared;
mod write;

pub(crate) use orbyn_issues::MAX_LIMIT;
pub use orbyn_issues::{AssigneeFilter, IssueQuery, StateFilter, validate_host};
#[cfg(test)]
pub(crate) use orbyn_issues::{
    Azure, DependencyUpdate, Forgejo, GitLab, IssueEdit, IssueSource, LabelEvent, NewIssue,
    ScopeList, fake_http, github_repo_of_remote,
};
pub(crate) use orbyn_issues::{DependencyFeed, LabelFeed, ProjectReader, display_name};
pub(in crate::issues) use orbyn_issues::{azure, forgejo, github, gitlab, linear};
pub(crate) use shared::desk::IssueDesk;
pub(in crate::issues) use shared::frame;
#[cfg(test)]
pub(in crate::issues) use shared::query;

impl crate::app::Core {
    pub(in crate::issues) fn require_issues_enabled(&self) -> crate::error::Result<()> {
        self.config
            .issues
            .then_some(())
            .ok_or_else(|| crate::error::CoreError::NotFound("issues".into()))
    }

    pub(in crate::issues) fn require_issue_matching_enabled(&self) -> crate::error::Result<()> {
        self.config
            .issue_matching
            .then_some(())
            .ok_or_else(|| crate::error::CoreError::NotFound("issue_matching".into()))
    }

    /// An issue body for an agent tool: the framing markers are removed and the text is cut at
    /// [`frame::MAX_BODY_BYTES`], so the tracker's text can only ever be a JSON string value.
    pub(crate) fn issue_body_for_tool(&self, body: &str) -> String {
        frame::issue_body_for_tool(body)
    }
}

#[cfg(test)]
use {
    crate::app::Core,
    crate::credentials::{CredentialError, Credentials},
    crate::error::{CoreError, Result},
    async_trait::async_trait,
    orbyn_contracts::{
        ConnectTracker, CreateIssue, IssueDetail, IssueStateCategory, IssueSummary, TrackerKind,
    },
    shared::desk::{Listings, credential_error},
    std::collections::BTreeMap,
    std::sync::{Arc, Mutex},
};

#[cfg(test)]
mod matching_replay_tests;
#[cfg(test)]
mod matching_tests;
#[cfg(test)]
mod tests;
