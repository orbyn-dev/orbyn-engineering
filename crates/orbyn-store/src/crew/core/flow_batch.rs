//! Read only the facts used by a Crew projection. Keep every task's append order,
//! including its latest fix, independently of the order in which ids were supplied.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{Brief, CrewObject, CrewResult, Evidence, Gate, RouteDecision};
use rusqlite::{Connection, Row};

use super::{
    AddedLane, CrewFix, CrewReview, CrewRun, CrewTask, FindingDismissal, MergeEntry, MergeRecord,
    ReviewControl, Store, StoredFinding, crew, crew_added_lanes, crew_finding_dismissals,
    crew_merges, crew_review, crew_review_controls, crew_runs, read_object,
};
use crate::error::{CoreError, Result};

const SQL_IN_CHUNK: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CrewRead {
    Board,
    List,
    Review,
    Map,
    NeedsYou,
    Refusals,
    Results,
}

/// Never includes answer keys or repro contents. Review only needs the existence of a repro.
#[derive(Default)]
pub struct CrewTaskData {
    pub task: Option<CrewTask>,
    pub run: Option<CrewRun>,
    pub background: bool,
    pub brief: Option<Brief>,
    pub routes: Vec<RouteDecision>,
    pub evidence: Vec<Evidence>,
    pub gates: Vec<Gate>,
    pub results: Vec<CrewResult>,
    pub fixes: Vec<(CrewFix, Option<String>)>,
    pub manual_waiting: bool,
    pub entry: Option<MergeEntry>,
    pub record: Option<MergeRecord>,
    pub reviews: Vec<CrewReview>,
    pub controls: Vec<ReviewControl>,
    pub added_lanes: Vec<AddedLane>,
    pub findings: Vec<StoredFinding>,
    pub repros: HashSet<String>,
    pub dismissals: Vec<FindingDismissal>,
}

#[derive(Default)]
pub struct CrewFlowBatch {
    rows: HashMap<String, Box<CrewTaskData>>,
}

impl CrewFlowBatch {
    pub fn get(&self, id: &str) -> Result<&CrewTaskData> {
        self.rows
            .get(id)
            .map(Box::as_ref)
            .ok_or_else(|| CoreError::Internal("missing task in Crew projection".into()))
    }

    fn row(&mut self, id: String) -> &mut CrewTaskData {
        self.rows.entry(id).or_default()
    }

    fn reviews(&mut self, batch: &Chunk<'_>) -> Result<()> {
        batch.each("SELECT * FROM crew_reviews WHERE subject_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid", |r| {
            let review = crew_review::review_row(r)?;
            self.row(review.subject_id.clone()).reviews.push(review);
            Ok(())
        })?;
        batch.each("SELECT * FROM crew_review_controls WHERE subject_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid", |r| {
            let control = crew_review_controls::row(r)?;
            self.row(control.subject_id.clone()).controls.push(control);
            Ok(())
        })?;
        batch.each("SELECT * FROM crew_added_lanes WHERE subject_id IN (SELECT value FROM json_each(?1)) ORDER BY created_unix, rowid", |r| {
            let lane = crew_added_lanes::row(r)?;
            self.row(lane.subject_id.clone()).added_lanes.push(lane);
            Ok(())
        })?;
        batch.each(
            "SELECT f.*, p.finding_id IS NOT NULL AS proven FROM crew_findings f
                     LEFT JOIN crew_finding_repros p ON p.finding_id = f.id
                     WHERE f.subject_id IN (SELECT value FROM json_each(?1)) ORDER BY f.rowid",
            |r| {
                let finding = crew_review::stored(crew_review::finding_of(r)?)?;
                let data = self.row(finding.subject_id.clone());
                if r.get("proven")? {
                    data.repros.insert(finding.finding.id.as_str().to_owned());
                }
                data.findings.push(finding);
                Ok(())
            },
        )?;
        batch.each("SELECT * FROM crew_finding_dismissals WHERE subject_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid", |r| {
            let dismissal = crew_finding_dismissals::row(r)?;
            self.row(dismissal.subject_id.clone()).dismissals.push(dismissal);
            Ok(())
        })
    }

    fn merges(&mut self, batch: &Chunk<'_>) -> Result<()> {
        batch.each(
            "SELECT * FROM crew_merge_queue WHERE task_id IN (SELECT value FROM json_each(?1))",
            |r| {
                let entry = crew_merges::entry_row(r)?;
                let id = entry.task_id.clone();
                self.row(id).entry = Some(entry);
                Ok(())
            },
        )?;
        batch.each(
            "SELECT * FROM crew_merges WHERE task_id IN (SELECT value FROM json_each(?1))",
            |r| {
                let record = crew_merges::merge_row(r)?;
                let id = record.task_id.clone();
                self.row(id).record = Some(record);
                Ok(())
            },
        )
    }

    fn tasks(&mut self, batch: &Chunk<'_>, view: CrewRead) -> Result<()> {
        use CrewRead::*;
        if matches!(view, Board | Map | NeedsYou) {
            // These views already own the work task. Avoid parsing a second copy.
            batch.each(
                "SELECT r.*, b.id IS NOT NULL AS background FROM crew_runs r
                 LEFT JOIN crew_background_runs b ON b.id = r.lead_thread_id
                 WHERE r.task_id IN (SELECT value FROM json_each(?1))",
                |r| {
                    let run = crew_runs::run_row(r)?;
                    let data = self.row(run.task_id.clone());
                    data.background = r.get("background")?;
                    data.run = Some(run);
                    Ok(())
                },
            )?;
        } else if matches!(view, List | Review) {
            batch.each(
                "SELECT t.*, r.*, b.id IS NOT NULL AS background
                         FROM crew_tasks t LEFT JOIN crew_runs r ON r.task_id=t.id
                         LEFT JOIN crew_background_runs b ON b.id=r.lead_thread_id
                         WHERE t.id IN (SELECT value FROM json_each(?1))",
                |r| {
                    let task = crew::task_row(r)?;
                    let data = self.row(task.id.clone());
                    data.task = Some(task);
                    data.background = r.get("background")?;
                    if r.get::<_, Option<String>>("task_id")?.is_some() {
                        data.run = Some(crew_runs::run_row(r)?);
                    }
                    Ok(())
                },
            )?;
        }

        // A single statement retrieves the relevant object streams, in append order
        // within each table. Decode through the same protocol verifier as single reads.
        let mut streams = Vec::new();
        if !matches!(view, Review | Results) {
            streams.push("SELECT id, body, rowid, 'brief' FROM crew_briefs WHERE id IN (SELECT value FROM json_each(?1))");
        }
        if !matches!(view, NeedsYou | Results) {
            streams.push("SELECT task_id, body, rowid, 'route' FROM crew_route_decisions WHERE task_id IN (SELECT value FROM json_each(?1))");
        }
        if matches!(view, Board | List | Review | NeedsYou) {
            streams.push("SELECT task_id, body, rowid, 'gate' FROM crew_gates WHERE task_id IN (SELECT value FROM json_each(?1))");
            streams.push("SELECT task_id, body, rowid, 'evidence' FROM crew_evidence WHERE task_id IN (SELECT value FROM json_each(?1))");
        }
        if view == Board {
            streams.push("SELECT task_id, body, rowid, 'result' FROM crew_results WHERE state = 'needs_person' AND task_id IN (SELECT value FROM json_each(?1))");
        } else if view != Refusals {
            streams.push("SELECT task_id, body, rowid, 'result' FROM crew_results WHERE task_id IN (SELECT value FROM json_each(?1))");
        }
        batch.each(
            &format!("{} ORDER BY 3", streams.join(" UNION ALL ")),
            |r| {
                let data = self.row(r.get(0)?);
                let kind: String = r.get(3)?;
                match (kind.as_str(), read_object(&r.get::<_, String>(1)?)?) {
                    ("brief", CrewObject::Brief(b)) => data.brief = Some(b),
                    ("route", CrewObject::RouteDecision(d)) => data.routes.push(d),
                    ("gate", CrewObject::Gate(g)) => data.gates.push(g),
                    ("evidence", CrewObject::Evidence(e)) => data.evidence.push(e),
                    ("result", CrewObject::Result(r)) => data.results.push(r),
                    ("brief", other) => {
                        return Err(CoreError::Internal(format!(
                            "crew_briefs holds a {}",
                            other.type_name()
                        )));
                    }
                    _ => {}
                }
                Ok(())
            },
        )
    }
}

struct Chunk<'a> {
    conn: &'a Connection,
    ids: String,
}

impl Chunk<'_> {
    fn each(&self, sql: &str, mut f: impl FnMut(&Row<'_>) -> Result<()>) -> Result<()> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query([&self.ids])?;
        while let Some(row) = rows.next()? {
            f(row)?;
        }
        Ok(())
    }
}

impl Store {
    /// Same membership and order as crew_tasks_in_crew, without loading run
    /// metadata or the worker's protected-file list into the redaction path.
    pub fn crew_scrub_task_ids(&self, crew_id: &str) -> Result<Vec<String>> {
        let reader = self.reader();
        let mut stmt = reader.prepare_cached(
            "SELECT t.id FROM crew_tasks t JOIN crew_runs r ON r.task_id=t.id
             WHERE t.crew_id=?1 ORDER BY t.created_at, t.rowid",
        )?;
        Ok(stmt
            .query_map([crew_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Repro text is restricted to the redaction and verification paths, never the Flow batch.
    pub fn crew_repros_of_tasks(&self, ids: &[String]) -> Result<HashMap<String, Vec<String>>> {
        let conn = self.reader();
        let mut repros: HashMap<String, Vec<String>> = HashMap::new();
        for ids in ids.chunks(SQL_IN_CHUNK) {
            let batch = Chunk {
                conn: &conn,
                ids: serde_json::to_string(ids)?,
            };
            batch.each("SELECT subject_id,repro FROM crew_finding_repros WHERE subject_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid",|r| {
                repros.entry(r.get(0)?).or_default().push(r.get(1)?);
                Ok(())
            })?;
        }
        Ok(repros)
    }

    pub fn crew_flow_batch<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
        view: CrewRead,
    ) -> Result<CrewFlowBatch> {
        use CrewRead::*;
        let ids = ids.into_iter();
        let mut out = CrewFlowBatch {
            rows: HashMap::with_capacity(ids.size_hint().0),
        };
        let mut subjects = Vec::with_capacity(ids.size_hint().0);
        for id in ids {
            if let std::collections::hash_map::Entry::Vacant(entry) = out.rows.entry(id.to_owned())
            {
                entry.insert(Box::default());
                subjects.push(id);
            }
        }
        if subjects.is_empty() {
            return Ok(out);
        }
        let conn = self.reader();
        let tx = conn.unchecked_transaction()?;
        let mut chunks = Vec::new();
        for ids in subjects.chunks(SQL_IN_CHUNK) {
            let batch = Chunk {
                conn: &tx,
                ids: serde_json::to_string(ids)?,
            };
            if matches!(view, Board | List | Review | Map | NeedsYou) {
                batch.each("SELECT f.*, t.state FROM crew_fixes f LEFT JOIN crew_tasks t ON t.id=f.fix_task_id
                             WHERE f.subject_id IN (SELECT value FROM json_each(?1)) ORDER BY f.rowid", |r| {
                    let fix = CrewFix {
                        finding_id: r.get("finding_id")?,
                        subject_id: r.get("subject_id")?,
                        fix_task_id: r.get("fix_task_id")?,
                        fingerprint: r.get("fingerprint")?,
                    };
                    out.row(fix.subject_id.clone()).fixes.push((fix,r.get("state")?));
                    Ok(())
                })?;
            }
            if matches!(view, Board | List) {
                out.merges(&batch)?;
            }
            if matches!(view, List | Review) {
                out.reviews(&batch)?;
            }
            if view == NeedsYou {
                batch.each("SELECT DISTINCT task_id FROM crew_manual_checks WHERE task_id IN (SELECT value FROM json_each(?1)) AND state='awaiting'", |r| {
                    out.row(r.get(0)?).manual_waiting = true;
                    Ok(())
                })?;
            }
            chunks.push(batch);
        }
        // Expand only the latest fix for its build checks. Every review lane
        // needs its own result, run and evidence for the derived lane gate.
        let mut related = Vec::new();
        for data in out.rows.values() {
            related.extend(data.reviews.iter().map(|r| r.task_id.clone()));
            if matches!(view, Board | List)
                && let Some((fix, _)) = data.fixes.last()
            {
                related.push(fix.fix_task_id.clone());
            }
        }
        let extra: Vec<_> = related
            .iter()
            .filter_map(|id| {
                if let std::collections::hash_map::Entry::Vacant(entry) = out.rows.entry(id.clone())
                {
                    entry.insert(Box::default());
                    Some(id.as_str())
                } else {
                    None
                }
            })
            .collect();
        if !extra.is_empty() {
            // Reuse all full chunks; pack related rows into the last partial chunk.
            let remainder = subjects.len() % SQL_IN_CHUNK;
            if remainder > 0 {
                chunks.pop();
            }
            let tail: Vec<_> = subjects[subjects.len() - remainder..]
                .iter()
                .copied()
                .chain(extra)
                .collect();
            for ids in tail.chunks(SQL_IN_CHUNK) {
                chunks.push(Chunk {
                    conn: &tx,
                    ids: serde_json::to_string(ids)?,
                });
            }
        }
        for chunk in chunks {
            out.tasks(&chunk, view)?;
        }
        tx.commit()?;
        Ok(out)
    }
}
