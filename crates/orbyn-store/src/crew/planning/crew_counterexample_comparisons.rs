//! Counterexamples four-version comparisons: one checked transition per transaction.
//! A person's answer is recorded with the comparison in one commit; only choosing fix 1 or
//! fix 2 records a project decision, atomically. Deferral and dismissal record no policy.
use orbyn_contracts::{
    AgUiEvent, ComparisonChoice, ComparisonState, CounterexampleComparison, DecisionEvidenceResult,
    RecordDecisionRequest,
};
use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use super::crew_counterexample_retention::{MAX_COMPARISONS, make_room_for_comparison};
use super::crew_counterexamples::{audit, check, parse};
use crate::crew_decisions::{InitialEvidence, record_decision_in_tx};
use crate::error::{CoreError, Result};
use crate::util::now;

/// SHA-256 over the immutable comparison evidence: scenario version, candidates, schedule, the
/// four results and the question. Answers, state and timestamps are excluded.
pub fn counterexample_comparison_digest(record: &CounterexampleComparison) -> Result<String> {
    let identity = serde_json::to_vec(&(
        (
            "orbyn-counterexample-comparison-v2",
            &record.id,
            record.elapsed_ms,
            &record.error,
            &record.project_id,
            &record.scenario_id,
            record.scenario_version,
            &record.scenario_digest,
            &record.fixture,
            &record.fixture_digest,
            &record.items,
            &record.candidates,
            &record.schedule,
        ),
        (
            &record.pair_selection,
            &record.versions,
            &record.classification,
            &record.classification_reason,
            record.interaction_claim,
            &record.decision,
            &record.question,
            &record.revision,
            &record.runner,
            &record.finding_id,
        ),
    ))?;
    Ok(crate::util::sha256_hex(&identity))
}

pub(super) fn comparison_record(
    conn: &Connection,
    project: &str,
    id: &str,
) -> Result<CounterexampleComparison> {
    let record: String = conn
        .query_row(
            "SELECT record FROM crew_counterexample_comparisons WHERE project_id=?1 AND id=?2",
            params![project, id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("counterexample comparison".into()))?;
    parse(record)
}

/// The binding project decision to write atomically with a chosen behavior.
/// Only a choose-fix-1 or choose-fix-2 answer may carry one.
pub struct ComparisonRuleWrite<'a> {
    pub request: &'a RecordDecisionRequest,
    pub check_id: &'a str,
    pub tested_revision: &'a str,
    pub config_digest: &'a str,
}

impl Store {
    /// Newest comparisons of a project first, bounded.
    pub fn counterexample_comparisons(
        &self,
        project: &str,
    ) -> Result<Vec<CounterexampleComparison>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_comparisons WHERE project_id=?1
             ORDER BY rowid DESC LIMIT ?2",
        )?;
        let mut out = vec![];
        for record in rows.query_map(params![project, MAX_COMPARISONS], |row| {
            row.get::<_, String>(0)
        })? {
            out.push(parse(record?)?);
        }
        Ok(out)
    }

    pub fn counterexample_comparison(
        &self,
        project: &str,
        id: &str,
    ) -> Result<CounterexampleComparison> {
        comparison_record(&self.reader(), project, id)
    }

    /// Admits one comparison record. The caller has already checked the scenario, runner and
    /// pair relevance; the store checks trust, the bound and writes the audit row.
    pub fn counterexample_insert_comparison(
        &self,
        comparison: &CounterexampleComparison,
    ) -> Result<()> {
        self.commit(|tx, _| {
            let project = &comparison.project_id;
            check(tx, project)?;
            make_room_for_comparison(tx, project)?;
            // One experiment per project: no second live comparison and no live run at once.
            let live: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_comparisons
                 WHERE project_id=?1 AND json_extract(record, '$.state') = 'running'",
                [project],
                |row| row.get(0),
            )?;
            if live > 0 {
                return Err(CoreError::Invalid(
                    "Finish the running comparison before starting another.".into(),
                ));
            }
            let live_runs: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_runs
                 WHERE project_id=?1 AND json_extract(record, '$.status') IN ('proposed', 'running')",
                [project],
                |row| row.get(0),
            )?;
            if live_runs > 0 {
                return Err(CoreError::Invalid(
                    "Finish or cancel the running Counterexample before starting a comparison.".into(),
                ));
            }
            tx.execute(
                "INSERT INTO crew_counterexample_comparisons(id, project_id, record, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    comparison.id,
                    project,
                    serde_json::to_string(comparison)?,
                    comparison.created_at,
                ],
            )?;
            audit(tx, project, "comparison.start", &comparison.id)
        })
    }

    /// One checked state transition for a comparison, replacing the whole record.
    pub fn counterexample_transition_comparison(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleComparison) -> Result<()>,
    ) -> Result<CounterexampleComparison> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = comparison_record(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_counterexample_comparisons SET record=?3 WHERE project_id=?1 AND id=?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
            }
            Ok(record)
        })
    }

    /// Records a person's answer and, only for a chosen fix, the project decision in the same
    /// commit. The expected digest refuses a stale answer; an open question is required; a
    /// repeated identical answer changes nothing and writes no second decision.
    pub fn counterexample_answer_comparison(
        &self,
        project: &str,
        id: &str,
        expected_digest: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleComparison) -> Result<()>,
        rule: Option<ComparisonRuleWrite<'_>>,
    ) -> Result<CounterexampleComparison> {
        self.counterexample_answer_comparison_checked(
            project,
            id,
            expected_digest,
            action,
            change,
            rule,
            None,
        )
    }

    /// [`Self::counterexample_answer_comparison`] with an optional read of the external checkout
    /// revision run inside this transaction, after the digest, answer and current-scenario checks
    /// and before the rule or answer commit. A changed revision aborts before anything is written.
    #[allow(clippy::too_many_arguments)]
    pub fn counterexample_answer_comparison_checked(
        &self,
        project: &str,
        id: &str,
        expected_digest: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleComparison) -> Result<()>,
        rule: Option<ComparisonRuleWrite<'_>>,
        recheck: Option<&dyn Fn() -> Result<()>>,
    ) -> Result<CounterexampleComparison> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = comparison_record(tx, project, id)?;
            if record.digest != expected_digest {
                return Err(CoreError::Stale(
                    "The comparison changed. Reopen it before answering.".into(),
                ));
            }
            if !matches!(
                record.state,
                ComparisonState::AwaitingDecision | ComparisonState::Deferred
            ) {
                return Err(CoreError::Invalid(
                    "This comparison has no open question to answer.".into(),
                ));
            }
            let before = record.clone();
            change(&mut record)?;
            if rule.is_some()
                && !matches!(
                    record.answer.as_ref().map(|answer| answer.choice),
                    Some(ComparisonChoice::ChooseFix1 | ComparisonChoice::ChooseFix2)
                )
            {
                return Err(CoreError::Invalid(
                    "Only choosing a behavior can record a project decision.".into(),
                ));
            }
            // Choosing a fix or accepting both requires a current, accepted scenario. Re-check it
            // in the same transaction as the answer and the rule write, so a retirement or revision
            // landing after the read path's stale check cannot save a rule from stale evidence.
            let requires_current = matches!(
                record.answer.as_ref().map(|answer| answer.choice),
                Some(
                    ComparisonChoice::ChooseFix1
                        | ComparisonChoice::ChooseFix2
                        | ComparisonChoice::AcceptBoth
                )
            );
            if requires_current {
                let current: Option<(i64, String, String)> = tx
                    .query_row(
                        "SELECT version, digest, status FROM crew_counterexample_scenarios
                         WHERE project_id=?1 AND id=?2 ORDER BY version DESC LIMIT 1",
                        params![project, record.scenario_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let current_ok = current.is_some_and(|(version, digest, status)| {
                    version == i64::from(record.scenario_version)
                        && digest == record.scenario_digest
                        && status != "retired"
                });
                if !current_ok {
                    return Err(CoreError::Stale(
                        "The scenario changed or was retired. Reopen it before choosing.".into(),
                    ));
                }
                if let Some(recheck) = recheck {
                    recheck()?;
                }
            }
            if record == before {
                return Ok(record);
            }
            if let Some(rule) = rule {
                let evidence = InitialEvidence {
                    check_id: rule.check_id,
                    check_kind: orbyn_contracts::DecisionEvidenceCheckKind::CounterexampleComparison,
                    tested_revision: rule.tested_revision,
                    config_digest: rule.config_digest,
                    result: DecisionEvidenceResult::Pass,
                    evidence_uri: None,
                };
                let decision = record_decision_in_tx(
                    tx,
                    project,
                    rule.request,
                    "person",
                    Some(evidence),
                )?;
                if let Some(answer) = record.answer.as_mut() {
                    answer.rule_decision_id = Some(decision.id.clone());
                    answer.rule_summary = decision
                        .current_version
                        .as_ref()
                        .map(|version| version.rule_summary.clone());
                }
            }
            record.updated_at = now();
            audit(tx, project, action, id)?;
            tx.execute(
                "UPDATE crew_counterexample_comparisons SET record=?3 WHERE project_id=?1 AND id=?2",
                params![project, id, serde_json::to_string(&record)?],
            )?;
            Ok(record)
        })
    }

    /// Settles one running comparison and appends its thread card event in the same transaction.
    /// A cancelled or already settled comparison cannot be overwritten and emits no event.
    pub fn counterexample_settle_comparison(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleComparison) -> Result<()>,
        events: Option<(&str, &[AgUiEvent])>,
    ) -> Result<CounterexampleComparison> {
        self.commit(|tx, appended| {
            check(tx, project)?;
            let mut record = comparison_record(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_counterexample_comparisons SET record=?3 WHERE project_id=?1 AND id=?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
                if let Some((thread_id, events)) = events {
                    let belongs: i64 = tx.query_row(
                        "SELECT count(*) FROM threads WHERE id=?1 AND project_id=?2",
                        params![thread_id, project],
                        |row| row.get(0),
                    )?;
                    if belongs > 0 {
                        for event in events {
                            super::insert_event(tx, appended, thread_id, None, event)?;
                        }
                    }
                }
            }
            Ok(record)
        })
    }

    /// Internal fail-closed cleanup only: a lost running comparison becomes inconclusive.
    pub fn counterexample_interrupt_comparison(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_counterexample_comparisons
                 SET record = json_set(record, '$.state', 'inconclusive', '$.error',
                     'The comparison could not finish.', '$.updatedAt', ?3)
                 WHERE project_id=?1 AND id=?2 AND json_extract(record, '$.state') = 'running'",
                params![project, id, now()],
            )?;
            if changed != 0 {
                audit(tx, project, "comparison.interrupt", id)?;
            }
            Ok(())
        })
    }
}
