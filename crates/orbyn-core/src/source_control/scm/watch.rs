//! Watching linked pull requests for news: polling, what changed and the comment wake limit.

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::{self, Forge, forge_of};
use crate::store::WatchUpdate;
use orbyn_contracts::{PullCheck, PullWatch};
use std::collections::HashSet;
use std::path::Path;

impl Core {
    /// One pass of the pull request watch. A failure waits for the next pass.
    pub async fn watch_pulls(&self) {
        let threads = match self.store.threads_with_open_pulls() {
            Ok(threads) => threads,
            Err(error) => {
                tracing::warn!(%error, "could not list threads with open pull requests");
                Vec::new()
            }
        };
        for (id, repo) in threads {
            // A repository other than the primary is refreshed as its own scope.
            let primary = match self.store.thread(&id) {
                Ok(thread) => thread.project_id,
                Err(error) => {
                    tracing::warn!(%error, thread = %id, "could not read thread for pull refresh");
                    continue;
                }
            };
            let scope = (primary != repo).then_some(repo);
            if let Err(error) = crate::in_repo(scope, self.refresh_pulls(&id)).await {
                tracing::debug!(%error, "could not refresh a pull request");
            }
        }
        self.observe_steps().await;
        let watches = match self.store.pull_watches(None) {
            Ok(watches) => watches,
            Err(error) => {
                tracing::warn!(%error, "could not list pull watches");
                return;
            }
        };
        for watch in watches {
            if let Err(error) = self.check_watch(&watch).await {
                tracing::debug!(%error, "could not check a watched pull request");
            }
        }
    }

    /// Reads a watched pull request and wakes the thread on news. A read that
    /// fails counts toward the stop rule and never wakes anyone.
    pub(super) async fn check_watch(&self, watch: &crate::store::WatchRow) -> Result<()> {
        let number = watch.number;
        let repo_id = watch.repo_id.clone();
        let thread = self.scm_thread_in(&watch.thread_id, &repo_id).await?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        let last: WatchState = watch
            .snapshot
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let read = read_watch(forge, cwd, number, &last.checks).await;
        let (state, viewer) = match read {
            Ok(read) => read,
            Err(error) => {
                let failures = watch.failures + 1;
                if failures >= MAX_WATCH_FAILURES {
                    self.store
                        .unwatch_pull(&watch.thread_id, &repo_id, number)?;
                } else {
                    self.store.update_watch(
                        &watch.thread_id,
                        &repo_id,
                        number,
                        WatchUpdate::failed(failures),
                    )?;
                }
                return Err(error);
            }
        };
        if state.finished {
            self.store
                .unwatch_pull(&watch.thread_id, &repo_id, number)?;
            self.scm_reads.pull_dropped(&thread.project_id, number);
            return Ok(());
        }
        let (news, comments_only) = watch_news(&last, &state, viewer.as_deref());
        if !news.is_empty() {
            self.scm_reads.pull_dropped(&thread.project_id, number);
        }
        let wakes = if news.is_empty() {
            watch.comment_wakes
        } else if comments_only {
            watch.comment_wakes + 1
        } else {
            0
        };
        self.store.update_watch(
            &watch.thread_id,
            &repo_id,
            number,
            WatchUpdate {
                snapshot: Some(serde_json::to_string(&state)?),
                comment_wakes: wakes,
                failures: 0,
            },
        )?;
        // An in-flight prompt watch may have been stopped or replaced with an
        // observation while the network read was pending.
        if !news.is_empty() && self.store.prompt_watch_current(watch)? {
            let prompt = wake_prompt(number, &repo_id, &thread.cwd, &news);
            self.runs.enqueue(&watch.thread_id, &prompt, &[])?;
        }
        if wakes >= MAX_COMMENT_WAKES {
            self.store
                .unwatch_pull(&watch.thread_id, &repo_id, number)?;
        }
        Ok(())
    }

    /// Starts watching. A pull request watched before keeps what it last reported. The watch is of the repository the
    /// caller's scope names: the thread's primary repository when none does.
    pub fn watch_pull(&self, id: &str, number: u64) -> Result<PullWatch> {
        let thread = self.scm_thread(id)?;
        let lifecycle = thread.lifecycle.as_ref();
        let parked = lifecycle.is_some_and(|l| l.settled_at.is_some() || l.archived_at.is_some());
        if parked {
            return Err(CoreError::Invalid(
                "Unsettle this thread before watching a pull request.".into(),
            ));
        }
        if lifecycle.is_some_and(|l| l.relation.as_deref() == Some("subagent")) {
            return Err(CoreError::Invalid(
                "The thread that delegated this work watches pull requests.".into(),
            ));
        }
        let repo = self.pull_repo(id)?;
        self.store.watch_pull(id, &repo, number)
    }

    /// Stops watching the pull request of the repository the caller's scope names; a watch that is not there is no error,
    /// as before.
    pub fn unwatch_pull(&self, id: &str, number: u64) -> Result<()> {
        self.scoped_thread(id)?;
        let repo = self.pull_repo(id)?;
        self.store.unwatch_pull(id, &repo, number)
    }

    /// The watches of the repository the caller's scope names: the thread's primary repository when none does.
    pub fn thread_watches(&self, id: &str) -> Result<Vec<PullWatch>> {
        self.scoped_thread(id)?;
        let repo = self.pull_repo(id)?;
        Ok(self
            .store
            .pull_watches(Some(id))?
            .into_iter()
            .filter(|row| row.repo_id == repo)
            .map(|row| PullWatch {
                thread_id: row.thread_id,
                repo_id: row.repo_id,
                number: row.number,
                created_at: row.created_at,
            })
            .collect())
    }
}

pub(super) fn wake_prompt(number: u64, repo_id: &str, cwd: &str, news: &[String]) -> String {
    // A queued turn does not inherit the temporary repository scope. Keep its exact target here;
    // JSON quotes arbitrary paths/IDs as data, including embedded newlines and quote characters.
    let context = serde_json::json!({ "id": repo_id, "worktree": cwd });
    format!(
        "Pull request #{number} changed while you were watching it:\nRepository: {context}\n{}",
        news.join("\n")
    )
}

/// Watching ends after this many wakes in a row that bring only comments.
pub(super) const MAX_COMMENT_WAKES: i64 = 10;

/// Watching ends after this many failed reads in a row.
pub(super) const MAX_WATCH_FAILURES: i64 = 8;

/// What a watch compares between passes.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct WatchState {
    pub(super) checks: String,
    pub(super) conflicting: bool,
    /// Comment and review ids, oldest first, with their authors.
    pub(super) comments: Vec<(String, Option<String>)>,
    #[serde(skip)]
    pub(super) finished: bool,
}

fn is_nonfatal_checks_error(error: &CoreError) -> bool {
    match error {
        CoreError::Unsupported(_) | CoreError::PolicyDenied(_) => true,
        CoreError::Git(msg) => {
            let lower = msg.to_ascii_lowercase();
            lower.contains("403")
                || lower.contains("forbidden")
                || lower.contains("denied this request")
                || lower.contains("pipelines are disabled")
        }
        _ => false,
    }
}

pub(super) fn resolve_watch_checks(
    checks: Result<Vec<PullCheck>>,
    prior_checks: &str,
) -> Result<String> {
    match checks {
        Ok(list) => Ok(checks_word(&list)),
        Err(error) if is_nonfatal_checks_error(&error) => {
            tracing::debug!(%error, "pull request checks unavailable; keeping watch active");
            Ok(if prior_checks.is_empty() {
                "unknown".to_owned()
            } else {
                prior_checks.to_owned()
            })
        }
        Err(error) => Err(error),
    }
}

pub(super) async fn read_watch(
    forge: Forge,
    cwd: &Path,
    number: u64,
    prior_checks: &str,
) -> Result<(WatchState, Option<String>)> {
    let (detail, checks, conversation, viewer) = tokio::join!(
        forge::pull_detail(forge, cwd, number),
        forge::pull_checks(forge, cwd, number),
        forge::conversation(forge, cwd, number),
        forge::viewer(forge, cwd),
    );
    let detail = detail?;
    let finished = detail.pull.state != "open";
    let checks = resolve_watch_checks(checks, prior_checks)?;
    let conversation = conversation?;
    let mut comments: Vec<(String, Option<String>)> = conversation
        .comments
        .iter()
        .chain(
            conversation
                .threads
                .iter()
                .flat_map(|thread| &thread.comments),
        )
        .map(|comment| (comment.id.clone(), comment.author.clone()))
        .collect();
    comments.sort();
    Ok((
        WatchState {
            checks,
            conflicting: detail.mergeable.as_deref() == Some("conflicting"),
            comments,
            finished,
        },
        viewer,
    ))
}

pub(super) fn checks_word(checks: &[PullCheck]) -> String {
    if checks.iter().any(|check| check.state == "fail") {
        "fail"
    } else if checks.iter().any(|check| check.state == "pending") {
        "pending"
    } else if checks.is_empty() {
        "none"
    } else {
        "pass"
    }
    .to_owned()
}

/// What changed since the last pass, and whether comments are all of it. Your own
/// comments are not news.
pub(super) fn watch_news(
    last: &WatchState,
    now: &WatchState,
    viewer: Option<&str>,
) -> (Vec<String>, bool) {
    let mut news = Vec::new();
    if now.checks != last.checks {
        match now.checks.as_str() {
            "fail" => news.push("- A check failed.".to_owned()),
            "pass" => news.push("- All checks passed.".to_owned()),
            _ => {}
        }
    }
    if now.conflicting && !last.conflicting {
        news.push("- The branch now conflicts with its base.".to_owned());
    }
    let structural = !news.is_empty();
    let seen: HashSet<&(String, Option<String>)> = last.comments.iter().collect();
    let fresh = now
        .comments
        .iter()
        .filter(|comment| !seen.contains(comment))
        .filter(|(_, author)| author.as_deref() != viewer || viewer.is_none())
        .count();
    if fresh > 0 {
        news.push(format!("- {fresh} new comment(s) or review(s)."));
    }
    (news, !structural)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_news_hashset_preserves_dedup_and_viewer_filter() {
        let last = WatchState {
            checks: "pending".into(),
            conflicting: false,
            comments: vec![("c1".into(), Some("a".into())), ("c2".into(), None)],
            finished: false,
        };
        let now = WatchState {
            checks: "pass".into(),
            conflicting: true,
            comments: vec![
                ("c1".into(), Some("a".into())),
                ("c2".into(), None),
                ("c3".into(), Some("me".into())),
                ("c4".into(), Some("b".into())),
                ("c4".into(), Some("b".into())),
                ("c5".into(), None),
            ],
            finished: false,
        };
        let (news, comments_only) = watch_news(&last, &now, Some("me"));
        assert!(!comments_only);
        assert_eq!(
            news,
            vec![
                "- All checks passed.",
                "- The branch now conflicts with its base.",
                "- 3 new comment(s) or review(s).",
            ]
        );
    }

    #[test]
    fn resolve_watch_checks_handles_denied_and_transport_errors() {
        // Unsupported (e.g. Forgejo without gt) or 403/denied checks must not fail the watch
        // or report fake "none"; first poll yields "unknown", subsequent polls preserve prior state.
        assert_eq!(
            resolve_watch_checks(Err(CoreError::Unsupported("no checks".into())), "").unwrap(),
            "unknown"
        );
        assert_eq!(
            resolve_watch_checks(
                Err(CoreError::Git(
                    "Forgejo denied this request. Check permissions.".into()
                )),
                "pass"
            )
            .unwrap(),
            "pass"
        );
        assert_eq!(
            resolve_watch_checks(
                Err(CoreError::Git("GET pipelines: 403 Forbidden".into())),
                "pass"
            )
            .unwrap(),
            "pass"
        );

        // Preserving prior "pass" prevents a duplicate "All checks passed." wake on recovery.
        let prev = WatchState {
            checks: "pass".into(),
            ..Default::default()
        };
        let during_403 = WatchState {
            checks: resolve_watch_checks(Err(CoreError::Git("403 Forbidden".into())), &prev.checks)
                .unwrap(),
            ..Default::default()
        };
        let recovered = WatchState {
            checks: "pass".into(),
            ..Default::default()
        };
        assert!(watch_news(&prev, &during_403, None).0.is_empty());
        assert!(watch_news(&during_403, &recovered, None).0.is_empty());

        // Genuine transport/server errors must still propagate so failures increment.
        assert!(
            resolve_watch_checks(
                Err(CoreError::Git("glab did not finish in time.".into())),
                "pass"
            )
            .is_err()
        );
        assert!(resolve_watch_checks(Err(CoreError::Git("502 Bad Gateway".into())), "").is_err());
    }
}
