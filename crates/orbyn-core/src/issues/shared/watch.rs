//! Watching linked issues for news: polling, state/comment detection, and wake caps (#3259).

use orbyn_contracts::{
    IssueDetail, IssueKey, IssueStateCategory, IssueSummary, IssueWatch, LinkSuggestionKind,
    ThreadLinkSuggestion,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{IssueWatchRow, IssueWatchUpdate};
use crate::util::{link_scan::extract_forge_links, now};

/// Watching ends after this many wakes in a row that bring only comments.
pub(crate) const MAX_COMMENT_WAKES: u32 = 10;

/// Watching ends after this many failed reads in a row.
pub(crate) const MAX_WATCH_FAILURES: u32 = 8;

fn state_category_str(category: IssueStateCategory) -> &'static str {
    match category {
        IssueStateCategory::Open => "open",
        IssueStateCategory::Closed => "closed",
    }
}

impl Core {
    /// Starts watching an issue for a thread. Rejects settled, archived, and subagent threads.
    /// Seeds initial state/comment cursor from the tracker (or cached link snapshot when offline)
    /// so the first poll never false-wakes.
    pub async fn watch_issue(&self, thread_id: &str, key: &IssueKey) -> Result<IssueWatch> {
        let thread = self.store.thread(thread_id)?;
        let lifecycle = thread.lifecycle.as_ref();
        let parked = lifecycle.is_some_and(|l| l.settled_at.is_some() || l.archived_at.is_some());
        if parked {
            return Err(CoreError::Invalid(
                "Unsettle this thread before watching an issue.".into(),
            ));
        }
        if lifecycle.is_some_and(|l| l.relation.as_deref() == Some("subagent")) {
            return Err(CoreError::Invalid(
                "The thread that delegated this work watches issues.".into(),
            ));
        }
        let (initial_state, initial_comment_count, initial_comment_id) = match self.issue(key).await
        {
            Ok(detail) => {
                let count = detail
                    .summary
                    .comment_count
                    .max(detail.comments.len() as u32);
                let last_id = detail.comments.last().map(|c| c.id.clone());
                (
                    Some(state_category_str(detail.summary.state.category)),
                    count,
                    last_id,
                )
            }
            Err(_) => {
                let cached_state = self
                    .store
                    .issue_links()
                    .ok()
                    .and_then(|mut map| map.remove(thread_id))
                    .and_then(|refs| {
                        refs.into_iter().find(|r| {
                            r.tracker == key.tracker && r.scope == key.scope && r.key == key.key
                        })
                    })
                    .map(|r| state_category_str(r.state.category));
                (cached_state, 0, None)
            }
        };
        self.store.watch_issue(
            thread_id,
            key,
            initial_state,
            initial_comment_count,
            initial_comment_id.as_deref(),
        )
    }

    /// Stops watching an issue for a thread; a missing watch is not an error.
    pub fn unwatch_issue(&self, thread_id: &str, key: &IssueKey) -> Result<()> {
        self.store.thread(thread_id)?;
        self.store.unwatch_issue(thread_id, key)
    }

    /// Lists all active issue watches on a thread.
    pub fn thread_issue_watches(&self, thread_id: &str) -> Result<Vec<IssueWatch>> {
        use crate::issues::kernel::{IssuesThreadReadInput as In, IssuesThreadState as St};
        self.require_issues_enabled()?;
        let orig = || {
            Ok(St {
                watches: self.thread_issue_watches_original(thread_id)?,
                ..Default::default()
            })
        };
        self.read_issues_thread_state(thread_id, In::Watches, orig)
            .map(|s| s.watches)
    }

    pub(crate) fn thread_issue_watches_original(&self, thread_id: &str) -> Result<Vec<IssueWatch>> {
        self.store.thread(thread_id)?;
        Ok(self
            .store
            .issue_watches(Some(thread_id))?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Lists active (undismissed) link suggestions for a thread.
    pub fn list_link_suggestions(&self, thread_id: &str) -> Result<Vec<ThreadLinkSuggestion>> {
        use crate::issues::kernel::{IssuesThreadReadInput as In, IssuesThreadState as St};
        let orig = || {
            Ok(St {
                suggestions: self.list_link_suggestions_original(thread_id)?,
                ..Default::default()
            })
        };
        self.read_issues_thread_state(thread_id, In::Suggestions, orig)
            .map(|s| s.suggestions)
    }

    pub(crate) fn list_link_suggestions_original(
        &self,
        thread_id: &str,
    ) -> Result<Vec<ThreadLinkSuggestion>> {
        self.store.thread(thread_id)?;
        self.store.list_link_suggestions(thread_id)
    }

    /// Dismisses a link suggestion on a thread so future runs do not re-suggest it.
    pub fn dismiss_link_suggestion(
        &self,
        thread_id: &str,
        kind: LinkSuggestionKind,
        target_key: &str,
    ) -> Result<()> {
        self.store.thread(thread_id)?;
        self.store
            .dismiss_link_suggestion(thread_id, kind, target_key)
    }

    /// Clears any matching link suggestion when an issue is explicitly linked.
    pub(crate) fn clear_issue_link_suggestion(&self, thread_id: &str, summary: &IssueSummary) {
        let canonical = format!("{}#{}", summary.scope, summary.key);
        let _ = self
            .store
            .delete_link_suggestion(thread_id, LinkSuggestionKind::Issue, &canonical);
        for link in extract_forge_links(&summary.url) {
            if link.kind == LinkSuggestionKind::Issue && link.target_key != canonical {
                let _ = self.store.delete_link_suggestion(
                    thread_id,
                    LinkSuggestionKind::Issue,
                    &link.target_key,
                );
            }
        }
    }

    /// One pass of the issue watch loop. A failure waits for the next pass.
    pub async fn watch_issues(&self) {
        let watches = self.store.issue_watches(None).unwrap_or_default();
        for watch in watches {
            if let Err(error) = self.check_issue_watch(&watch, None).await {
                tracing::debug!(%error, "could not check a watched issue");
            }
        }
    }

    /// Reads one watched issue, updates its cursor and cached link snapshot, and wakes the thread
    /// on state changes or new comments (filtering out `viewer`'s own comments when known).
    pub(crate) async fn check_issue_watch(
        &self,
        watch: &IssueWatchRow,
        viewer: Option<&str>,
    ) -> Result<()> {
        let key = IssueKey {
            tracker: watch.tracker,
            scope: watch.scope.clone(),
            key: watch.key.clone(),
        };
        let detail = match self.issue(&key).await {
            Ok(detail) => detail,
            Err(error) => {
                let failures = watch.failures + 1;
                if failures >= MAX_WATCH_FAILURES {
                    self.store.unwatch_issue(&watch.thread_id, &key)?;
                } else {
                    self.store.update_issue_watch(
                        &watch.thread_id,
                        &key,
                        IssueWatchUpdate::failed(failures),
                    )?;
                }
                return Err(error);
            }
        };

        // Keep cached issue link snapshot fresh when the thread links this issue.
        if self
            .store
            .threads_linking(&key)
            .is_ok_and(|threads| threads.iter().any(|id| id == &watch.thread_id))
        {
            let _ = self.store.put_issue_link(
                &watch.thread_id,
                &Self::issue_ref(&detail.summary),
                &now(),
            );
        }

        let now_state = state_category_str(detail.summary.state.category);
        let now_count = detail
            .summary
            .comment_count
            .max(detail.comments.len() as u32);
        let now_last_comment_id = detail.comments.last().map(|c| c.id.clone());

        // If the watch was seeded offline with no initial state, record the baseline without waking.
        let unseeded = watch.last_state.is_none() && watch.last_checked_at.is_none();
        let (news, comments_only) = if unseeded {
            (Vec::new(), false)
        } else {
            diff_issue_watch(watch, &detail, viewer)
        };

        let wakes = if news.is_empty() {
            watch.comment_wakes
        } else if comments_only {
            watch.comment_wakes + 1
        } else {
            0
        };

        self.store.update_issue_watch(
            &watch.thread_id,
            &key,
            IssueWatchUpdate {
                last_state: Some(now_state.to_owned()),
                last_comment_count: Some(now_count),
                last_comment_id: now_last_comment_id,
                last_checked_at: now(),
                failures: 0,
                comment_wakes: Some(wakes),
            },
        )?;

        if !news.is_empty() {
            let prompt = issue_wake_prompt(&detail.summary, &news);
            self.runs.enqueue(&watch.thread_id, &prompt, &[])?;
        }

        if detail.summary.state.category == IssueStateCategory::Closed || wakes >= MAX_COMMENT_WAKES
        {
            self.store.unwatch_issue(&watch.thread_id, &key)?;
        }

        Ok(())
    }
}

/// Computes what changed since `watch`'s last cursor, and whether comments are the only news.
fn diff_issue_watch(
    watch: &IssueWatchRow,
    detail: &IssueDetail,
    viewer: Option<&str>,
) -> (Vec<String>, bool) {
    let mut news = Vec::new();
    let now_state = state_category_str(detail.summary.state.category);
    let state_changed = watch
        .last_state
        .as_deref()
        .is_some_and(|prev| prev != now_state);
    if state_changed {
        let prev = watch.last_state.as_deref().unwrap_or("unknown");
        news.push(format!(
            "- State changed from {prev} to {now_state} ({}).",
            detail.summary.state.name
        ));
    }

    let now_count = detail
        .summary
        .comment_count
        .max(detail.comments.len() as u32);
    let fresh_comments = if !detail.comments.is_empty() {
        let slice = match watch.last_comment_id.as_deref() {
            Some(last_id) => match detail.comments.iter().position(|c| c.id == last_id) {
                Some(idx) => &detail.comments[idx + 1..],
                None if now_count > watch.last_comment_count => {
                    let delta = (now_count - watch.last_comment_count) as usize;
                    let start = detail.comments.len().saturating_sub(delta);
                    &detail.comments[start..]
                }
                None => &[],
            },
            None if now_count > watch.last_comment_count => {
                let delta = (now_count - watch.last_comment_count) as usize;
                let start = detail.comments.len().saturating_sub(delta);
                &detail.comments[start..]
            }
            None => &[],
        };
        slice
            .iter()
            .filter(|comment| {
                viewer.is_none() || comment.author.as_ref().map(|a| a.login.as_str()) != viewer
            })
            .count()
    } else if now_count > watch.last_comment_count {
        (now_count - watch.last_comment_count) as usize
    } else {
        0
    };

    if fresh_comments > 0 {
        news.push(format!("- {fresh_comments} new comment(s)."));
    }

    let comments_only = !state_changed && fresh_comments > 0;
    (news, comments_only)
}

fn issue_wake_prompt(summary: &IssueSummary, news: &[String]) -> String {
    let context = serde_json::json!({
        "tracker": summary.tracker,
        "scope": summary.scope,
        "key": summary.key,
        "display_key": summary.display_key,
        "url": summary.url,
    });
    format!(
        "Issue {} changed while you were watching it:\nIssue: {context}\n{}",
        summary.display_key,
        news.join("\n")
    )
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
