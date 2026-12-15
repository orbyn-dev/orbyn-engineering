//! Stored issue watches and post-run link suggestions (#3259).

use orbyn_contracts::{
    IssueKey, IssueWatch, LinkSuggestionKind, ThreadLinkSuggestion, TrackerKind,
};
use rusqlite::{OptionalExtension, params};

use super::issues::{tracker_of, tracker_text};
use crate::Store;
use crate::error::Result;
use crate::util::now;

/// One stored row from `issue_watches`, including internal cursor state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueWatchRow {
    pub thread_id: String,
    pub tracker: TrackerKind,
    pub scope: String,
    pub key: String,
    pub last_state: Option<String>,
    pub last_comment_count: u32,
    pub last_comment_id: Option<String>,
    pub last_checked_at: Option<String>,
    pub failures: u32,
    pub comment_wakes: u32,
    pub created_at: String,
}

impl From<IssueWatchRow> for IssueWatch {
    fn from(row: IssueWatchRow) -> Self {
        Self {
            thread_id: row.thread_id,
            tracker: row.tracker,
            scope: row.scope,
            key: row.key,
            last_state: row.last_state,
            last_comment_count: row.last_comment_count,
            last_checked_at: row.last_checked_at,
            failures: row.failures,
            comment_wakes: row.comment_wakes,
            created_at: row.created_at,
        }
    }
}

/// Update applied after one issue watch poll pass.
#[derive(Clone, Debug)]
pub struct IssueWatchUpdate {
    pub last_state: Option<String>,
    pub last_comment_count: Option<u32>,
    pub last_comment_id: Option<String>,
    pub last_checked_at: String,
    pub failures: u32,
    pub comment_wakes: Option<u32>,
}

impl IssueWatchUpdate {
    pub fn failed(failures: u32) -> Self {
        Self {
            last_state: None,
            last_comment_count: None,
            last_comment_id: None,
            last_checked_at: now(),
            failures,
            comment_wakes: None,
        }
    }
}

fn suggestion_kind_text(kind: LinkSuggestionKind) -> &'static str {
    match kind {
        LinkSuggestionKind::Pull => "pull",
        LinkSuggestionKind::Issue => "issue",
    }
}

fn suggestion_kind_of(text: &str) -> Option<LinkSuggestionKind> {
    match text {
        "pull" => Some(LinkSuggestionKind::Pull),
        "issue" => Some(LinkSuggestionKind::Issue),
        _ => None,
    }
}

fn map_watch_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<IssueWatchRow>> {
    let tracker_str: String = row.get("tracker")?;
    let Some(tracker) = tracker_of(&tracker_str) else {
        return Ok(None);
    };
    Ok(Some(IssueWatchRow {
        thread_id: row.get("thread_id")?,
        tracker,
        scope: row.get("scope")?,
        key: row.get("issue_key")?,
        last_state: row.get("last_state")?,
        last_comment_count: row.get::<_, i64>("last_comment_count")?.max(0) as u32,
        last_comment_id: row.get("last_comment_id")?,
        last_checked_at: row.get("last_checked_at")?,
        failures: row.get::<_, i64>("failures")?.max(0) as u32,
        comment_wakes: row.get::<_, i64>("comment_wakes")?.max(0) as u32,
        created_at: row.get("created_at")?,
    }))
}

impl Store {
    /// Starts watching an issue for a thread. A watch that already exists keeps its stored cursor.
    pub fn watch_issue(
        &self,
        thread_id: &str,
        key: &IssueKey,
        initial_state: Option<&str>,
        initial_comment_count: u32,
        initial_comment_id: Option<&str>,
    ) -> Result<IssueWatch> {
        let created_at = now();
        let tracker = tracker_text(key.tracker);
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO issue_watches (
                    thread_id, tracker, scope, issue_key,
                    last_state, last_comment_count, last_comment_id,
                    created_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (thread_id, tracker, scope, issue_key) DO NOTHING",
                params![
                    thread_id,
                    tracker,
                    key.scope,
                    key.key,
                    initial_state,
                    i64::from(initial_comment_count),
                    initial_comment_id,
                    created_at
                ],
            )?;
            Ok(())
        })?;
        let conn = self.reader();
        let existing = conn
            .query_row(
                "SELECT * FROM issue_watches
                 WHERE thread_id = ?1 AND tracker = ?2 AND scope = ?3 AND issue_key = ?4",
                params![thread_id, tracker, key.scope, key.key],
                map_watch_row,
            )
            .optional()?
            .flatten();
        Ok(existing.map(Into::into).unwrap_or(IssueWatch {
            thread_id: thread_id.to_owned(),
            tracker: key.tracker,
            scope: key.scope.clone(),
            key: key.key.clone(),
            last_state: initial_state.map(str::to_owned),
            last_comment_count: initial_comment_count,
            last_checked_at: None,
            failures: 0,
            comment_wakes: 0,
            created_at,
        }))
    }

    /// Stops watching an issue for a thread. Missing rows are not an error.
    pub fn unwatch_issue(&self, thread_id: &str, key: &IssueKey) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM issue_watches
                 WHERE thread_id = ?1 AND tracker = ?2 AND scope = ?3 AND issue_key = ?4",
                params![thread_id, tracker_text(key.tracker), key.scope, key.key],
            )?;
            Ok(())
        })
    }

    /// Updates cursor, failure count, and wake count after a poll pass.
    pub fn update_issue_watch(
        &self,
        thread_id: &str,
        key: &IssueKey,
        update: IssueWatchUpdate,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE issue_watches
                 SET last_state = COALESCE(?5, last_state),
                     last_comment_count = COALESCE(?6, last_comment_count),
                     last_comment_id = COALESCE(?7, last_comment_id),
                     last_checked_at = ?8,
                     failures = ?9,
                     comment_wakes = COALESCE(?10, comment_wakes)
                 WHERE thread_id = ?1 AND tracker = ?2 AND scope = ?3 AND issue_key = ?4",
                params![
                    thread_id,
                    tracker_text(key.tracker),
                    key.scope,
                    key.key,
                    update.last_state,
                    update.last_comment_count.map(i64::from),
                    update.last_comment_id,
                    update.last_checked_at,
                    i64::from(update.failures),
                    update.comment_wakes.map(i64::from),
                ],
            )?;
            Ok(())
        })
    }

    /// One thread's issue watches, or all issue watches when `thread_id` is `None`.
    pub fn issue_watches(&self, thread_id: Option<&str>) -> Result<Vec<IssueWatchRow>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT * FROM issue_watches
             WHERE ?1 IS NULL OR thread_id = ?1
             ORDER BY created_at, rowid",
        )?;
        let rows = statement.query_map([thread_id], map_watch_row)?;
        let mut out = Vec::new();
        for row in rows {
            if let Some(watch) = row? {
                out.push(watch);
            }
        }
        Ok(out)
    }

    /// Records a detected link suggestion unless it already exists (including if previously dismissed).
    /// Returns `true` when a new row was inserted.
    pub fn record_link_suggestion(
        &self,
        thread_id: &str,
        kind: LinkSuggestionKind,
        target_key: &str,
        url: &str,
        title: Option<&str>,
        run_id: Option<&str>,
    ) -> Result<bool> {
        let created_at = now();
        let kind_str = suggestion_kind_text(kind);
        self.commit(|tx, _| {
            let changed = tx.execute(
                "INSERT INTO thread_link_suggestions (
                    thread_id, kind, target_key, url, title, run_id, created_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (thread_id, kind, target_key) DO NOTHING",
                params![
                    thread_id, kind_str, target_key, url, title, run_id, created_at
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// Lists active (undismissed) link suggestions for a thread, oldest first.
    pub fn list_link_suggestions(&self, thread_id: &str) -> Result<Vec<ThreadLinkSuggestion>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT kind, target_key, url, title, created_at
             FROM thread_link_suggestions
             WHERE thread_id = ?1 AND dismissed_at IS NULL
             ORDER BY created_at, rowid",
        )?;
        let rows = statement.query_map([thread_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind_str, target_key, url, title, created_at) = row?;
            if let Some(kind) = suggestion_kind_of(&kind_str) {
                out.push(ThreadLinkSuggestion {
                    kind,
                    target_key,
                    url,
                    title,
                    created_at,
                });
            }
        }
        Ok(out)
    }

    /// Marks a link suggestion as dismissed so future runs do not re-suggest it.
    pub fn dismiss_link_suggestion(
        &self,
        thread_id: &str,
        kind: LinkSuggestionKind,
        target_key: &str,
    ) -> Result<()> {
        let dismissed_at = now();
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE thread_link_suggestions
                 SET dismissed_at = COALESCE(dismissed_at, ?4)
                 WHERE thread_id = ?1 AND kind = ?2 AND target_key = ?3",
                params![
                    thread_id,
                    suggestion_kind_text(kind),
                    target_key,
                    dismissed_at
                ],
            )?;
            Ok(())
        })
    }

    /// Removes a link suggestion (called when the PR or issue is explicitly linked).
    pub fn delete_link_suggestion(
        &self,
        thread_id: &str,
        kind: LinkSuggestionKind,
        target_key: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM thread_link_suggestions
                 WHERE thread_id = ?1 AND kind = ?2 AND target_key = ?3",
                params![thread_id, suggestion_kind_text(kind), target_key],
            )?;
            Ok(())
        })
    }

    /// Returns `(number, url)` for all pull requests linked to `thread_id` across all repos.
    pub fn thread_linked_pull_urls(&self, thread_id: &str) -> Result<Vec<(u64, String)>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT number, url FROM thread_pull_requests WHERE thread_id = ?1")?;
        let rows = statement.query_map([thread_id], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
