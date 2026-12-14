//! Issue trackers beside the code (docs/issues.md): the list a tracker reports, the connections that read it,
//! a thread's links to issues, a thread started from one, and the person's own issue writes (create, comment and
//! react) through the tracker's own credential, with the edits and state moves built for GitHub, GitLab, Forgejo,
//! Azure DevOps and Linear. Everything a tracker returns is untrusted text and is never fed to an engine except in the framed
//! first message; issue text going in travels as a field value, never as an argument.

mod azure;
mod connect;
#[cfg(test)]
pub(crate) mod fake_http;
mod forgejo;
mod github;
mod gitlab;
mod linear;
mod read;
mod shared;
mod write;

pub use shared::host::validate_host;
pub(crate) use shared::query::MAX_LIMIT;
pub use shared::query::{AssigneeFilter, IssueQuery, StateFilter};
#[cfg(test)]
pub(crate) use {azure::Azure, forgejo::Forgejo, gitlab::GitLab};

pub(crate) use shared::desk::IssueDesk;
#[allow(unused_imports)]
pub(crate) use shared::source::github_repo_of_remote;
pub(crate) use shared::source::{
    DependencyFeed, DependencyUpdate, IssueEdit, IssueSource, LabelEvent, LabelFeed, NewIssue,
    ProjectReader, ScopeList, display_name, possibly_created,
};
pub(in crate::issues) use shared::source::{
    MAX_SCOPE_BYTES, MAX_TEMPLATE_BODY_BYTES, MAX_TEMPLATES,
};
pub(in crate::issues) use shared::{frame, host, query, template};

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
mod contract_matrix;
#[cfg(test)]
mod tests;
