//! Read-only CI observations. A generation fences slow forge replies after a stop,
//! plan edit or concurrent refresh. SQLite is also the durable local outbox.
use orbyn_contracts::{AlwaysOnObservation, StepWatch};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use std::collections::BTreeMap;

use super::{Store, parse_json, session_plan};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

#[derive(Clone)]
pub struct Observation {
    pub card: StepWatch,
    pub origin: String,
    pub generation: i64,
    pub failures: i64,
    /// Original, hashed check identities that have not yet recovered at this head.
    pub outstanding: BTreeMap<String, usize>,
}

fn read(row: &Row<'_>) -> rusqlite::Result<Observation> {
    #[derive(serde::Deserialize)]
    struct Snapshot {
        #[serde(flatten)]
        card: StepWatch,
        #[serde(default)]
        outstanding: BTreeMap<String, usize>,
    }
    let snapshot: Snapshot = parse_json(0, &row.get::<_, String>(0)?)?;
    Ok(Observation {
        card: snapshot.card,
        outstanding: snapshot.outstanding,
        origin: row.get(1)?,
        generation: row.get(2)?,
        failures: row.get(3)?,
    })
}

fn active(conn: &Connection, thread: &str, repo: &str, number: u32) -> Result<Option<Observation>> {
    Ok(conn
        .query_row(
            "SELECT snapshot,origin,generation,failures FROM step_watches
         WHERE thread_id=?1 AND repo_id=?2 AND number=?3 AND active",
            params![thread, repo, number],
            read,
        )
        .optional()?)
}

fn validate(conn: &Connection, card: &StepWatch) -> Result<Option<String>> {
    let allowed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads t JOIN projects p ON t.project_id=p.id
         WHERE t.id=?1 AND p.id=?2 AND p.trusted AND p.removed_at IS NULL
         AND t.settled_at IS NULL AND t.archived_at IS NULL AND COALESCE(t.relation,'')<>'subagent'
         AND (?3=p.id OR EXISTS(SELECT 1 FROM thread_repos tr JOIN project_repos r ON r.id=tr.repo_id
              WHERE tr.thread_id=t.id AND tr.repo_id=?3 AND r.project_id=p.id AND r.trusted)))",
        params![card.thread_id, card.project_id, card.repo_id], |r| r.get(0),
    )?;
    if !allowed {
        return Err(CoreError::Invalid(
            "Choose an active session outside a subagent in a trusted repository.".into(),
        ));
    }
    let Some(step) = &card.step else {
        return Ok(None);
    };
    if step.source_thread_id != card.thread_id {
        return Err(CoreError::SessionPlanConflict);
    }
    let (project, state) = session_plan::latest(conn, &card.thread_id)?;
    let plan = state
        .plan
        .filter(|plan| {
            project == card.project_id && plan.id == step.plan_id && state.revision == step.revision
        })
        .ok_or(CoreError::SessionPlanConflict)?;
    let item = plan
        .steps
        .into_iter()
        .find(|s| s.id == step.step_id && !s.completed)
        .ok_or(CoreError::SessionPlanConflict)?;
    Ok(Some(item.title))
}

fn snapshot(card: &StepWatch, outstanding: &BTreeMap<String, usize>) -> Result<String> {
    #[derive(serde::Serialize)]
    struct Snapshot<'a> {
        #[serde(flatten)]
        card: &'a StepWatch,
        outstanding: &'a BTreeMap<String, usize>,
    }
    Ok(serde_json::to_string(&Snapshot { card, outstanding })?)
}

fn insert(
    tx: &Transaction<'_>,
    card: &StepWatch,
    origin: &str,
    outstanding: &BTreeMap<String, usize>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO step_watches(id,thread_id,project_id,repo_id,number,origin,active,snapshot)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            card.id,
            card.thread_id,
            card.project_id,
            card.repo_id,
            card.number,
            origin,
            card.active,
            snapshot(card, outstanding)?
        ],
    )?;
    Ok(())
}

fn save(tx: &Transaction<'_>, observation: &Observation) -> Result<()> {
    let card = &observation.card;
    let changed = tx.execute(
        "UPDATE step_watches SET snapshot=?1,active=?2,failures=?3,generation=generation+1,pending=1
         WHERE id=?4 AND generation=?5 AND active",
        params![
            snapshot(card, &observation.outstanding)?,
            card.active,
            observation.failures,
            card.id,
            observation.generation
        ],
    )?;
    if changed != 1 {
        return Err(CoreError::Invalid(
            "The watch changed. Reload it before continuing.".into(),
        ));
    }
    Ok(())
}

fn finish(card: &mut StepWatch, status: &str) {
    card.active = false;
    card.needs_you = false;
    card.status = status.into();
    card.coverage = "stopped".into();
    card.updated_at = now();
}

fn matching(
    tx: &Transaction<'_>,
    thread: &str,
    repo: Option<&str>,
    number: Option<i64>,
) -> Result<Vec<Observation>> {
    let mut stmt = tx.prepare_cached(
        "SELECT snapshot,origin,generation,failures FROM step_watches
         WHERE active AND thread_id=?1 AND (?2 IS NULL OR repo_id=?2) AND (?3 IS NULL OR number=?3)",
    )?;
    Ok(stmt
        .query_map(params![thread, repo, number], read)?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn stop(
    tx: &Transaction<'_>,
    thread: &str,
    repo: Option<&str>,
    number: Option<i64>,
) -> Result<()> {
    for mut row in matching(tx, thread, repo, number)? {
        finish(&mut row.card, "stopped");
        save(tx, &row)?;
    }
    Ok(())
}

/// Even a stale plan binding that no longer polls checks must follow its linked PR's
/// terminal state. The link update and card closure share the same SQLite transaction.
pub(super) fn close_linked(
    tx: &Transaction<'_>,
    thread: &str,
    repo: &str,
    number: u64,
) -> Result<()> {
    for mut row in matching(tx, thread, Some(repo), Some(number as i64))? {
        finish(&mut row.card, "closed");
        save(tx, &row)?;
    }
    Ok(())
}

/// Run in the same transaction as the plan edit. A stale binding never follows a new revision.
pub(super) fn pause_bound(tx: &Transaction<'_>, thread: &str) -> Result<()> {
    for mut row in matching(tx, thread, None, None)? {
        if row.card.step.is_some() {
            row.card.coverage = "stale".into();
            row.card.needs_you = true;
            row.card.updated_at = now();
            save(tx, &row)?;
        }
    }
    Ok(())
}

/// A watch id belongs to exactly one head. The generation check and this
/// projection commit together, so a stopped watch cannot publish a late result.
fn project_failure(
    tx: &Transaction<'_>,
    card: &StepWatch,
    affected: &[String],
) -> Result<Option<AlwaysOnObservation>> {
    use super::crew_always_on::UpsertObservationParams;
    use orbyn_contracts::{AlwaysOnObservationKind, AlwaysOnObservationStatus as Status};
    let Some(head) = card.head.as_deref() else {
        return Ok(None);
    };
    if card.failed_at.is_none() || card.coverage == "revoked" {
        return Ok(None);
    }
    let key = format!("step-watch:{}", card.id);
    let status = match (card.coverage.as_str(), card.status.as_str()) {
        ("current", "failing") => Status::Open,
        ("current", "passing") if card.recovered_at.is_some() => Status::Resolved,
        _ => Status::UnknownCoverage,
    };
    let existing: Option<(String, String)> = tx
        .query_row(
            "SELECT status, affected_decision_ids_json FROM crew_always_on_observations
         WHERE project_id=?1 AND dedup_key=?2 AND revision=?3",
            params![card.project_id, key, head],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let mut ids = affected.to_vec();
    if let Some((prior, stored)) = existing {
        if prior == "dismissed" || (prior == "resolved" && status != Status::Open) {
            return Ok(None);
        }
        if ids.is_empty() {
            ids = parse_json(1, &stored)?;
        }
        if prior == status.as_str() && serde_json::to_string(&ids).ok().as_ref() == Some(&stored) {
            return Ok(None);
        }
    } else if status == Status::Resolved {
        return Ok(None);
    }
    let (event, changed) = Store::upsert_observation_tx(
        tx,
        &UpsertObservationParams {
            project_id: &card.project_id,
            kind: AlwaysOnObservationKind::CiFailure,
            source_key: &format!("step-watch:{}:pr:{}", card.id, card.number),
            revision: head,
            dedup_key: &key,
            summary: &format!("Watched checks for pull request #{}", card.number),
            affected_decision_ids: &ids,
            evidence_uri: None,
            status,
            observed_at: &card.updated_at,
        },
    )?;
    Ok(changed.then_some(event))
}

impl Store {
    pub fn begin_step_watch(&self, mut card: StepWatch, origin: &str) -> Result<StepWatch> {
        self.commit(|tx, _| {
            card.step_title = validate(tx, &card)?;
            let linked: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM thread_pull_requests
                 WHERE thread_id=?1 AND repo_id=?2 AND number=?3 AND state='open')",
                params![card.thread_id, card.repo_id, card.number],
                |r| r.get(0),
            )?;
            if !linked {
                return Err(CoreError::Invalid(
                    "Link an open pull request to this session first.".into(),
                ));
            }
            let conflict: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pull_watches
                 WHERE thread_id=?1 AND repo_id=?2 AND number=?3)",
                params![card.thread_id, card.repo_id, card.number],
                |r| r.get(0),
            )?;
            if conflict {
                return Err(CoreError::Invalid(
                    "Stop the agent watch before watching this step.".into(),
                ));
            }
            if let Some(mut existing) = active(tx, &card.thread_id, &card.repo_id, card.number)? {
                if existing.origin != origin {
                    return Err(CoreError::Invalid(
                        "The remote changed. Stop the previous watch first.".into(),
                    ));
                }
                if existing.card.step == card.step {
                    return Ok(existing.card);
                }
                finish(&mut existing.card, "superseded");
                save(tx, &existing)?;
            }
            insert(tx, &card, origin, &BTreeMap::new())?;
            Ok(card)
        })
    }

    pub fn end_step_watch(&self, thread: &str, repo: &str, number: u32) -> Result<()> {
        self.commit(|tx, _| stop(tx, thread, Some(repo), Some(number.into())))
    }

    pub fn step_observation(&self, thread: &str, repo: &str, number: u32) -> Result<Observation> {
        active(&self.reader(), thread, repo, number)?
            .ok_or_else(|| CoreError::NotFound("active step watch".into()))
    }

    pub fn observation_current(&self, row: &Observation) -> Result<bool> {
        let conn = self.reader();
        let current: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM step_watches WHERE id=?1 AND active AND generation=?2)",
            params![row.card.id, row.generation],
            |r| r.get(0),
        )?;
        if current {
            validate(&conn, &row.card)?;
        }
        Ok(current)
    }

    pub fn observations_due(&self) -> Result<Vec<Observation>> {
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT snapshot,origin,generation,failures FROM step_watches
             WHERE active AND json_extract(snapshot,'$.coverage') <> 'stale' ORDER BY id",
        )?;
        Ok(stmt.query_map([], read)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Compare and replace both the worker state and pending UI projection atomically.
    /// A new head ends the last card before claiming the unique active slot.
    pub fn record_step_watch(&self, row: Observation) -> Result<StepWatch> {
        self.record_step_with_crew(row, None)
    }

    pub fn record_step_with_crew(
        &self,
        row: Observation,
        crew: Option<&[String]>,
    ) -> Result<StepWatch> {
        self.record_step_and_observation(row, crew)
            .map(|(card, _)| card)
    }

    pub fn record_step_and_observation(
        &self,
        mut row: Observation,
        crew: Option<&[String]>,
    ) -> Result<(StepWatch, Option<AlwaysOnObservation>)> {
        self.commit(|tx, _| {
            if row.card.coverage != "revoked" {
                validate(tx, &row.card)?;
            }
            let previous = active(tx, &row.card.thread_id, &row.card.repo_id, row.card.number)?
                .filter(|old| old.card.id == row.card.id && old.generation == row.generation)
                .ok_or_else(|| CoreError::Invalid("This watch is no longer current.".into()))?;
            row.card.updated_at = now();
            if previous.card.head.is_some() && previous.card.head != row.card.head {
                let mut old = previous;
                finish(&mut old.card, "superseded");
                if crew.is_some() {
                    let _ = project_failure(tx, &old.card, &[])?;
                }
                save(tx, &old)?;
                row.card.id = new_id();
                row.card.created_at.clone_from(&row.card.updated_at);
                insert(tx, &row.card, &row.origin, &row.outstanding)?;
            } else {
                save(tx, &row)?;
            }
            let event = match crew {
                Some(affected) => project_failure(tx, &row.card, affected)?,
                None => None,
            };
            Ok((row.card, event))
        })
    }

    /// One SQLite writer drains the outbox, including on the first read after a restart.
    /// Replacing a projection by id is idempotent even if no UI was connected.
    pub fn drain_pending_step_cards(&self) -> Result<()> {
        let pending: bool = self.reader().query_row(
            "SELECT EXISTS(SELECT 1 FROM step_watches WHERE pending)",
            [],
            |r| r.get(0),
        )?;
        if pending {
            self.commit(|tx, _| {
                tx.execute(
                    "UPDATE step_watches SET delivered=json_remove(snapshot,'$.outstanding'),pending=0 WHERE pending",
                    [],
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Pure read-only step-watch projection query (no outbox write).
    pub fn step_cards_readonly(
        &self,
        project: Option<&str>,
        thread: Option<&str>,
        repo: Option<&str>,
    ) -> Result<Vec<StepWatch>> {
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT w.delivered FROM step_watches w JOIN threads t ON t.id=w.thread_id AND t.project_id=w.project_id
             JOIN projects p ON p.id=w.project_id AND p.removed_at IS NULL AND p.trusted
             WHERE w.delivered IS NOT NULL AND (?1 IS NULL OR w.project_id=?1)
             AND (w.repo_id=p.id OR EXISTS(SELECT 1 FROM project_repos r JOIN thread_repos tr ON tr.repo_id=r.id
                WHERE r.id=w.repo_id AND r.project_id=p.id AND r.trusted AND tr.thread_id=w.thread_id))
             AND (?2 IS NULL OR w.thread_id=?2) AND (?3 IS NULL OR w.repo_id=?3)
             AND (?1 IS NOT NULL OR json_extract(w.delivered,'$.needs_you'))
             ORDER BY json_extract(w.delivered,'$.active') DESC,json_extract(w.delivered,'$.updated_at') DESC,w.id",
        )?;
        Ok(stmt
            .query_map(params![project, thread, repo], |r| {
                parse_json(0, &r.get::<_, String>(0)?)
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn step_cards(
        &self,
        project: Option<&str>,
        thread: Option<&str>,
        repo: Option<&str>,
    ) -> Result<Vec<StepWatch>> {
        self.drain_pending_step_cards()?;
        self.step_cards_readonly(project, thread, repo)
    }
}

#[cfg(test)]
mod tests;
