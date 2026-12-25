//! Chunked `IN (...)` batch loaders for Crew Flow, Needs You, and Review status reads.

#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Mutex, OnceLock};

use orbyn_contracts::{Brief, CrewObject, CrewResult, Evidence, Gate, RouteDecision};
use rusqlite::{Row, params_from_iter};
use serde_json::Value;

use super::Store;
use super::crew::{CrewTask, read_object, task_row};
use super::crew_added_lanes::AddedLane;
use super::crew_finding_dismissals::FindingDismissal;
use super::crew_manual_checks::{ManualCheck, ManualCheckState};
use super::crew_merges::{MergeEntry, MergeRecord, merge_row};
use super::crew_review::{CrewFix, CrewReview, FindingRepro, StoredFinding};
use super::crew_review_controls::ReviewControl;
use super::crew_runs::CrewRun;
use crate::error::{CoreError, Result};
use crate::util::primitives::crew_lifecycle::Guard;

/// Maximum bind parameters per `WHERE col IN (...)` SQLite batch query.
pub const SQL_IN_CHUNK: usize = 500;
pub(super) type DeliverySummary = (Option<String>, Option<String>, u32);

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

fn json_col(text: String) -> rusqlite::Result<Value> {
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn json_strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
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
        let q = |m: &str| {
            format!("SELECT task_id, body FROM {table} WHERE task_id IN ({m}) ORDER BY rowid")
        };
        let raw = run_chunked_vec(self, task_ids, q, |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = BTreeMap::new();
        for (tid, bodies) in raw {
            let items: Vec<T> = bodies
                .into_iter()
                .filter_map(|b| read_object(&b).map(&mut extract).transpose())
                .collect::<Result<_>>()?;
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

    pub fn crew_tasks_by_ids(&self, task_ids: &[String]) -> Result<BTreeMap<String, CrewTask>> {
        let q = |m: &str| format!("SELECT * FROM crew_tasks WHERE id IN ({m})");
        run_chunked_map(self, task_ids, q, |r| {
            let t = task_row(r)?;
            Ok((t.id.clone(), t))
        })
    }

    pub fn crew_merge_entries_by_tasks(
        &self,
        task_ids: &[String],
    ) -> Result<BTreeMap<String, MergeEntry>> {
        run_chunked_map(
            self,
            task_ids,
            |m| format!("SELECT * FROM crew_merge_queue WHERE task_id IN ({m})"),
            |r| {
                let task_id: String = r.get("task_id")?;
                Ok((
                    task_id.clone(),
                    MergeEntry {
                        task_id,
                        crew_id: r.get("crew_id")?,
                        repo: r.get("repo")?,
                        branch: r.get("branch")?,
                        candidate: r.get("candidate")?,
                        state: r.get("state")?,
                        risk: r.get("risk")?,
                        reasons: json_col(r.get("reasons")?)?,
                        areas: json_strings(&json_col(r.get("areas")?)?),
                        samples: json_strings(&json_col(r.get("samples")?)?),
                        engine: r.get("engine")?,
                        files: r.get("files")?,
                        lines: r.get("lines")?,
                        mode: r.get("mode")?,
                        note: r.get("note")?,
                        released: r.get::<_, i64>("released")? == 1,
                        queued_unix: r.get("queued_unix")?,
                    },
                ))
            },
        )
    }

    pub fn crew_merges_by_tasks(
        &self,
        task_ids: &[String],
    ) -> Result<BTreeMap<String, MergeRecord>> {
        let q = |m: &str| format!("SELECT * FROM crew_merges WHERE task_id IN ({m})");
        run_chunked_map(self, task_ids, q, |r| {
            let m = merge_row(r)?;
            Ok((m.task_id.clone(), m))
        })
    }

    pub fn existing_background_runs_by_ids(&self, ids: &[String]) -> Result<BTreeSet<String>> {
        let q = |m: &str| format!("SELECT id FROM crew_background_runs WHERE id IN ({m})");
        Ok(
            run_chunked_map(self, ids, q, |r| Ok((r.get::<_, String>(0)?, ())))?
                .into_keys()
                .collect(),
        )
    }

    pub fn crew_review_controls_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<ReviewControl>>> {
        let q = |m: &str| {
            format!("SELECT * FROM crew_review_controls WHERE subject_id IN ({m}) ORDER BY rowid")
        };
        run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get("subject_id")?;
            let row = ReviewControl {
                id: r.get("id")?,
                subject_id: sid.clone(),
                lane: r.get("lane")?,
                commit: r.get("commit_id")?,
                round: r.get("round")?,
                kind: r.get("kind")?,
                state: r.get("state")?,
                engine: r.get("engine")?,
                model: r.get("model")?,
                actor: r.get("actor")?,
                reason: r.get("reason")?,
                expires_unix: r.get("expires_unix")?,
            };
            Ok((sid, row))
        })
    }

    pub fn crew_added_lanes_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<AddedLane>>> {
        let q = |m: &str| {
            format!(
                "SELECT * FROM crew_added_lanes WHERE subject_id IN ({m}) ORDER BY created_unix, rowid"
            )
        };
        run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get("subject_id")?;
            let row = AddedLane {
                id: r.get("id")?,
                subject_id: sid.clone(),
                lane: r.get("lane")?,
                instructions: r.get("instructions")?,
                requested_engine: r.get("requested_engine")?,
                requested_tier: r.get("requested_tier")?,
                when_mode: r.get("when_mode")?,
                after_pass: r.get::<_, i64>("after_pass")? == 1,
                lane_task_id: r.get("lane_task_id")?,
                state: r.get("state")?,
                actor: r.get("actor")?,
                created_unix: r.get("created_unix")?,
                updated_unix: r.get("updated_unix")?,
            };
            Ok((sid, row))
        })
    }

    pub fn crew_findings_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<StoredFinding>>> {
        type RowF = (String, String, String, String, u32, String);
        let q = |m: &str| {
            format!(
                "SELECT body, task_id, subject_id, lane, round, fingerprint FROM crew_findings WHERE subject_id IN ({m}) ORDER BY rowid"
            )
        };
        let raw: BTreeMap<String, Vec<RowF>> = run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get(2)?;
            Ok((
                sid.clone(),
                (r.get(0)?, r.get(1)?, sid, r.get(3)?, r.get(4)?, r.get(5)?),
            ))
        })?;
        raw.into_iter()
            .map(|(sid, rows)| {
                let list =
                    rows.into_iter()
                        .map(|(body, task_id, subject_id, lane, round, fingerprint)| {
                            match read_object(&body)? {
                                CrewObject::Finding(finding) => Ok(StoredFinding {
                                    finding,
                                    task_id,
                                    subject_id,
                                    lane,
                                    round,
                                    fingerprint,
                                }),
                                other => Err(CoreError::Internal(format!(
                                    "crew_findings holds a {}",
                                    other.type_name()
                                ))),
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                Ok((sid, list))
            })
            .collect()
    }

    pub fn crew_finding_dismissals_by_tasks(
        &self,
        subject_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<FindingDismissal>>> {
        let q = |m: &str| {
            format!(
                "SELECT * FROM crew_finding_dismissals WHERE subject_id IN ({m}) ORDER BY rowid"
            )
        };
        run_chunked_vec(self, subject_ids, q, |r| {
            let sid: String = r.get("subject_id")?;
            let row = FindingDismissal {
                finding_id: r.get("finding_id")?,
                subject_id: sid.clone(),
                lane: r.get("lane")?,
                actor: r.get("actor")?,
                reason: r.get("reason")?,
                created_unix: r.get("created_unix")?,
            };
            Ok((sid, row))
        })
    }

    pub fn crew_finding_repros_by_findings(
        &self,
        finding_ids: &[String],
    ) -> Result<BTreeMap<String, FindingRepro>> {
        let q = |m: &str| {
            format!(
                "SELECT finding_id, subject_id, repro FROM crew_finding_repros WHERE finding_id IN ({m})"
            )
        };
        run_chunked_map(self, finding_ids, q, |r| {
            let fid: String = r.get(0)?;
            Ok((
                fid.clone(),
                FindingRepro {
                    finding_id: fid,
                    subject_id: r.get(1)?,
                    repro: r.get(2)?,
                },
            ))
        })
    }

    pub(super) fn crew_message_meta_by_rowids(
        &self,
        rowids: &[i64],
    ) -> Result<BTreeMap<i64, (String, Option<String>)>> {
        let mut out = BTreeMap::new();
        let unique: Vec<i64> = rowids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if unique.is_empty() {
            return Ok(out);
        }
        let conn = self.reader();
        for chunk in unique.chunks(SQL_IN_CHUNK) {
            let m = vec!["?"; chunk.len()].join(",");
            self.count_batch_query();
            let mut stmt = conn.prepare(&format!("SELECT rowid, id, json_extract(body, '$.created_at') FROM crew_messages WHERE rowid IN ({m})"))?;
            let mut rows = stmt.query(params_from_iter(chunk.iter().copied()))?;
            while let Some(r) = rows.next()? {
                out.insert(r.get(0)?, (r.get(1)?, r.get(2)?));
            }
        }
        Ok(out)
    }

    /// Returns `(mode, delivered_at, distinct_recipients)` per message id, mirroring SQLite `MAX(id)` delivery rules.
    pub(super) fn crew_delivery_summaries(
        &self,
        msg_ids: &[String],
    ) -> Result<BTreeMap<String, DeliverySummary>> {
        type RowD = (String, String, String);
        let q = |m: &str| {
            format!(
                "SELECT message_id, recipient, mode, at FROM crew_deliveries WHERE message_id IN ({m}) ORDER BY id ASC"
            )
        };
        let by_msg: BTreeMap<String, Vec<RowD>> = run_chunked_vec(self, msg_ids, q, |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
        })?;
        Ok(by_msg
            .into_iter()
            .map(|(mid, rows)| {
                let mut latest: BTreeMap<String, (String, String)> = BTreeMap::new();
                for (rec, mode, at) in rows {
                    latest.insert(rec, (mode, at));
                }
                let recs = u32::try_from(latest.len()).unwrap_or(u32::MAX);
                let first = latest.values().next().map(|(m, _)| m.as_str());
                let agreed = first.filter(|fm| latest.values().all(|(m, _)| m.as_str() == *fm));
                let at = agreed.and_then(|_| latest.values().map(|(_, a)| a.clone()).max());
                (mid, (agreed.map(str::to_owned), at, recs))
            })
            .collect())
    }
}
