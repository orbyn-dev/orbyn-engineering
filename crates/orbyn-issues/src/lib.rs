//! Issue trackers beside the code (docs/issues.md): provider readers and writers
//! for GitHub, GitLab, Forgejo, Azure DevOps, and Linear, plus shared framing,
//! host validation, query parsing, template parsing, and request validation.

pub mod azure;
pub mod forgejo;
pub mod github;
pub mod gitlab;
pub mod linear;
pub mod shared;

#[cfg(any(test, feature = "test-support"))]
pub mod fake_http;

#[cfg(test)]
mod contract_matrix;

pub use azure::Azure;
pub use forgejo::Forgejo;
pub use github::GitHub;
pub use gitlab::GitLab;
pub use linear::Linear;
pub use shared::host::validate_host;
pub use shared::query::{
    AssigneeFilter, DEFAULT_LIMIT, IssueQuery, IssueSort, MAX_LIMIT, StateFilter,
};
pub use shared::source::{
    ALL, DependencyFeed, DependencyUpdate, GITLAB_DEFAULT_HOST, IssueEdit, IssueSource,
    LINEAR_TEAMS, LabelEvent, LabelFeed, MAX_CANDIDATES, MAX_SCOPE_BYTES, MAX_TEMPLATE_BODY_BYTES,
    MAX_TEMPLATES, NewIssue, ProjectReader, ScopeList, display_name, github_repo_of_remote,
    possibly_created, scope_of_remote, write_may_have_changed,
};
pub use shared::{frame, host, query, source, template, validate};
