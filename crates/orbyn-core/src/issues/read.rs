use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::IssueQuery;
use crate::issues::shared::desk::IssueDesk;
use crate::issues::shared::frame;
use crate::issues::shared::query::{IssueSort, capped_cursors};
use crate::issues::shared::source::{
    DependencyFeed, LINEAR_TEAMS, LabelFeed, MAX_CANDIDATES, MAX_TEMPLATE_BODY_BYTES,
    MAX_TEMPLATES, ProjectReader, ScopeList, scope_of_remote,
};
use crate::store::{TrackerConnection, tracker_name};
use orbyn_contracts::{
    IssueCandidates, IssueCounts, IssueDetail, IssueKey, IssueList, IssueListFailure,
    IssueTemplate, Project, TrackerKind,
};
use std::collections::BTreeMap;
use std::sync::PoisonError;
use std::time::Duration;

impl Core {
    /// The issue reader for one project, or none. A folder Orbyn is not trusted with, a folder that is not a git
    /// checkout, a checkout with no `origin` remote and a project whose tracker is not connected or is on another
    /// host all answer none: a listener reads nothing for them and spends no event. The scope is derived from the
    /// project's own remote exactly as `issue_scopes` derives it, so nothing outside the connection's scopes is read.
    pub(crate) async fn project_issue_reader(
        &self,
        project: &Project,
    ) -> Result<Option<ProjectReader>> {
        if project.scratch || !project.is_git || !project.trusted {
            return Ok(None);
        }
        self.checkout_issue_reader(std::path::Path::new(&project.path))
            .await
    }

    /// Resolves the issue reader for one git checkout path (its `origin` remote matched against
    /// connected trackers). Callers must have already verified folder trust.
    pub(crate) async fn checkout_issue_reader(
        &self,
        root: &std::path::Path,
    ) -> Result<Option<ProjectReader>> {
        let Ok(url) = crate::source_control::git::git(root, &["remote", "get-url", "origin"]).await
        else {
            return Ok(None);
        };
        let remote = crate::source_control::git::text(&url);
        let connections = self.store.tracker_connections()?;
        // Fast path: match the checkout's remote URL against GitHub (if `gh` is available)
        // or stored tracker connections before touching keychain status for unrelated trackers.
        if crate::host::process::resolve("gh").is_some() {
            let gh_conn = connections
                .iter()
                .find(|c| c.tracker == TrackerKind::Github)
                .cloned()
                .unwrap_or(TrackerConnection {
                    tracker: TrackerKind::Github,
                    host: None,
                    scopes: Vec::new(),
                });
            if let Some(scope) =
                scope_of_remote(&gh_conn, &remote).filter(|scope| !scope.is_empty())
            {
                return Ok(Some(ProjectReader {
                    tracker: TrackerKind::Github,
                    scope,
                }));
            }
        }
        for row in self
            .issue_trackers()
            .await?
            .into_iter()
            .filter(|row| row.connected && row.tracker != TrackerKind::Github)
        {
            let connection = connections
                .iter()
                .find(|connection| connection.tracker == row.tracker)
                .cloned()
                .unwrap_or(TrackerConnection {
                    tracker: row.tracker,
                    host: None,
                    scopes: Vec::new(),
                });
            if let Some(scope) =
                scope_of_remote(&connection, &remote).filter(|scope| !scope.is_empty())
            {
                return Ok(Some(ProjectReader {
                    tracker: row.tracker,
                    scope,
                }));
            }
        }
        Ok(None)
    }

    /// One scope's page of issues for a background listener: only the tracker and scope a project's reader named,
    /// so a listener can read no other project's issues. Reads only; the listing's 30-second cache applies.
    pub(crate) async fn scope_issues(
        &self,
        tracker: TrackerKind,
        scope: &str,
        query: &IssueQuery,
    ) -> Result<ScopeList> {
        self.scope_list_inner(tracker, scope, query, true).await
    }

    /// Like [`Self::scope_issues`], for callers that discard `counts` (such as `orbyn_issue_list`)
    /// so trackers like GitHub skip extra Search API count queries.
    pub(crate) async fn scope_issues_without_counts(
        &self,
        tracker: TrackerKind,
        scope: &str,
        query: &IssueQuery,
    ) -> Result<ScopeList> {
        self.scope_list_inner(tracker, scope, query, false).await
    }

    /// What the project's tracker reports about dependency or advisory updates. GitHub answers from its
    /// Dependabot alerts; every other tracker answers [`DependencyFeed::Cannot`], and the listener spends no event.
    pub(crate) async fn tracker_dependency_updates(
        &self,
        tracker: TrackerKind,
        scope: &str,
    ) -> Result<DependencyFeed> {
        self.issue_source(tracker)?.dependency_updates(scope).await
    }

    /// What the project's tracker reports about label events for one stored label. GitHub answers from the
    /// repository's issue events; every other tracker answers [`LabelFeed::Cannot`], and the listener spends no event.
    pub(crate) async fn tracker_label_events(
        &self,
        tracker: TrackerKind,
        scope: &str,
        label: &str,
    ) -> Result<LabelFeed> {
        self.issue_source(tracker)?.label_events(scope, label).await
    }

    /// The scopes a tracker is read in: the scopes the connection names, then for GitHub, GitLab, Azure DevOps
    /// and Forgejo the projects of this machine's git remotes (for the last three only those on the connection's
    /// host); for Linear the teams its key can see when it names none; for the others only the connection's own.
    pub(in crate::issues) async fn issue_scopes(
        &self,
        connection: &TrackerConnection,
    ) -> Result<Vec<String>> {
        let mut scopes = connection.scopes.clone();
        if connection.tracker == TrackerKind::Linear && scopes.is_empty() {
            if let Some(cached) = self.issues.cached_scopes(LINEAR_TEAMS) {
                return Ok(cached);
            }
            let teams = self.issue_source(TrackerKind::Linear)?.scopes().await?;
            self.issues.cache_scopes(LINEAR_TEAMS, teams.clone());
            return Ok(teams);
        }
        if matches!(
            connection.tracker,
            TrackerKind::Github
                | TrackerKind::Gitlab
                | TrackerKind::AzureDevops
                | TrackerKind::Forgejo
        ) {
            for project in self.store.list_projects().unwrap_or_default() {
                if project.scratch || !project.is_git {
                    continue;
                }
                let cwd = std::path::Path::new(&project.path);
                let Ok(url) =
                    crate::source_control::git::git(cwd, &["remote", "get-url", "origin"]).await
                else {
                    continue;
                };
                let remote = crate::source_control::git::text(&url);
                if let Some(path) = scope_of_remote(connection, &remote)
                    && !scopes.contains(&path)
                {
                    scopes.push(path);
                }
            }
        }
        Ok(scopes)
    }

    async fn scope_list(
        &self,
        kind: TrackerKind,
        scope: &str,
        query: &IssueQuery,
    ) -> Result<ScopeList> {
        self.scope_list_inner(kind, scope, query, true).await
    }

    async fn scope_list_inner(
        &self,
        kind: TrackerKind,
        scope: &str,
        query: &IssueQuery,
        include_counts: bool,
    ) -> Result<ScopeList> {
        let id = IssueDesk::list_key(kind, scope, query, include_counts);
        let counted_id = (!include_counts).then(|| IssueDesk::list_key(kind, scope, query, true));
        // The answer is asked for without the lock, so a write can drop this scope while the request is out. The count
        // read here says whether that happened: if it did, the answer is the tracker as it was before the write and it
        // stays out of the cache, so the next listing reads the tracker again instead of serving a page a write undid.
        let dropped = {
            let cache = self
                .issues
                .cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = counted_id
                .as_deref()
                .and_then(|key| cache.get(key))
                .or_else(|| cache.get(&id))
            {
                return Ok(hit);
            }
            cache.dropped
        };
        let source = self.issue_source(kind)?;
        let fresh = tokio::time::timeout(Duration::from_secs(25), async {
            if include_counts {
                source.list(scope, query).await
            } else {
                source.list_without_counts(scope, query).await
            }
        })
        .await
        .map_err(|_| {
            CoreError::TrackerUnavailable("The issue tracker took too long to answer.".into())
        })??;
        self.issues
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put_since(dropped, id, fresh.clone());
        Ok(fresh)
    }

    /// The listing over every connected tracker (or the one asked for), newest update first.
    pub async fn list_issues(&self, query: &IssueQuery) -> Result<IssueList> {
        let rows = self.issue_trackers().await?;
        let stored = self.store.tracker_connections()?;
        let mut jobs = Vec::new();
        for row in rows
            .iter()
            .filter(|r| r.connected && query.tracker.is_none_or(|t| t == r.tracker))
        {
            let connection = stored
                .iter()
                .find(|c| c.tracker == row.tracker)
                .cloned()
                .unwrap_or(TrackerConnection {
                    tracker: row.tracker,
                    host: None,
                    scopes: Vec::new(),
                });
            jobs.push((row.tracker, connection));
        }
        let mut list = IssueList {
            issues: Vec::new(),
            counts: None,
            failed: Vec::new(),
            next_cursors: BTreeMap::new(),
        };
        let mut totals = (0u32, 0u32);
        let mut counted = true;
        let mut any = false;
        for (kind, connection) in jobs {
            let mut scopes = match self.issue_scopes(&connection).await {
                Ok(scopes) => scopes,
                Err(error) => {
                    if matches!(&error, CoreError::Invalid(_)) {
                        return Err(error);
                    }
                    counted = false;
                    list.failed.push(IssueListFailure {
                        tracker: kind,
                        message: error.public_message(),
                    });
                    continue;
                }
            };
            if !query.cursors.is_empty() {
                // Carrying on: only the scopes named in `cursors` are read, one page each.
                scopes.retain(|s| {
                    query
                        .cursors
                        .contains_key(&format!("{} {s}", tracker_name(kind)))
                });
            }
            let answers = futures_util::future::join_all(
                scopes.iter().map(|s| self.scope_list(kind, s, query)),
            )
            .await;
            let mut failed: Option<String> = None;
            for (scope, answer) in scopes.iter().zip(answers) {
                match answer {
                    Ok(page) => {
                        any = true;
                        match page.counts {
                            Some(c) => {
                                totals = (
                                    totals.0.saturating_add(c.open),
                                    totals.1.saturating_add(c.closed),
                                )
                            }
                            None => counted = false,
                        }
                        if let Some(next) = page.next {
                            list.next_cursors
                                .insert(format!("{} {scope}", tracker_name(kind)), next);
                        }
                        list.issues.extend(page.issues);
                    }
                    Err(error) => {
                        if matches!(&error, CoreError::Invalid(_)) {
                            return Err(error);
                        }
                        counted = false;
                        failed = Some(error.public_message());
                    }
                }
            }
            if let Some(message) = failed {
                list.failed.push(IssueListFailure {
                    tracker: kind,
                    message,
                });
            }
        }
        list.issues.sort_by(|a, b| match query.sort {
            IssueSort::Updated => b.updated_at.cmp(&a.updated_at),
            IssueSort::Created => b.created_at.cmp(&a.created_at),
        });
        list.counts = (any && counted).then_some(IssueCounts {
            open: totals.0,
            closed: totals.1,
        });
        list.next_cursors = capped_cursors(std::mem::take(&mut list.next_cursors));
        Ok(list)
    }

    /// The labels and people a picker may offer for one scope (docs/issues.md, "Issue writes and list controls"):
    /// at most 200 of each, `truncated` when the tracker had more, so a missing name is not proof the person is
    /// ineligible. A scope outside the connection is refused as everywhere else.
    pub async fn issue_candidates(
        &self,
        tracker: TrackerKind,
        scope: &str,
    ) -> Result<IssueCandidates> {
        self.require_connected(tracker).await?;
        self.check_issue_scope(tracker, scope).await?;
        let mut candidates = self.editing_source(tracker)?.candidates(scope).await?;
        candidates.truncated |=
            candidates.labels.len() > MAX_CANDIDATES || candidates.assignees.len() > MAX_CANDIDATES;
        candidates.labels.truncate(MAX_CANDIDATES);
        candidates.assignees.truncate(MAX_CANDIDATES);
        Ok(candidates)
    }

    /// The tracker's own issue templates for one scope: a read, at most 50, each body cut to 16 KiB. A tracker
    /// whose API has no template source answers an empty list, never `404`.
    pub async fn issue_templates(
        &self,
        tracker: TrackerKind,
        scope: &str,
    ) -> Result<Vec<IssueTemplate>> {
        self.require_connected(tracker).await?;
        self.check_issue_scope(tracker, scope).await?;
        let mut templates = self.issue_source(tracker)?.templates(scope).await?;
        templates.truncate(MAX_TEMPLATES);
        for template in &mut templates {
            template.body = frame::cut(&template.body, MAX_TEMPLATE_BODY_BYTES).to_owned();
        }
        Ok(templates)
    }

    /// One template of a scope by id, read as cheaply as the tracker allows (GitLab reads only that body). A body is cut
    /// to 16 KiB as in the list.
    pub async fn issue_template(
        &self,
        tracker: TrackerKind,
        scope: &str,
        id: &str,
    ) -> Result<Option<IssueTemplate>> {
        self.require_connected(tracker).await?;
        self.check_issue_scope(tracker, scope).await?;
        let found = self.issue_source(tracker)?.template(scope, id).await?;
        Ok(found.map(|mut template| {
            template.body = frame::cut(&template.body, MAX_TEMPLATE_BODY_BYTES).to_owned();
            template
        }))
    }

    /// One issue with its comments, the pull requests the tracker links and the threads that link it.
    pub async fn issue(&self, key: &IssueKey) -> Result<IssueDetail> {
        self.require_connected(key.tracker).await?;
        self.check_issue_scope(key.tracker, &key.scope).await?;
        let mut detail = self
            .issue_source(key.tracker)?
            .get(&key.scope, &key.key)
            .await?;
        detail.linked_threads = self.store.threads_linking(key)?;
        Ok(detail)
    }
}
