//! Finding issues from what a person typed: a number, words or a pasted issue link. The plain read answers the issues; the
//! detailed read also names each tracker that did not answer while others did, so a partial answer is not read as a complete one.

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::{IssueQuery, StateFilter};
use crate::store::TrackerConnection;
use orbyn_contracts::{IssueFind, IssueKey, IssueListFailure, IssueRef, TrackerKind};

impl Core {
    /// A number, words or a pasted issue link, searched over the connected trackers.
    pub async fn find_issues(&self, input: &str) -> Result<Vec<IssueRef>> {
        Ok(self.find_issues_detailed(input).await?.issues)
    }

    /// The same search, with the trackers that could not be read. A tracker that answered "no such issue" did answer.
    pub async fn find_issues_detailed(&self, input: &str) -> Result<IssueFind> {
        let mut found = IssueFind {
            issues: Vec::new(),
            failed: Vec::new(),
        };
        let input = input.trim();
        if input.is_empty() || input.len() > 300 || input.chars().any(char::is_control) {
            return Ok(found);
        }
        let number = input.trim_start_matches('#');
        if let Some(repo_and_key) = input.strip_prefix("https://github.com/").and_then(|rest| {
            let mut parts = rest.split('/');
            let (owner, repo, kind, key) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            let key = key.split(['?', '#']).next()?.to_owned();
            (kind == "issues").then(|| (format!("{owner}/{repo}"), key))
        }) {
            let key = IssueKey {
                tracker: TrackerKind::Github,
                scope: repo_and_key.0,
                key: repo_and_key.1,
            };
            match self.issue(&key).await {
                Ok(detail) => found.issues.push(Self::issue_ref(&detail.summary)),
                Err(error) => note_failure(&mut found, TrackerKind::Github, &error),
            }
            return Ok(found);
        }
        if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) {
            let stored = self.store.tracker_connections()?;
            for row in self
                .issue_trackers()
                .await?
                .into_iter()
                .filter(|r| r.connected)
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
                let scopes = match self.issue_scopes(&connection).await {
                    Ok(scopes) => scopes,
                    Err(error) => {
                        note_failure(&mut found, row.tracker, &error);
                        continue;
                    }
                };
                for scope in scopes {
                    let key = IssueKey {
                        tracker: row.tracker,
                        scope,
                        key: number.to_owned(),
                    };
                    match self.issue(&key).await {
                        Ok(detail) => found.issues.push(Self::issue_ref(&detail.summary)),
                        Err(error) => note_failure(&mut found, row.tracker, &error),
                    }
                }
            }
            return Ok(found);
        }
        let query = IssueQuery {
            state: StateFilter::All,
            text: input.to_owned(),
            limit: 10,
            ..IssueQuery::default()
        };
        let list = self.list_issues(&query).await?;
        found.issues = list.issues.iter().map(Self::issue_ref).collect();
        found.failed = list.failed;
        Ok(found)
    }
}

/// Records a tracker once, unless its answer was only "there is no such issue", which is an answer.
fn note_failure(found: &mut IssueFind, tracker: TrackerKind, error: &CoreError) {
    if matches!(error, CoreError::NotFound(_)) || found.failed.iter().any(|f| f.tracker == tracker)
    {
        return;
    }
    found.failed.push(IssueListFailure {
        tracker,
        message: error.public_message(),
    });
}
