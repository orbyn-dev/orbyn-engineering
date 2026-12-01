//! Two small reads for the Repository row's tracker choice: a project's current binding, and the scopes a binding may name.
//! Both answer from stored state or from what `bind_project_issue_tracker` itself accepts, so a listed scope is always one
//! the bind takes.

use super::{Core, CoreError, Result, TrackerConnection, display_name, tracker_of};
use orbyn_contracts::{ProjectIssueBinding, ProjectIssueBindingRead, TrackerKind, TrackerScopes};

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
}
