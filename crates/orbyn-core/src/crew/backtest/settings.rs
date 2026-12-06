//! Per-project opt-in reviewer backtest settings stored in `project_preferences` (`crew_backtest_settings`),
//! with strict validation (no money fields, positive per-engine token budgets, valid lanes, bounded history window).

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts as wire;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::history::{DEFAULT_HISTORY_DAYS, MAX_HISTORY_DAYS, MIN_HISTORY_DAYS};
use super::replay::{BUILDER_WORDS, check_name, words};
use crate::error::{CoreError, Result};
use crate::store::MOST_BUDGET_TOKENS;

const MAX_LANES: usize = 64;
const MAX_BUDGETS: usize = 32;
pub(super) const ESTIMATED_TOKENS_PER_PR: u64 = 20_000;

fn default_history_days() -> u32 {
    DEFAULT_HISTORY_DAYS
}

/// Shape persisted inside `project_preferences` under `crew_backtest_settings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredBacktestSettings {
    #[serde(default = "default_history_days")]
    pub history_days: u32,
    pub lanes: Vec<wire::BacktestLaneInput>,
    pub budgets: Vec<wire::BacktestEngineBudget>,
}

pub(crate) fn validate_history_days(days: u32) -> Result<u32> {
    if !(MIN_HISTORY_DAYS..=MAX_HISTORY_DAYS).contains(&days) {
        return Err(CoreError::Invalid(format!(
            "history_days must be from {MIN_HISTORY_DAYS} to {MAX_HISTORY_DAYS}"
        )));
    }
    Ok(days)
}

pub(crate) fn validate_settings_parts(
    history_days: u32,
    lanes: &[wire::BacktestLaneInput],
    budgets: &[wire::BacktestEngineBudget],
) -> Result<()> {
    validate_history_days(history_days)?;
    if budgets.is_empty() {
        return Err(CoreError::Invalid(
            "a backtest setting needs at least one engine token budget".into(),
        ));
    }
    if budgets.len() > MAX_BUDGETS {
        return Err(CoreError::Invalid(format!(
            "a backtest setting may configure at most {MAX_BUDGETS} engines"
        )));
    }
    if lanes.is_empty() {
        return Err(CoreError::Invalid(
            "a backtest needs at least one lane".into(),
        ));
    }
    if lanes.len() > MAX_LANES {
        return Err(CoreError::Invalid(format!(
            "a backtest setting may configure at most {MAX_LANES} lanes"
        )));
    }

    let mut budget_map = BTreeMap::new();
    for budget in budgets {
        check_name("a budget", &budget.engine)?;
        if !(1..=MOST_BUDGET_TOKENS).contains(&budget.tokens) {
            return Err(CoreError::Invalid(format!(
                "a token budget must be from 1 to {MOST_BUDGET_TOKENS}"
            )));
        }
        if budget_map
            .insert(budget.engine.as_str(), budget.tokens)
            .is_some()
        {
            return Err(CoreError::Invalid(
                "an engine has one token budget, given once".into(),
            ));
        }
    }

    let mut seen_lanes = BTreeSet::new();
    for lane in lanes {
        check_name("a lane", &lane.lane)?;
        check_name("an engine", &lane.engine)?;
        check_name("a model", &lane.model)?;
        if words(&lane.lane).any(|word| BUILDER_WORDS.contains(&word.as_str())) {
            return Err(CoreError::Invalid(
                "a backtest replays reviews and checks, never a builder".into(),
            ));
        }
        if !seen_lanes.insert((lane.lane.as_str(), lane.engine.as_str())) {
            return Err(CoreError::Invalid(
                "a lane is listed twice on one engine".into(),
            ));
        }
        if !budget_map.contains_key(lane.engine.as_str()) {
            return Err(CoreError::Invalid(
                "every engine of a lane needs a token budget of at least 1".into(),
            ));
        }
    }
    Ok(())
}

/// Validates a `crew_backtest_settings` JSON preference value. An empty object `{}` represents the unset default.
pub(crate) fn validate_settings_value(value: &Value) -> Result<()> {
    let Some(object) = value.as_object() else {
        return Err(CoreError::Invalid(
            "That is not a valid value for crew_backtest_settings.".into(),
        ));
    };
    if object.is_empty() {
        return Ok(());
    }
    let parsed: StoredBacktestSettings = serde_json::from_value(value.clone()).map_err(|_| {
        CoreError::Invalid("That is not a valid value for crew_backtest_settings.".into())
    })?;
    validate_settings_parts(parsed.history_days, &parsed.lanes, &parsed.budgets)
}

/// Compact audit summary for a `crew_backtest_settings` change (counts and engine ids only; no money fields).
pub(crate) fn settings_audit_detail(value: &Value) -> Value {
    if let Ok(parsed) = serde_json::from_value::<StoredBacktestSettings>(value.clone()) {
        let engines: Vec<&str> = parsed.budgets.iter().map(|b| b.engine.as_str()).collect();
        return json!({
            "configured": true,
            "history_days": parsed.history_days,
            "lanes_n": parsed.lanes.len(),
            "engines": engines,
        });
    }
    json!({ "configured": false })
}

/// Audit record for saving `crew_backtest_settings` on `project_id`.
pub(crate) fn settings_audit_record(project_id: &str, value: &Value) -> crate::store::AuditRecord {
    crate::store::AuditRecord {
        actor: "user".into(),
        action: "crew.backtest.settings".into(),
        target: project_id.into(),
        decision: None,
        source: "user".into(),
        thread_id: None,
        run_id: None,
        detail: settings_audit_detail(value),
    }
}

pub(crate) fn settings_view(project: &str, value: Value) -> Result<wire::BacktestSettings> {
    if value.as_object().is_some_and(|map| map.is_empty()) {
        return Ok(wire::BacktestSettings {
            project: project.to_owned(),
            configured: false,
            history_days: DEFAULT_HISTORY_DAYS,
            lanes: Vec::new(),
            budgets: Vec::new(),
        });
    }
    let parsed: StoredBacktestSettings = serde_json::from_value(value)
        .map_err(|_| CoreError::Internal("stored backtest settings are invalid".into()))?;
    Ok(wire::BacktestSettings {
        project: project.to_owned(),
        configured: true,
        history_days: parsed.history_days,
        lanes: parsed.lanes,
        budgets: parsed.budgets,
    })
}

/// Computes deterministic per-engine overruns comparing estimated per-lane tokens against saved per-engine caps.
/// Budgets are never summed across engines.
pub(crate) fn budget_overruns(
    lanes: &[wire::BacktestEstimateLane],
    budgets: &[wire::BacktestEngineBudget],
) -> Vec<wire::BacktestBudgetOverrun> {
    if budgets.is_empty() || lanes.is_empty() {
        return Vec::new();
    }
    let mut estimated_by_engine: BTreeMap<&str, u64> = BTreeMap::new();
    for lane in lanes {
        let entry = estimated_by_engine.entry(lane.engine.as_str()).or_insert(0);
        *entry = entry.saturating_add(lane.estimated_tokens);
    }
    budgets
        .iter()
        .filter_map(|budget| {
            let estimated = estimated_by_engine
                .get(budget.engine.as_str())
                .copied()
                .unwrap_or(0);
            (estimated > budget.tokens).then(|| wire::BacktestBudgetOverrun {
                engine: budget.engine.clone(),
                estimated_tokens: estimated,
                budget_tokens: budget.tokens,
                over_by_tokens: estimated - budget.tokens,
            })
        })
        .collect()
}
