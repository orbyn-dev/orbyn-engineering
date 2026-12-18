use crate::app::Core;
use crate::credentials::CredentialError;
use crate::error::{CoreError, Result};
use crate::issues::shared::desk::credential_error;
use crate::issues::shared::source::{
    ALL, GITLAB_DEFAULT_HOST, IssueSource, MAX_SCOPE_BYTES, display_name,
};
use crate::issues::{azure, forgejo, github, gitlab, linear, validate_host};
use crate::store::{AuditRecord, TrackerConnection, tracker_name, tracker_of};
use orbyn_contracts::{
    ConnectTracker, ProjectIssueTracker, SetProjectIssueTracker, TrackerKind, TrackerRow,
};
use std::sync::{Arc, PoisonError};
#[cfg(test)]
use std::time::Duration;

impl Core {
    pub(super) fn issue_source(&self, kind: TrackerKind) -> Result<Arc<dyn IssueSource>> {
        if let Some(source) = self
            .issues
            .sources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&kind)
        {
            return Ok(source.clone());
        }
        match kind {
            TrackerKind::Github => Ok(Arc::new(github::GitHub {
                cwd: self.config.data_dir.clone(),
            })),
            TrackerKind::Gitlab => self.gitlab_source(),
            TrackerKind::AzureDevops => self.azure_source(),
            TrackerKind::Forgejo => self.forgejo_source(),
            TrackerKind::Linear => self.linear_source(),
        }
    }

    /// The GitLab reader of the stored connection: its https host and the token from the keychain.
    pub(crate) fn gitlab_source(&self) -> Result<Arc<dyn IssueSource>> {
        let not_connected = |why: &str| CoreError::TrackerNotConnected(why.to_owned());
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|c| c.tracker == TrackerKind::Gitlab)
            .ok_or_else(|| not_connected("GitLab is not connected."))?;
        let token = self
            .issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::Gitlab))
            .map_err(|error| match error {
                CredentialError::Unavailable => not_connected("There is no usable keychain here"),
                CredentialError::Blocked => {
                    not_connected("The keychain refused for now. Unlock it and try again.")
                }
                _ => not_connected("The saved GitLab token could not be read."),
            })?
            .ok_or_else(|| not_connected("No token is saved"))?;
        let host = connection.host.as_deref().unwrap_or(GITLAB_DEFAULT_HOST);
        #[cfg(test)]
        if let Some(base) = self.issues.gitlab_test_base() {
            validate_host(host)?;
            return Ok(Arc::new(gitlab::GitLab::for_test(
                &base,
                token.as_str(),
                Duration::from_secs(10),
            )));
        }
        Ok(Arc::new(gitlab::GitLab::new(host, token)?))
    }

    /// The Forgejo reader of the stored connection: its https host and the token from the keychain.
    pub(crate) fn forgejo_source(&self) -> Result<Arc<dyn IssueSource>> {
        let not_connected = |why: &str| CoreError::TrackerNotConnected(why.to_owned());
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|c| c.tracker == TrackerKind::Forgejo)
            .ok_or_else(|| not_connected("Forgejo is not connected."))?;
        let token = self
            .issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::Forgejo))
            .map_err(|error| match error {
                CredentialError::Unavailable => not_connected("There is no usable keychain here"),
                CredentialError::Blocked => {
                    not_connected("The keychain refused for now. Unlock it and try again.")
                }
                _ => not_connected("The saved Forgejo token could not be read."),
            })?
            .ok_or_else(|| not_connected("No token is saved"))?;
        let host = connection
            .host
            .as_deref()
            .ok_or_else(|| not_connected("Forgejo has no host saved."))?;
        #[cfg(test)]
        if let Some(base) = self.issues.forgejo_test_base() {
            validate_host(host)?;
            return Ok(Arc::new(forgejo::Forgejo::for_test(
                &base,
                token.as_str(),
                Duration::from_secs(10),
            )));
        }
        Ok(Arc::new(forgejo::Forgejo::new(host, token)?))
    }

    /// The Azure DevOps reader of the stored connection: its https host and the token from the keychain.
    pub(crate) fn azure_source(&self) -> Result<Arc<dyn IssueSource>> {
        let not_connected = |why: &str| CoreError::TrackerNotConnected(why.to_owned());
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|c| c.tracker == TrackerKind::AzureDevops)
            .ok_or_else(|| not_connected("Azure DevOps is not connected."))?;
        let token = self
            .issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::AzureDevops))
            .map_err(|error| match error {
                CredentialError::Unavailable => not_connected("There is no usable keychain here"),
                CredentialError::Blocked => {
                    not_connected("The keychain refused for now. Unlock it and try again.")
                }
                _ => not_connected("The saved Azure DevOps token could not be read."),
            })?
            .ok_or_else(|| not_connected("No token is saved"))?;
        let host = connection
            .host
            .as_deref()
            .ok_or_else(|| not_connected("Azure DevOps has no host saved."))?;
        #[cfg(test)]
        if let Some(base) = self.issues.azure_test_base() {
            validate_host(host)?;
            return Ok(Arc::new(azure::Azure::for_test(
                &base,
                token.as_str(),
                Duration::from_secs(10),
            )));
        }
        Ok(Arc::new(azure::Azure::new(host, token)?))
    }

    /// The Linear reader of the stored connection: the one endpoint and the token from the keychain.
    pub(crate) fn linear_source(&self) -> Result<Arc<dyn IssueSource>> {
        let not_connected = |why: &str| CoreError::TrackerNotConnected(why.to_owned());
        let connection = self
            .store
            .tracker_connections()?
            .into_iter()
            .find(|c| c.tracker == TrackerKind::Linear)
            .ok_or_else(|| not_connected("Linear is not connected."))?;
        let token = self
            .issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::Linear))
            .map_err(|error| match error {
                CredentialError::Unavailable => not_connected("There is no usable keychain here"),
                CredentialError::Blocked => {
                    not_connected("The keychain refused for now. Unlock it and try again.")
                }
                _ => not_connected("The saved Linear token could not be read."),
            })?
            .ok_or_else(|| not_connected("No token is saved"))?;
        let host = connection
            .host
            .as_deref()
            .ok_or_else(|| not_connected("Linear has no host saved."))?;
        #[cfg(test)]
        if let Some(base) = self.issues.linear_test_base() {
            linear::validate_linear_host(host)?;
            return Ok(Arc::new(linear::Linear::for_test(
                &base,
                token.as_str(),
                Duration::from_secs(10),
            )));
        }
        Ok(Arc::new(linear::Linear::new(host, token)?))
    }

    /// Every tracker, whether it is connected, and why not.
    pub async fn issue_trackers(&self) -> Result<Vec<TrackerRow>> {
        use crate::issues::kernel::{
            ISSUES_TRACKER_STATUS_ADAPTER_KEY, TrackerTokenState as Tok, project_tracker_statuses,
        };
        self.require_issues_enabled()?;
        if !self.kernel_integration_selected(ISSUES_TRACKER_STATUS_ADAPTER_KEY) {
            return self.issue_trackers_original().await;
        }
        let stored = self.store.tracker_connections()?;
        let gh_installed = crate::host::process::resolve("gh").is_some();
        let inputs: Vec<_> = ALL
            .into_iter()
            .map(|tracker| {
                let conn = stored.iter().find(|c| c.tracker == tracker);
                let tok = if tracker == TrackerKind::Github {
                    Tok::Missing
                } else {
                    match self.issues.creds().tracker_saved(tracker_name(tracker)) {
                        Ok(true) => Tok::Saved,
                        Ok(false) => Tok::Missing,
                        Err(CredentialError::Unavailable) => Tok::KeychainUnavailable,
                        Err(_) => Tok::OtherError,
                    }
                };
                (tracker, conn, tok)
            })
            .collect();
        Ok(project_tracker_statuses(&inputs, gh_installed))
    }

    pub(crate) async fn issue_trackers_original(&self) -> Result<Vec<TrackerRow>> {
        let stored = self.store.tracker_connections()?;
        let mut rows = Vec::new();
        for kind in ALL {
            let connection = stored.iter().find(|c| c.tracker == kind);
            let (connected, detail) = match kind {
                TrackerKind::Github => {
                    if crate::host::process::resolve("gh").is_some() {
                        (true, None)
                    } else {
                        (false, Some("gh is not installed".to_owned()))
                    }
                }
                other => match (
                    connection,
                    self.issues.creds().tracker_saved(tracker_name(other)),
                ) {
                    (Some(_), Ok(true)) => (true, None),
                    (Some(_), Ok(false)) => (false, Some("No token is saved".to_owned())),
                    (_, Err(CredentialError::Unavailable)) => {
                        (false, Some("There is no usable keychain here".to_owned()))
                    }
                    _ => (false, None),
                },
            };
            rows.push(TrackerRow {
                tracker: kind,
                connected,
                scope: connection.and_then(|c| c.scopes.first().cloned()),
                host: connection.and_then(|c| c.host.clone()),
                detail,
            });
        }
        Ok(rows)
    }

    /// Connects a tracker. The token goes to the keychain and nowhere else; the host and scope are stored.
    pub async fn connect_issue_tracker(
        &self,
        kind: TrackerKind,
        input: ConnectTracker,
    ) -> Result<TrackerRow> {
        let scope = input
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(scope) = scope
            && (scope.len() > MAX_SCOPE_BYTES || scope.chars().any(char::is_control))
        {
            return Err(CoreError::Invalid(
                "The scope is too long or has control characters.".into(),
            ));
        }
        let host = match kind {
            TrackerKind::Github => {
                if input.host.is_some() || input.token.is_some() {
                    return Err(CoreError::Invalid(
                        "GitHub reads through your own gh: it takes no host or token here.".into(),
                    ));
                }
                if crate::host::process::resolve("gh").is_none() {
                    return Err(CoreError::TrackerNotConnected(
                        "Install gh and sign in to it to read GitHub issues.".into(),
                    ));
                }
                None
            }
            TrackerKind::Linear => {
                if input.host.is_some() {
                    return Err(CoreError::Invalid("Linear has one host.".into()));
                }
                Some("https://api.linear.app".to_owned())
            }
            TrackerKind::Gitlab => Some(validate_host(
                input.host.as_deref().unwrap_or(GITLAB_DEFAULT_HOST),
            )?),
            TrackerKind::AzureDevops | TrackerKind::Forgejo => {
                Some(validate_host(input.host.as_deref().ok_or_else(|| {
                    CoreError::Invalid("This tracker needs a host.".into())
                })?)?)
            }
        };
        if kind == TrackerKind::AzureDevops {
            let host = host
                .as_deref()
                .ok_or_else(|| CoreError::Invalid("This tracker needs a host.".into()))?;
            azure::check_connect_host(host)?;
            if let Some(scope) = scope {
                azure::check_connect_scope(scope)?;
            }
        }
        if kind == TrackerKind::Linear
            && let Some(scope) = scope
        {
            linear::team_key(scope)?;
        }
        if kind != TrackerKind::Github {
            let token = input
                .token
                .as_deref()
                .ok_or_else(|| CoreError::Invalid("This tracker needs a token.".into()))?;
            self.issues
                .creds()
                .tracker_save(tracker_name(kind), token)
                .map_err(credential_error)?;
        }
        let connection = TrackerConnection {
            tracker: kind,
            host,
            scopes: scope.map(str::to_owned).into_iter().collect(),
        };
        self.store.put_tracker(&connection, &crate::util::now())?;
        self.issues.drop_listings();
        self.issues.clear_scopes();
        Ok(self
            .issue_trackers()
            .await?
            .into_iter()
            .find(|row| row.tracker == kind)
            .expect("every tracker has a row"))
    }

    /// Removes the connection and the token.
    pub async fn disconnect_issue_tracker(&self, kind: TrackerKind) -> Result<TrackerRow> {
        if kind != TrackerKind::Github {
            self.issues
                .creds()
                .tracker_remove(tracker_name(kind))
                .map_err(credential_error)?;
        }
        self.store.delete_tracker(kind)?;
        self.issues.drop_listings();
        self.issues.clear_scopes();
        Ok(self
            .issue_trackers()
            .await?
            .into_iter()
            .find(|row| row.tracker == kind)
            .expect("every tracker has a row"))
    }

    /// Binds a project to the connected tracker and scope its issues come from, or unbinds it (docs/issues.md,
    /// "Create, comment, react, templates and project binding"). `Ok(None)` is the unbind. A tracker that is not
    /// connected and a scope outside the connection are `400 invalid_input`; nothing about the connection, the project or
    /// any issue changes. A bind writes one audit row with ids and names only, never a token; unbinding writes none
    /// and answers the same way when there was nothing bound (it is idempotent).
    pub async fn bind_project_issue_tracker(
        &self,
        project_id: &str,
        input: SetProjectIssueTracker,
    ) -> Result<Option<ProjectIssueTracker>> {
        self.store.project(project_id)?;
        let Some(tracker) = input.tracker else {
            if input.scope.is_some() {
                return Err(CoreError::Invalid("An unbind names no scope.".into()));
            }
            self.store.clear_project_issue_tracker(project_id)?;
            return Ok(None);
        };
        let scope = input
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .ok_or_else(|| CoreError::Invalid("A binding needs a scope.".into()))?;
        if scope.len() > MAX_SCOPE_BYTES || scope.chars().any(char::is_control) {
            return Err(CoreError::Invalid(
                "The scope is too long or has control characters.".into(),
            ));
        }
        // A tracker that is not connected is the write route's 400, not the read routes' 409: the binding is refused
        // before anything is stored.
        let connected = self
            .issue_trackers()
            .await?
            .into_iter()
            .find(|row| row.tracker == tracker)
            .is_some_and(|row| row.connected);
        if !connected {
            return Err(CoreError::Invalid(format!(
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
        if !self
            .issue_scopes(&connection)
            .await?
            .iter()
            .any(|known| known == scope)
        {
            return Err(CoreError::Invalid(
                "That scope is not part of this connection.".into(),
            ));
        }
        // The audit row is written before the effect it describes (docs/architecture.md rule 6): an audit failure
        // leaves no binding behind.
        self.store.append_audit(&AuditRecord {
            actor: "user".into(),
            action: "issues.project.bind".into(),
            target: project_id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({
                "project": project_id,
                "tracker": tracker_name(tracker),
                "scope": scope,
            }),
        })?;
        self.store.set_project_issue_tracker(
            project_id,
            tracker_name(tracker),
            scope,
            &crate::util::now(),
        )?;
        // Answer from the row that was stored: the write is what the page reads back.
        let stored = self
            .store
            .project_issue_tracker(project_id)?
            .ok_or_else(|| {
                CoreError::Internal("the issue tracker binding was not stored".into())
            })?;
        let stored_tracker = tracker_of(&stored.tracker)
            .ok_or_else(|| CoreError::Internal("the stored issue tracker is unknown".into()))?;
        Ok(Some(ProjectIssueTracker {
            tracker: stored_tracker,
            scope: stored.scope,
        }))
    }

    pub(super) async fn require_connected(&self, kind: TrackerKind) -> Result<()> {
        let rows = self.issue_trackers().await?;
        match rows.iter().find(|r| r.tracker == kind) {
            Some(row) if row.connected => Ok(()),
            Some(row) => Err(CoreError::TrackerNotConnected(
                row.detail
                    .clone()
                    .unwrap_or_else(|| format!("{} is not connected.", display_name(kind))),
            )),
            None => Err(CoreError::TrackerNotConnected(
                "That tracker is not connected.".into(),
            )),
        }
    }

    /// A scope outside the connection is refused: nothing outside it is read or written.
    pub(super) async fn check_issue_scope(&self, tracker: TrackerKind, scope: &str) -> Result<()> {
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
        if self
            .issue_scopes(&connection)
            .await?
            .iter()
            .any(|s| s == scope)
        {
            Ok(())
        } else {
            Err(CoreError::Invalid(
                "That scope is not part of this connection.".into(),
            ))
        }
    }
}
