//! JSON object parsing and outcome/title/branch/evidence resolution for gate history.

use std::collections::HashMap;

use orbyn_contracts::{
    CheckOutcome, CrewObject, Evidence, Gate, GateDecider, GateDecision, GateHistoryOutcome,
};

use crate::crew::read_object;
use crate::error::{CoreError, Result};
use crate::util::parse_time;

pub(super) fn read_gate(text: &str) -> Result<Gate> {
    match read_object(text)? {
        CrewObject::Gate(gate) => Ok(gate),
        other => Err(CoreError::Internal(format!(
            "crew_gates holds a {}",
            other.type_name()
        ))),
    }
}

pub(super) fn read_brief_outcome(text: Option<&str>) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    match read_object(text)? {
        CrewObject::Brief(brief) => Ok(Some(brief.outcome)),
        other => Err(CoreError::Internal(format!(
            "crew_briefs holds a {}",
            other.type_name()
        ))),
    }
}

pub(super) fn read_evidence(text: &str) -> Result<Evidence> {
    match read_object(text)? {
        CrewObject::Evidence(evidence) => Ok(evidence),
        other => Err(CoreError::Internal(format!(
            "crew_evidence holds a {}",
            other.type_name()
        ))),
    }
}

pub(super) fn read_result_summary(text: Option<&str>) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    match read_object(text)? {
        CrewObject::Result(result) => Ok(non_empty(Some(&result.summary))),
        other => Err(CoreError::Internal(format!(
            "crew_results holds a {}",
            other.type_name()
        ))),
    }
}

pub(super) fn resolve_gate_outcome(
    gate: &Gate,
    evidence_by_id: &HashMap<String, Evidence>,
) -> Option<GateHistoryOutcome> {
    match gate.decision {
        GateDecision::Pass if gate.decided_by == GateDecider::Person => {
            Some(GateHistoryOutcome::Overridden)
        }
        GateDecision::Pass => Some(GateHistoryOutcome::Passed),
        GateDecision::Fail => {
            let cited: Vec<&Evidence> = gate
                .evidence
                .iter()
                .filter_map(|id| evidence_by_id.get(id.as_str()))
                .collect();
            if !cited.is_empty() && cited.iter().all(|ev| ev.outcome == CheckOutcome::Error) {
                Some(GateHistoryOutcome::Error)
            } else {
                Some(GateHistoryOutcome::Blocked)
            }
        }
        GateDecision::Confirmed => Some(GateHistoryOutcome::Blocked),
        GateDecision::Unconfirmed => None,
    }
}

pub(super) fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn resolve_title(
    brief_outcome: Option<&str>,
    wt_title: Option<&str>,
    lt_title: Option<&str>,
    task_id: &str,
) -> String {
    non_empty(brief_outcome)
        .or_else(|| non_empty(wt_title))
        .or_else(|| non_empty(lt_title))
        .unwrap_or_else(|| task_id.to_owned())
}

pub(super) fn resolve_branch(
    wt_branch: Option<&str>,
    lt_branch: Option<&str>,
    mq_branch: Option<&str>,
) -> String {
    non_empty(wt_branch)
        .or_else(|| non_empty(lt_branch))
        .or_else(|| non_empty(mq_branch))
        .unwrap_or_default()
}

pub(super) fn resolve_thread_id(
    worker_thread_id: Option<&str>,
    lead_thread_id: Option<&str>,
) -> Option<String> {
    non_empty(worker_thread_id).or_else(|| non_empty(lead_thread_id))
}

pub(super) fn resolve_gate_evidence(
    gate: &Gate,
    outcome: GateHistoryOutcome,
    by_id: &HashMap<String, Evidence>,
) -> (Option<u32>, Option<String>) {
    let matched: Vec<&Evidence> = gate
        .evidence
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .collect();
    if matched.is_empty() {
        return (None, None);
    }

    let raw_exit_code = matched
        .iter()
        .find(|ev| {
            matches!(ev.outcome, CheckOutcome::Fail | CheckOutcome::Error) && ev.exit_code.is_some()
        })
        .or_else(|| matched.iter().rev().find(|ev| ev.exit_code.is_some()))
        .and_then(|ev| ev.exit_code);
    let exit_code = if matches!(
        outcome,
        GateHistoryOutcome::Passed | GateHistoryOutcome::Overridden
    ) {
        raw_exit_code.filter(|&code| code != 0)
    } else {
        raw_exit_code
    };

    let excerpts: Vec<&str> = matched
        .iter()
        .map(|ev| ev.excerpt.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let log = (!excerpts.is_empty()).then(|| excerpts.join("\n\n"));

    (exit_code, log)
}

pub(super) fn resolve_error_evidence(
    task_id: &str,
    by_task: &HashMap<String, Vec<Evidence>>,
) -> (Option<i64>, Option<u32>, Option<String>) {
    let Some(list) = by_task.get(task_id) else {
        return (None, None, None);
    };
    let errors: Vec<&Evidence> = list
        .iter()
        .filter(|ev| ev.outcome == CheckOutcome::Error)
        .collect();
    let source: Vec<&Evidence> = if errors.is_empty() {
        list.iter().collect()
    } else {
        errors
    };

    let latest_err_ts = source
        .iter()
        .filter(|ev| ev.outcome == CheckOutcome::Error)
        .filter_map(|ev| parse_time(ev.created_at.as_str()))
        .max();
    let exit_code = source.iter().rev().find_map(|ev| ev.exit_code);
    let excerpts: Vec<&str> = source
        .iter()
        .map(|ev| ev.excerpt.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let log = (!excerpts.is_empty()).then(|| excerpts.join("\n\n"));

    (latest_err_ts, exit_code, log)
}
