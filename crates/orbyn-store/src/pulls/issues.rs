//! Issue tracker connections and the links between threads and issues (docs/issues.md). A connection never
//! holds a token.

use orbyn_contracts::{IssueKey, IssueRef, TrackerKind};
use rusqlite::params;
use std::collections::BTreeMap;

use crate::Store;
use crate::error::Result;

/// A connection as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackerConnection {
    pub tracker: TrackerKind,
    pub host: Option<String>,
    pub scopes: Vec<String>,
}

pub fn tracker_text(kind: TrackerKind) -> &'static str {
    match kind {
        TrackerKind::Github => "github",
        TrackerKind::Gitlab => "gitlab",
        TrackerKind::AzureDevops => "azure_devops",
        TrackerKind::Forgejo => "forgejo",
        TrackerKind::Linear => "linear",
    }
}

pub fn tracker_of(text: &str) -> Option<TrackerKind> {
    Some(match text {
        "github" => TrackerKind::Github,
        "gitlab" => TrackerKind::Gitlab,
        "azure_devops" => TrackerKind::AzureDevops,
        "forgejo" => TrackerKind::Forgejo,
        "linear" => TrackerKind::Linear,
        _ => return None,
    })
}

impl Store {
    pub fn tracker_connections(&self) -> Result<Vec<TrackerConnection>> {
        let reader = self.reader();
        let mut statement =
            reader.prepare("SELECT tracker, host, scopes FROM issue_trackers ORDER BY tracker")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (tracker, host, scopes) = row?;
            if let Some(tracker) = tracker_of(&tracker) {
                let scopes = serde_json::from_str(&scopes)?;
                out.push(TrackerConnection {
                    tracker,
                    host,
                    scopes,
                });
            }
        }
        Ok(out)
    }

    pub fn put_tracker(&self, connection: &TrackerConnection, now: &str) -> Result<()> {
        let scopes = serde_json::to_string(&connection.scopes)?;
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO issue_trackers (tracker, host, scopes, connected_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(tracker) DO UPDATE SET host = ?2, scopes = ?3",
                params![tracker_text(connection.tracker), connection.host, scopes, now],
            )?;
            Ok(())
        })
    }

    pub fn delete_tracker(&self, tracker: TrackerKind) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM issue_trackers WHERE tracker = ?1",
                params![tracker_text(tracker)],
            )?;
            Ok(())
        })
    }

    /// Adds a link, or refreshes its snapshot when it exists. The thread must exist.
    pub fn put_issue_link(&self, thread_id: &str, issue: &IssueRef, now: &str) -> Result<()> {
        let snapshot = serde_json::to_string(issue)?;
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO issue_links (thread_id, tracker, scope, key, snapshot, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(thread_id, tracker, scope, key) DO UPDATE SET snapshot = ?5",
                params![
                    thread_id,
                    tracker_text(issue.tracker),
                    issue.scope,
                    issue.key,
                    snapshot,
                    now
                ],
            )?;
            Ok(())
        })
    }

    pub fn delete_issue_link(&self, thread_id: &str, issue: &IssueKey) -> Result<()> {
        self.commit(|tx, _| {
            let tracker = tracker_text(issue.tracker);
            tx.execute(
                "DELETE FROM issue_links WHERE thread_id = ?1 AND tracker = ?2 AND scope = ?3 AND key = ?4",
                params![thread_id, tracker, issue.scope, issue.key],
            )?;
            tx.execute(
                "DELETE FROM issue_watches WHERE thread_id = ?1 AND tracker = ?2 AND scope = ?3 AND issue_key = ?4",
                params![thread_id, tracker, issue.scope, issue.key],
            )?;
            Ok(())
        })
    }

    /// Every thread's linked issues, oldest link first.
    pub fn issue_links(&self) -> Result<BTreeMap<String, Vec<IssueRef>>> {
        let reader = self.reader();
        let mut statement = reader
            .prepare("SELECT thread_id, snapshot FROM issue_links ORDER BY created_at, rowid")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out: BTreeMap<String, Vec<IssueRef>> = BTreeMap::new();
        for row in rows {
            let (thread, snapshot) = row?;
            let issue = serde_json::from_str::<IssueRef>(&snapshot)?;
            out.entry(thread).or_default().push(issue);
        }
        Ok(out)
    }

    /// The threads that link `issue`.
    pub fn threads_linking(&self, issue: &IssueKey) -> Result<Vec<String>> {
        let reader = self.reader();
        let mut statement = reader.prepare(
            "SELECT thread_id FROM issue_links WHERE tracker = ?1 AND scope = ?2 AND key = ?3
             ORDER BY created_at, rowid",
        )?;
        let rows = statement.query_map(
            params![tracker_text(issue.tracker), issue.scope, issue.key],
            |row| row.get(0),
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Locally records that `candidate` was dismissed as a related issue for `source`. Zero tracker writes.
    pub fn dismiss_issue_match(&self, source: &IssueKey, candidate: &IssueKey) -> Result<()> {
        let dismissed_at = crate::util::now();
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO issue_match_dismissals (
                     source_tracker, source_scope, source_key,
                     candidate_tracker, candidate_scope, candidate_key,
                     dismissed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(
                     source_tracker, source_scope, source_key,
                     candidate_tracker, candidate_scope, candidate_key
                 ) DO UPDATE SET dismissed_at = ?7",
                params![
                    tracker_text(source.tracker),
                    source.scope,
                    source.key,
                    tracker_text(candidate.tracker),
                    candidate.scope,
                    candidate.key,
                    dismissed_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Removes a local dismissal for `(source, candidate)` if present.
    pub fn undismiss_issue_match(&self, source: &IssueKey, candidate: &IssueKey) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM issue_match_dismissals
                 WHERE source_tracker = ?1 AND source_scope = ?2 AND source_key = ?3
                   AND candidate_tracker = ?4 AND candidate_scope = ?5 AND candidate_key = ?6",
                params![
                    tracker_text(source.tracker),
                    source.scope,
                    source.key,
                    tracker_text(candidate.tracker),
                    candidate.scope,
                    candidate.key,
                ],
            )?;
            Ok(())
        })
    }

    /// Lists all locally dismissed candidate keys for `source`, scoped by full `(tracker, scope, key)`.
    pub fn dismissed_issue_matches(&self, source: &IssueKey) -> Result<Vec<IssueKey>> {
        let reader = self.reader();
        let mut statement = reader.prepare(
            "SELECT candidate_tracker, candidate_scope, candidate_key
             FROM issue_match_dismissals
             WHERE source_tracker = ?1 AND source_scope = ?2 AND source_key = ?3
             ORDER BY dismissed_at, rowid",
        )?;
        let rows = statement.query_map(
            params![tracker_text(source.tracker), source.scope, source.key],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (tracker, scope, key) = row?;
            if let Some(tracker) = tracker_of(&tracker) {
                out.push(IssueKey {
                    tracker,
                    scope,
                    key,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn a_connection_keeps_host_and_scopes_and_is_replaced_in_place() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("t.sqlite3"), "test").unwrap();
        let conn = TrackerConnection {
            tracker: TrackerKind::Gitlab,
            host: Some("https://gitlab.com".into()),
            scopes: vec!["a/b".into()],
        };
        store.put_tracker(&conn, "2026-11-21T00:00:00Z").unwrap();
        store
            .put_tracker(
                &TrackerConnection {
                    scopes: vec!["a/b".into(), "c/d".into()],
                    ..conn.clone()
                },
                "2026-11-21T00:01:00Z",
            )
            .unwrap();
        let all = store.tracker_connections().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].scopes, ["a/b", "c/d"]);
        store.delete_tracker(TrackerKind::Gitlab).unwrap();
        assert!(store.tracker_connections().unwrap().is_empty());
    }

    #[test]
    fn issue_match_dismissals_round_trip_and_isolate_scopes() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("t.sqlite3"), "test").unwrap();
        let source_a = IssueKey {
            tracker: TrackerKind::Github,
            scope: "org/repo-a".into(),
            key: "42".into(),
        };
        let source_b = IssueKey {
            tracker: TrackerKind::Github,
            scope: "org/repo-b".into(),
            key: "42".into(),
        };
        let cand_a = IssueKey {
            tracker: TrackerKind::Github,
            scope: "org/repo-a".into(),
            key: "17".into(),
        };
        let cand_b = IssueKey {
            tracker: TrackerKind::Github,
            scope: "org/repo-b".into(),
            key: "17".into(),
        };
        store.dismiss_issue_match(&source_a, &cand_a).unwrap();
        // Idempotent re-dismiss keeps one row.
        store.dismiss_issue_match(&source_a, &cand_a).unwrap();
        assert_eq!(
            store.dismissed_issue_matches(&source_a).unwrap(),
            vec![cand_a.clone()]
        );
        assert!(store.dismissed_issue_matches(&source_b).unwrap().is_empty());

        store.dismiss_issue_match(&source_b, &cand_b).unwrap();
        store.undismiss_issue_match(&source_a, &cand_a).unwrap();
        assert!(store.dismissed_issue_matches(&source_a).unwrap().is_empty());
        assert_eq!(
            store.dismissed_issue_matches(&source_b).unwrap(),
            vec![cand_b]
        );
    }
}
