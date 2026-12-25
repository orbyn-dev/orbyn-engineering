//! Two small reads for the Repository row's tracker choice: a project's current binding, and the scopes a binding may name.
//! Both answer from stored state or from what `bind_project_issue_tracker` itself accepts, so a listed scope is always one
//! the bind takes.

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::display_name;
use crate::store::{TrackerConnection, tracker_of};
use orbyn_contracts::{
    CreateIssue, ProjectIssueBinding, ProjectIssueBindingRead, TrackerKind, TrackerScopes,
};

/// Scopes returned at most; more is `truncated`.
const SCOPES_CAP: usize = 100;
/// Longest search text read.
const SEARCH_MAX: usize = 64;

impl Core {
    /// The project's binding, with whether its tracker is connected and the connection's host. No tracker is asked: the
    /// binding, the stored connection and the saved-token check are all local. An unknown project is `not_found`.
    pub async fn project_issue_binding(&self, project_id: &str) -> Result<ProjectIssueBindingRead> {
        self.store.project(project_id)?;
        let Some(stored) = self.store.project_issue_tracker(project_id)? else {
            return Ok(ProjectIssueBindingRead { binding: None });
        };
        let Some(tracker) = tracker_of(&stored.tracker) else {
            return Ok(ProjectIssueBindingRead { binding: None });
        };
        let row = self
            .issue_trackers()
            .await?
            .into_iter()
            .find(|row| row.tracker == tracker);
        Ok(ProjectIssueBindingRead {
            binding: Some(ProjectIssueBinding {
                tracker,
                scope: stored.scope,
                host: row.as_ref().and_then(|row| row.host.clone()),
                connected: row.is_some_and(|row| row.connected),
            }),
        })
    }

    /// The scopes this tracker's connection can reach, filtered by `search` (case-insensitive, part of the scope) and capped.
    /// A tracker that is not connected answers like the other read routes. Linear's teams are one cached request; the others
    /// come from the saved connection and the repositories of the person's own projects, so no request is sent for them.
    pub async fn tracker_scopes(
        &self,
        tracker: TrackerKind,
        search: Option<&str>,
    ) -> Result<TrackerScopes> {
        let search = search.map(str::trim).filter(|text| !text.is_empty());
        if let Some(text) = search
            && (text.chars().count() > SEARCH_MAX || text.chars().any(char::is_control))
        {
            return Err(CoreError::Invalid("The search text is not valid.".into()));
        }
        let connected = self
            .issue_trackers()
            .await?
            .into_iter()
            .find(|row| row.tracker == tracker)
            .is_some_and(|row| row.connected);
        if !connected {
            return Err(CoreError::TrackerNotConnected(format!(
                "{} is not connected.",
                display_name(tracker)
            )));
        }
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|connection| connection.tracker == tracker)
            .unwrap_or(TrackerConnection {
                tracker,
                host: None,
                scopes: Vec::new(),
            });
        let needle = search.map(str::to_lowercase);
        let mut scopes: Vec<String> = Vec::new();
        for scope in self.issue_scopes(&connection).await? {
            if needle
                .as_ref()
                .is_some_and(|needle| !scope.to_lowercase().contains(needle))
                || scopes.contains(&scope)
            {
                continue;
            }
            scopes.push(scope);
        }
        let truncated = scopes.len() > SCOPES_CAP;
        scopes.truncate(SCOPES_CAP);
        Ok(TrackerScopes {
            tracker,
            scopes,
            can_list: true,
            truncated,
        })
    }

    /// Resolves the project whose preference governs an issue write: an explicit `project_id`
    /// wins; otherwise, if a single stored project matches `(tracker, scope)` via its tracker
    /// binding or (when unbound for that tracker) its `origin` remote, that project is used;
    /// multiple or zero matches return `None` so callers fall back to the global setting.
    pub(in crate::issues) async fn resolve_issue_project_id(
        &self,
        tracker: TrackerKind,
        scope: &str,
        explicit: Option<&str>,
    ) -> Result<Option<String>> {
        if let Some(id) = explicit.map(str::trim).filter(|id| !id.is_empty()) {
            return Ok(Some(id.to_owned()));
        }
        let projects = self.store.list_projects()?;
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|c| c.tracker == tracker)
            .unwrap_or(TrackerConnection {
                tracker,
                host: None,
                scopes: Vec::new(),
            });
        let mut bound_matches = Vec::new();
        let mut remote_matches = Vec::new();
        for project in projects {
            if project.scratch {
                continue;
            }
            let binding = self.store.project_issue_tracker(&project.id)?;
            if let Some(binding) = &binding
                && tracker_of(&binding.tracker) == Some(tracker)
            {
                if binding.scope == scope {
                    bound_matches.push(project.id);
                }
                continue;
            }
            if !project.is_git {
                continue;
            }
            let cwd = std::path::Path::new(&project.path);
            let Ok(url) =
                crate::source_control::git::git(cwd, &["remote", "get-url", "origin"]).await
            else {
                continue;
            };
            let remote = crate::source_control::git::text(&url);
            if super::source::scope_of_remote(&connection, &remote).as_deref() == Some(scope) {
                remote_matches.push(project.id);
            }
        }
        Ok(match bound_matches.len() {
            1 => bound_matches.into_iter().next(),
            0 if remote_matches.len() == 1 => remote_matches.into_iter().next(),
            _ => None,
        })
    }

    pub(in crate::issues) async fn create_issue_body(&self, input: &CreateIssue) -> Result<String> {
        let mut body = input.body.clone().unwrap_or_default();
        // A template fills a body the person did not send; a body they did send wins. The template's text is the
        // tracker's and as untrusted as any issue text (docs/issues.md, "Issue text is untrusted").
        if let Some(id) = &input.template {
            let template = self
                .issue_template(input.tracker, &input.scope, id)
                .await?
                .ok_or_else(|| CoreError::Invalid("Unknown issue template.".into()))?;
            if input.body.is_none() {
                body = template.body;
            }
        }
        let project_id = self
            .resolve_issue_project_id(input.tracker, &input.scope, input.project_id.as_deref())
            .await?;
        if self.orbyn_coauthor_attribution_enabled(project_id.as_deref()) {
            body = crate::source_control::attribution::append_body_attribution(&body);
        }
        super::validate::checked_body(&body, "The issue body")?;
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    #[tokio::test]
    async fn project_resolution_surfaces_store_errors_instead_of_falling_back_to_global_settings() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE projects")
            .unwrap();
        let result = core
            .resolve_issue_project_id(TrackerKind::Github, "owner/repo", None)
            .await;
        assert!(matches!(result, Err(CoreError::Store(_))));
    }

    #[tokio::test]
    async fn project_resolution_surfaces_tracker_store_errors() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE issue_trackers")
            .unwrap();
        let result = core
            .resolve_issue_project_id(TrackerKind::Github, "owner/repo", None)
            .await;
        assert!(matches!(result, Err(CoreError::Store(_))));
    }
}
