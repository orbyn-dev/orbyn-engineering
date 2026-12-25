//! Chunked `IN (...)` batch loaders for Crew Flow, Needs You, and Review status reads.

#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Mutex, OnceLock};

use orbyn_contracts::{Brief, CrewObject, CrewResult, Evidence, Gate, RouteDecision};
use rusqlite::{Row, params_from_iter};

use super::Store;
use super::crew::read_object;
use super::crew_manual_checks::{ManualCheck, ManualCheckState};
use super::crew_review::{CrewFix, CrewReview};
use super::crew_runs::CrewRun;
use crate::error::{CoreError, Result};
use crate::util::primitives::crew_lifecycle::Guard;

/// Maximum bind parameters per `WHERE col IN (...)` SQLite batch query.
pub const SQL_IN_CHUNK: usize = 500;

#[cfg(any(test, feature = "test-support"))]
fn batch_counts() -> std::sync::MutexGuard<'static, HashMap<usize, usize>> {
    static COUNTS: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    COUNTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Store {
    #[cfg(any(test, feature = "test-support"))]
    pub fn reset_batch_query_count(&self) {
        batch_counts().insert(std::ptr::from_ref(self) as usize, 0);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn batch_query_count(&self) -> usize {
        *batch_counts()
            .get(&(std::ptr::from_ref(self) as usize))
            .unwrap_or(&0)
    }

    pub(crate) fn count_batch_query(&self) {
        #[cfg(any(test, feature = "test-support"))]
        {
            *batch_counts()
                .entry(std::ptr::from_ref(self) as usize)
                .or_insert(0) += 1;
        }
    }
}

pub(super) fn dedup_strs(ids: &[String]) -> Vec<&str> {
    let mut unique = Vec::with_capacity(ids.len());
    let mut seen = BTreeSet::new();
    for id in ids {
        if seen.insert(id.as_str()) {
            unique.push(id.as_str());
        }
    }
    unique
}

fn run_chunked(
    store: &Store,
    ids: &[String],
    sql: impl Fn(&str) -> String,
    mut on_row: impl FnMut(&Row<'_>) -> rusqlite::Result<()>,
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let conn = store.reader();
    for chunk in dedup_strs(ids).chunks(SQL_IN_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        store.count_batch_query();
        let mut stmt = conn.prepare(&sql(&marks))?;
        let mut rows = stmt.query(params_from_iter(chunk.iter().copied()))?;
        while let Some(row) = rows.next()? {
            on_row(row)?;
        }
    }
    Ok(())
}

pub(super) fn run_chunked_map<V>(
    store: &Store,
    ids: &[String],
    sql: impl Fn(&str) -> String,
    row_fn: impl Fn(&Row<'_>) -> rusqlite::Result<(String, V)>,
) -> Result<BTreeMap<String, V>> {
    let mut out = BTreeMap::new();
    run_chunked(store, ids, sql, |r| {
        let (k, v) = row_fn(r)?;
        out.insert(k, v);
        Ok(())
    })?;
    Ok(out)
}

pub(super) fn run_chunked_vec<V>(
    store: &Store,
    ids: &[String],
    sql: impl Fn(&str) -> String,
    row_fn: impl Fn(&Row<'_>) -> rusqlite::Result<(String, V)>,
) -> Result<BTreeMap<String, Vec<V>>> {
    let mut out: BTreeMap<String, Vec<V>> = BTreeMap::new();
    run_chunked(store, ids, sql, |r| {
        let (k, v) = row_fn(r)?;
        out.entry(k).or_default().push(v);
        Ok(())
    })?;
    Ok(out)
}

fn run_of_row(r: &Row<'_>) -> rusqlite::Result<CrewRun> {
    let task_id: String = r.get("task_id")?;
    let channel = !task_id.starts_with("sha256:");
    let approach_changed = r.get::<_, i64>("approach_changed")? != 0;
    let guard = Guard {
        streak: r.get("streak")?,
        fingerprint: r.get("fingerprint")?,
        approach_changed,
    };
    Ok(CrewRun {
        task_id,
        lead_thread_id: r.get("lead_thread_id")?,
        member: r.get("member")?,
        worker_thread_id: r.get("worker_thread_id")?,
        worktree: r.get("worktree")?,
        base_commit: r.get("base_commit")?,
        attempts: r.get("attempts")?,
        failures: r.get("failures")?,
        guard,
        last_report_run: r.get("last_report_run")?,
        protected: r.get("protected")?,
        verifying_since: r.get("verifying_since")?,
        index_flags: r.get("index_flags")?,
        resumed_at: r.get("resumed_at")?,
        resume_count: r.get("resume_count")?,
        downtime_secs: r.get("downtime_secs")?,
        channel,
    })
}

fn manual_check_of_row(r: &Row<'_>) -> rusqlite::Result<ManualCheck> {
    let word: String = r.get("state")?;
    let state = match word.as_str() {
        "awaiting" => ManualCheckState::Awaiting,
        "passed" => ManualCheckState::Passed,
        "failed" => ManualCheckState::Failed,
        _ => {
            return Err(rusqlite::Error::InvalidColumnName(format!(
                "a manual check state is {word}"
            )));
        }
    };
    Ok(ManualCheck {
        task_id: r.get("task_id")?,
        check_id: r.get("check_id")?,
        state,
        note: r.get("note")?,
        waiting_unix: r.get("waiting_unix")?,
        decided_unix: r.get("decided_unix")?,
    })
}

macro_rules! crew_object_batch {
    ($fn_name:ident, $table:literal, $variant:ident, $ret:ty) => {
        pub fn $fn_name(&self, task_ids: &[String]) -> Result<BTreeMap<String, Vec<$ret>>> {
            self.crew_objects_by_tasks($table, task_ids, |o| match o {
                CrewObject::$variant(v) => Some(v),
                _ => None,
            })
        }
    };
}

impl Store {
    fn crew_objects_by_tasks<T>(
        &self,
        table: &'static str,
        task_ids: &[String],
        mut extract: impl FnMut(CrewObject) -> Option<T>,
    ) -> Result<BTreeMap<String, Vec<T>>> {
        let raw = run_chunked_vec(
            self,
            task_ids,
            |m| format!("SELECT task_id, body FROM {table} WHERE task_id IN ({m}) ORDER BY rowid"),
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        let mut out = BTreeMap::new();
        for (tid, bodies) in raw {
            let mut items = Vec::with_capacity(bodies.len());
            for body in bodies {
                if let Some(item) = extract(read_object(&body)?) {
                    items.push(item);
                }
            }
            if !items.is_empty() {
                out.insert(tid, items);
            }
        }
        Ok(out)
    }

    crew_object_batch!(crew_evidence_by_tasks, "crew_evidence", Evidence, Evidence);
    crew_object_batch!(crew_gates_by_tasks, "crew_gates", Gate, Gate);
    crew_object_batch!(crew_results_by_tasks, "crew_results", Result, CrewResult);
    crew_object_batch!(
        crew_route_decisions_by_tasks,
        "crew_route_decisions",
        RouteDecision,
        RouteDecision
    );

    pub fn crew_runs_by_tasks(&self, task_ids: &[String]) -> Result<BTreeMap<String, CrewRun>> {
        run_chunked_map(
            self,
            task_ids,
            |m| format!("SELECT * FROM crew_runs WHERE task_id IN ({m})"),
            |r| {
                let run = run_of_row(r)?;
                Ok((run.task_id.clone(), run))
            },
        )
    }

    pub fn crew_briefs_by_tasks(&self, task_ids: &[String]) -> Result<BTreeMap<String, Brief>> {
        let raw = run_chunked_map(
            self,
            task_ids,
            |m| format!("SELECT id, body FROM crew_briefs WHERE id IN ({m})"),
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        raw.into_iter()
            .map(|(id, body)| match read_object(&body)? {
                CrewObject::Brief(brief) => Ok((id, brief)),
                other => Err(CoreError::Internal(format!(
                    "crew_briefs holds a {}",
                    other.type_name()
                ))),
            })
            .collect()
    }

    pub fn crew_fixes_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<CrewFix>>> {
        let q = |m: &str| {
            format!(
                "SELECT finding_id, subject_id, fix_task_id, fingerprint FROM crew_fixes WHERE subject_id IN ({m}) ORDER BY rowid"
            )
        };
        run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get(1)?;
            Ok((
                sid.clone(),
                CrewFix {
                    finding_id: r.get(0)?,
                    subject_id: sid,
                    fix_task_id: r.get(2)?,
                    fingerprint: r.get(3)?,
                },
            ))
        })
    }

    pub fn crew_manual_checks_by_tasks(
        &self,
        task_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<ManualCheck>>> {
        let q = |m: &str| {
            format!(
                "SELECT * FROM crew_manual_checks WHERE task_id IN ({m}) ORDER BY waiting_unix, check_id"
            )
        };
        run_chunked_vec(self, task_ids, q, |r| {
            let c = manual_check_of_row(r)?;
            Ok((c.task_id.clone(), c))
        })
        .map_err(|error| {
            CoreError::Unreadable(format!("a manual check row cannot be read: {error}"))
        })
    }

    pub fn crew_reviews_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<CrewReview>>> {
        let q = |m: &str| {
            format!("SELECT * FROM crew_reviews WHERE subject_id IN ({m}) ORDER BY rowid")
        };
        run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get("subject_id")?;
            Ok((
                sid.clone(),
                CrewReview {
                    task_id: r.get("task_id")?,
                    subject_id: sid,
                    lane: r.get("lane")?,
                    role: r.get("role")?,
                    round: r.get("round")?,
                    commit: r.get("commit_id")?,
                    check_of: r.get("check_of")?,
                },
            ))
        })
    }
}
