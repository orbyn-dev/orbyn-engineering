//! Per-project opt-in reviewer backtest settings stored in `project_preferences` (`crew_backtest_settings`),
//! with strict validation (no money fields, positive per-engine token budgets, valid lanes, bounded history window).

use std::collections::BTreeMap;

use orbyn_contracts as wire;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::history::{DEFAULT_HISTORY_DAYS, MAX_HISTORY_DAYS, MIN_HISTORY_DAYS};
use super::replay::{validate_budget_entry, validate_lanes};
use orbyn_util::error::{CoreError, Result};

const MAX_LANES: usize = 64;
const MAX_BUDGETS: usize = 32;
pub const ESTIMATED_TOKENS_PER_PR: u64 = 20_000;

fn default_history_days() -> u32 {
    DEFAULT_HISTORY_DAYS
}

/// Shape persisted inside `project_preferences` under `crew_backtest_settings`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredBacktestSettings {
    #[serde(default = "default_history_days")]
    pub history_days: u32,
    pub lanes: Vec<wire::BacktestLaneInput>,
    pub budgets: Vec<wire::BacktestEngineBudget>,
}

pub fn validate_history_days(days: u32) -> Result<u32> {
    if !(MIN_HISTORY_DAYS..=MAX_HISTORY_DAYS).contains(&days) {
        return Err(CoreError::Invalid(format!(
            "history_days must be from {MIN_HISTORY_DAYS} to {MAX_HISTORY_DAYS}"
        )));
    }
    Ok(days)
}

pub fn validate_settings_parts(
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
        validate_budget_entry(&budget.engine, budget.tokens)?;
        if budget_map
            .insert(budget.engine.as_str(), budget.tokens)
            .is_some()
        {
            return Err(CoreError::Invalid(
                "an engine has one token budget, given once".into(),
            ));
        }
    }

    validate_lanes(
        lanes.iter().map(|lane| {
            (
                lane.lane.as_str(),
                lane.engine.as_str(),
                lane.model.as_str(),
            )
        }),
        |engine| budget_map.contains_key(engine),
    )
}

/// Validates a `crew_backtest_settings` JSON preference value. An empty object `{}` represents the unset default.
pub fn validate_settings_value(value: &Value) -> Result<()> {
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
pub fn settings_audit_detail(value: &Value) -> Value {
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
pub fn settings_audit_record(project_id: &str, value: &Value) -> orbyn_store::AuditRecord {
    orbyn_store::AuditRecord {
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

pub fn settings_view(project: &str, value: Value) -> Result<wire::BacktestSettings> {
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
pub fn budget_overruns(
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
