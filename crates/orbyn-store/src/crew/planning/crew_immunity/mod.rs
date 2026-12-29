//! Project-scoped Bug Immunity persistence in `project_preferences` (no SQLite migration).
//! Permanent rules and provisional evaluation runs are stored under separate keys and mutated
//! only through checked, audited transactions.

use orbyn_contracts::{
    ImmunityEffectivenessView, ImmunityEvaluationReport, ImmunityRuleRecord, ImmunityRuleState,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::Store;
use super::crew_counterexamples::{audit, check};
use crate::error::{CoreError, Result};

const IMMUNITY_RULES_KEY: &str = "crew_immunity_rules";
const IMMUNITY_RUNS_KEY: &str = "crew_immunity_runs";
pub const MAX_IMMUNITY_RULES: usize = 64;
pub const MAX_IMMUNITY_RUNS: usize = 64;

fn load_list<T: DeserializeOwned>(
    conn: &Connection,
    project_id: &str,
    key: &str,
) -> Result<Vec<T>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
            params![project_id, key],
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        Some(text) => serde_json::from_str::<Vec<T>>(&text).map_err(|err| {
            CoreError::StoredDataDamaged(format!("corrupted {key} JSON for '{project_id}': {err}"))
        }),
        None => Ok(Vec::new()),
    }
}

fn save_list<T: Serialize>(
    tx: &Transaction<'_>,
    project_id: &str,
    key: &str,
    list: &[T],
) -> Result<()> {
    let encoded = serde_json::to_string(list)?;
    tx.execute(
        "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
        params![project_id, key, encoded],
    )?;
    Ok(())
}

impl Store {
    /// Lists all stored Bug Immunity rules for `project_id`.
    pub fn crew_immunity_rules(&self, project_id: &str) -> Result<Vec<ImmunityRuleRecord>> {
        load_list(&self.reader(), project_id, IMMUNITY_RULES_KEY)
    }

    /// Reads one stored Bug Immunity rule for `project_id`.
    pub fn crew_immunity_rule(
        &self,
        project_id: &str,
        rule_id: &str,
    ) -> Result<ImmunityRuleRecord> {
        self.crew_immunity_rules(project_id)?
            .into_iter()
            .find(|rule| rule.id == rule_id)
            .ok_or_else(|| CoreError::NotFound("immunity rule".into()))
    }

    /// Lists bounded Bug Immunity evaluation reports for `project_id`, newest first.
    pub fn crew_immunity_runs(&self, project_id: &str) -> Result<Vec<ImmunityEvaluationReport>> {
        load_list(&self.reader(), project_id, IMMUNITY_RUNS_KEY)
    }

    /// Inserts a newly proposed Bug Immunity rule if absent; never overwrites a decided rule.
    pub fn crew_immunity_upsert_proposed_rule(
        &self,
        project_id: &str,
        rule: &ImmunityRuleRecord,
    ) -> Result<ImmunityRuleRecord> {
        if rule.state != ImmunityRuleState::Proposed {
            return Err(CoreError::Invalid(
                "Only proposed Bug Immunity rules can be registered without a person decision."
                    .into(),
            ));
        }
        self.commit(|tx, _| {
            check(tx, project_id)?;
            let mut rules: Vec<ImmunityRuleRecord> = load_list(tx, project_id, IMMUNITY_RULES_KEY)?;
            if let Some(existing) = rules.iter().find(|one| one.id == rule.id) {
                if existing.digest == rule.digest && existing.state == ImmunityRuleState::Proposed {
                    return Ok(existing.clone());
                }
                return Err(CoreError::Stale(
                    "An immunity rule with this id already exists.".into(),
                ));
            }
            if rules.len() >= MAX_IMMUNITY_RULES {
                if let Some(idx) = rules.iter().rposition(|one| {
                    matches!(
                        one.state,
                        ImmunityRuleState::Rejected | ImmunityRuleState::Retired
                    )
                }) {
                    rules.remove(idx);
                } else {
                    return Err(CoreError::Invalid(
                        "The project has reached its Bug Immunity rule limit.".into(),
                    ));
                }
            }
            rules.insert(0, rule.clone());
            save_list(tx, project_id, IMMUNITY_RULES_KEY, &rules)?;
            audit(tx, project_id, "immunity.propose", &rule.id)?;
            Ok(rule.clone())
        })
    }

    /// Applies a person-owned lifecycle transition to a stored Bug Immunity rule atomically.
    pub fn crew_immunity_decide_rule<F>(
        &self,
        project_id: &str,
        rule_id: &str,
        apply: F,
    ) -> Result<ImmunityRuleRecord>
    where
        F: FnOnce(&mut ImmunityRuleRecord) -> Result<()>,
    {
        self.commit(|tx, _| {
            check(tx, project_id)?;
            let mut rules: Vec<ImmunityRuleRecord> = load_list(tx, project_id, IMMUNITY_RULES_KEY)?;
            let target = rules
                .iter_mut()
                .find(|rule| rule.id == rule_id)
                .ok_or_else(|| CoreError::NotFound("immunity rule".into()))?;
            apply(target)?;
            let updated = target.clone();
            save_list(tx, project_id, IMMUNITY_RULES_KEY, &rules)?;
            audit(tx, project_id, "immunity.decide", rule_id)?;
            Ok(updated)
        })
    }

    /// Records a bounded Bug Immunity evaluation report. Provisional runs never mutate permanent rules.
    pub fn crew_immunity_record_evaluation(
        &self,
        project_id: &str,
        report: &ImmunityEvaluationReport,
        effectiveness_delta: Option<ImmunityEffectivenessView>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project_id)?;
            let mut runs: Vec<ImmunityEvaluationReport> =
                load_list(tx, project_id, IMMUNITY_RUNS_KEY)?;
            runs.insert(0, report.clone());
            runs.truncate(MAX_IMMUNITY_RUNS);
            save_list(tx, project_id, IMMUNITY_RUNS_KEY, &runs)?;
            if !report.provisional
                && let Some(delta) = effectiveness_delta
            {
                let mut rules: Vec<ImmunityRuleRecord> =
                    load_list(tx, project_id, IMMUNITY_RULES_KEY)?;
                if let Some(rule) = rules.iter_mut().find(|one| {
                    one.id == report.rule_id
                        && one.state == ImmunityRuleState::Active
                        && one.digest == report.rule_digest
                }) {
                    let eff = &mut rule.effectiveness;
                    eff.true_positives = eff.true_positives.saturating_add(delta.true_positives);
                    eff.false_positives = eff.false_positives.saturating_add(delta.false_positives);
                    eff.controls_passed = eff.controls_passed.saturating_add(delta.controls_passed);
                    eff.controls_failed = eff.controls_failed.saturating_add(delta.controls_failed);
                    let tot = u64::from(eff.true_positives) + u64::from(eff.false_positives);
                    eff.false_positive_rate_permille =
                        (u64::from(eff.false_positives) * 1_000 / tot.max(1)) as u32;
                    eff.needs_review = eff.false_positives > 0 || eff.controls_failed > 0;
                    eff.recommend_retire = eff.controls_failed > 0
                        || eff.false_positives >= 2
                        || eff.false_positive_rate_permille >= 200;
                    rule.updated_at = report.evaluated_at.clone();
                    save_list(tx, project_id, IMMUNITY_RULES_KEY, &rules)?;
                }
            }
            audit(tx, project_id, "immunity.evaluate", &report.run_id)?;
            Ok(())
        })
    }
}
