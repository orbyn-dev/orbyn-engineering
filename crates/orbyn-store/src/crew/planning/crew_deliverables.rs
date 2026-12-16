//! Explicit deliverables selected for a parent conversation (plan P1, design `crew-deliverables`).
//!
//! One row per `(parent_thread_id, path)`: a final file presented with the producing attempt, the
//! candidate revision it was checked against, its sha256 digest and size. Selection is a display
//! choice only; it never verifies anything, and the read model derives verified/changed/missing/
//! moved from recorded facts plus the file on disk.

use rusqlite::{Row, params};

use super::Store;
use crate::error::{CoreError, Result};
use crate::util::now;

/// Most selected deliverables one parent thread may hold. The read model returns at most this many.
pub const DELIVERABLES_LIMIT: usize = 50;
/// Longest workspace-relative path accepted for a deliverable.
pub const DELIVERABLE_PATH_CHARS: usize = 500;

/// A selected final file before it is stored. `selected_at` is filled with the store clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCrewDeliverable<'a> {
    pub parent_thread_id: &'a str,
    pub task_id: &'a str,
    pub attempt_id: &'a str,
    pub path: &'a str,
    pub producing_bot_id: &'a str,
    pub revision: &'a str,
    pub digest: &'a str,
    pub size: u64,
    pub selected_by: &'a str,
}

/// One stored deliverable row, as selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewDeliverable {
    pub parent_thread_id: String,
    pub task_id: String,
    pub attempt_id: String,
    pub path: String,
    pub producing_bot_id: String,
    pub revision: String,
    pub digest: String,
    pub size: u64,
    pub selected_by: String,
    pub selected_at: String,
}

fn row(row: &Row<'_>) -> rusqlite::Result<CrewDeliverable> {
    let size: i64 = row.get("size")?;
    Ok(CrewDeliverable {
        parent_thread_id: row.get("parent_thread_id")?,
        task_id: row.get("task_id")?,
        attempt_id: row.get("attempt_id")?,
        path: row.get("path")?,
        producing_bot_id: row.get("producing_bot_id")?,
        revision: row.get("revision")?,
        digest: row.get("digest")?,
        size: u64::try_from(size).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Integer,
                "negative deliverable size".into(),
            )
        })?,
        selected_by: row.get("selected_by")?,
        selected_at: row.get("selected_at")?,
    })
}

fn checked_digest(digest: &str) -> Result<&str> {
    let digest = digest.trim();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Invalid(
            "A deliverable digest must be a sha256 hex string.".into(),
        ));
    }
    Ok(digest)
}

fn checked_path(path: &str) -> Result<&str> {
    let path = path.trim();
    if path.is_empty() || path.chars().count() > DELIVERABLE_PATH_CHARS {
        return Err(CoreError::Invalid(
            "A deliverable path must be a non-empty workspace-relative path.".into(),
        ));
    }
    Ok(path)
}

impl Store {
    /// Every selected deliverable for one parent thread, oldest selection first (then path).
    pub fn crew_deliverables(&self, parent_thread_id: &str) -> Result<Vec<CrewDeliverable>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT parent_thread_id, task_id, attempt_id, path, producing_bot_id, revision, digest,
                    size, selected_by, selected_at
             FROM crew_deliverables WHERE parent_thread_id = ?1
             ORDER BY selected_at ASC, path ASC LIMIT ?2",
        )?;
        let rows =
            statement.query_map(params![parent_thread_id, DELIVERABLES_LIMIT as i64], row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Selects (or re-selects) one final file for a parent thread. The unique key is
    /// `(parent_thread_id, path)`: re-presenting a path replaces the producing attempt, revision,
    /// digest, size and selector rather than adding a second row. A new path is refused once the
    /// thread holds [`DELIVERABLES_LIMIT`] rows.
    pub fn present_crew_deliverable(
        &self,
        input: NewCrewDeliverable<'_>,
    ) -> Result<CrewDeliverable> {
        let digest = checked_digest(input.digest)?;
        let path = checked_path(input.path)?;
        if input.task_id.trim().is_empty()
            || input.attempt_id.trim().is_empty()
            || input.producing_bot_id.trim().is_empty()
            || input.revision.trim().is_empty()
            || input.selected_by.trim().is_empty()
        {
            return Err(CoreError::Invalid(
                "A deliverable needs a task, attempt, bot, revision and selector.".into(),
            ));
        }
        let selected_at = now();
        self.commit(|tx, _| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crew_deliverables
                 WHERE parent_thread_id = ?1 AND path = ?2)",
                params![input.parent_thread_id, path],
                |row| row.get(0),
            )?;
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM crew_deliverables WHERE parent_thread_id = ?1",
                [input.parent_thread_id],
                |row| row.get(0),
            )?;
            if !exists && count >= DELIVERABLES_LIMIT as i64 {
                return Err(CoreError::Invalid(format!(
                    "At most {DELIVERABLES_LIMIT} deliverables can be presented for one conversation; remove one first."
                )));
            }
            tx.execute(
                "INSERT INTO crew_deliverables
                    (parent_thread_id, task_id, attempt_id, path, producing_bot_id, revision, digest,
                     size, selected_by, selected_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(parent_thread_id, path) DO UPDATE SET
                    task_id = excluded.task_id,
                    attempt_id = excluded.attempt_id,
                    producing_bot_id = excluded.producing_bot_id,
                    revision = excluded.revision,
                    digest = excluded.digest,
                    size = excluded.size,
                    selected_by = excluded.selected_by,
                    selected_at = excluded.selected_at",
                params![
                    input.parent_thread_id,
                    input.task_id,
                    input.attempt_id,
                    path,
                    input.producing_bot_id,
                    input.revision.trim(),
                    digest,
                    i64::try_from(input.size).map_err(|_| {
                        CoreError::Invalid("A deliverable size is too large.".into())
                    })?,
                    input.selected_by,
                    selected_at,
                ],
            )?;
            tx.query_row(
                "SELECT parent_thread_id, task_id, attempt_id, path, producing_bot_id, revision, digest,
                        size, selected_by, selected_at
                 FROM crew_deliverables WHERE parent_thread_id = ?1 AND path = ?2",
                params![input.parent_thread_id, path],
                row,
            )
            .map_err(Into::into)
        })
    }

    /// Removes one presented path. Idempotent: `Ok(false)` when the thread had no row for it.
    pub fn remove_crew_deliverable(&self, parent_thread_id: &str, path: &str) -> Result<bool> {
        let path = checked_path(path)?;
        self.commit(|tx, _| {
            let changed = tx.execute(
                "DELETE FROM crew_deliverables WHERE parent_thread_id = ?1 AND path = ?2",
                params![parent_thread_id, path],
            )?;
            Ok(changed > 0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    const REV: &str = "1111111111111111111111111111111111111111";
    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn input<'a>(thread: &'a str, path: &'a str, digest: &'a str) -> NewCrewDeliverable<'a> {
        NewCrewDeliverable {
            parent_thread_id: thread,
            task_id: "task-1",
            attempt_id: "attempt-1",
            path,
            producing_bot_id: "builder",
            revision: REV,
            digest,
            size: 12,
            selected_by: "person",
        }
    }

    #[test]
    fn round_trip_upsert_remove_and_cap() {
        let f = fixture();
        let thread = f.thread.as_str();
        let first = f
            .store
            .present_crew_deliverable(input(thread, "src/a.ts", DIGEST))
            .unwrap();
        assert_eq!(first.path, "src/a.ts");
        assert_eq!(first.size, 12);
        assert_eq!(first.producing_bot_id, "builder");
        assert_eq!(first.revision, REV);
        assert_eq!(first.selected_by, "person");

        // A second path is kept beside the first, oldest selection first.
        f.store
            .present_crew_deliverable(input(thread, "docs/b.md", DIGEST))
            .unwrap();
        let listed = f.store.crew_deliverables(thread).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["src/a.ts", "docs/b.md"]
        );

        // Re-presenting the same path updates it in place: one row, new digest and selector.
        let other_digest = "b".repeat(64);
        let mut updated = input(thread, "src/a.ts", &other_digest);
        updated.producing_bot_id = "designer";
        updated.selected_by = "chief";
        let updated = f.store.present_crew_deliverable(updated).unwrap();
        assert_eq!(updated.producing_bot_id, "designer");
        assert_eq!(updated.digest, other_digest);
        assert_eq!(updated.selected_by, "chief");
        assert_eq!(f.store.crew_deliverables(thread).unwrap().len(), 2);

        // Only one digest shape is accepted.
        assert!(
            f.store
                .present_crew_deliverable(input(thread, "src/c.ts", "not-a-digest"))
                .is_err()
        );

        // The cap refuses a new path once full; re-presenting an existing path still works.
        for index in 2..DELIVERABLES_LIMIT {
            let path = format!("src/f{index}.ts");
            f.store
                .present_crew_deliverable(input(thread, &path, DIGEST))
                .unwrap();
        }
        assert_eq!(
            f.store.crew_deliverables(thread).unwrap().len(),
            DELIVERABLES_LIMIT
        );
        let refused = f
            .store
            .present_crew_deliverable(input(thread, "src/over.ts", DIGEST));
        assert!(matches!(refused, Err(CoreError::Invalid(_))));
        f.store
            .present_crew_deliverable(input(thread, "docs/b.md", DIGEST))
            .unwrap();

        // Removal is idempotent and scoped to the parent thread.
        assert!(f.store.remove_crew_deliverable(thread, "src/a.ts").unwrap());
        assert!(!f.store.remove_crew_deliverable(thread, "src/a.ts").unwrap());
        assert!(
            !f.store
                .remove_crew_deliverable("another-thread", "src/a.ts")
                .unwrap()
        );
        assert_eq!(
            f.store.crew_deliverables(thread).unwrap().len(),
            DELIVERABLES_LIMIT - 1
        );
    }
}
