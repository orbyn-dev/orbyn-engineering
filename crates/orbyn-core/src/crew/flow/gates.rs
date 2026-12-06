//! One Flow task's gate provenance read (`GET /api/crew/flow/tasks/{id}/gates`): every gate decided for the task
//! (checks, finding checks, review lanes, merge queue) with its rule name, decider (`"code"`, `"finding"`, or `"person"`),
//! cited evidence commit, outcome, optional lane, and H1-gated reason. Read-only: nothing is written.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use orbyn_contracts as wire;
use orbyn_contracts::{Gate, GateDecider, GateStage};
use serde_json::Value;

use super::GATES_MAX;
use super::lane_commit;
use super::scrub::{Scrub, TEXT_MAX};
use crate::app::Core;
use crate::crew::lifecycle::is_final;
use crate::crew::review::RuleLane;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};

const LANE_MAX: usize = 60;
const COMMIT_MAX: usize = 64;

impl Core {
    /// Read-only gate provenance for one work task (`GET /api/crew/flow/tasks/{id}/gates`).
    pub async fn crew_flow_task_gates(&self, id: &str) -> Result<wire::FlowTaskGates> {
        self.crew_preview_only()?;
        valid_id(id)?;
        let Some(task) = self.store.crew_task(id)? else {
            return Err(CoreError::NotFound("task".into()));
        };
        if !self.store.crew_task_is_work(id)? {
            return Err(CoreError::NotFound("task".into()));
        }
        let person = self.display_redactor()?;
        let facts = self.flow_facts(task)?;
        let scrub = Scrub::of_run(self, &person, &facts.task.crew_id, &facts.task.id)?;
        let building = facts
            .fixes
            .last()
            .map_or_else(|| facts.task.id.clone(), |(fix, _)| fix.fix_task_id.clone());
        let build_final = facts.fixes.last().is_none_or(|(_, state)| is_final(state));
        let finished = is_final(&facts.task.state) && build_final;

        let mut all_gates: Vec<Gate> = facts.gates.clone();
        if building != facts.task.id {
            let mut seen: HashSet<String> =
                all_gates.iter().map(|g| g.id.as_str().to_owned()).collect();
            for gate in &facts.build_gates {
                if seen.insert(gate.id.as_str().to_owned()) {
                    all_gates.push(gate.clone());
                }
            }
        }

        let skip = all_gates.len().saturating_sub(GATES_MAX);
        let truncated = skip > 0;

        let mut evidence_commits: HashMap<String, String> = HashMap::new();
        for row in self.store.crew_evidence(&facts.task.id)? {
            let commit = row.commit.as_str().trim();
            if !commit.is_empty() {
                evidence_commits.insert(row.id.as_str().to_owned(), commit.to_owned());
            }
        }
        if building != facts.task.id {
            for row in self.store.crew_evidence(&building)? {
                let commit = row.commit.as_str().trim();
                if !commit.is_empty() {
                    evidence_commits
                        .entry(row.id.as_str().to_owned())
                        .or_insert_with(|| commit.to_owned());
                }
            }
        }

        let rules = read_rules_best_effort(
            facts.run.as_ref().and_then(|r| r.worktree.as_deref()),
            facts.run.as_ref().and_then(|r| r.base_commit.as_deref()),
        )
        .await;

        let mut rows = Vec::with_capacity(all_gates.len().saturating_sub(skip));
        for gate in all_gates.iter().skip(skip) {
            let raw_commit = self.resolve_gate_commit(gate, &evidence_commits, &facts.review)?;
            let commit = raw_commit.map(|c| scrub.text(&c, COMMIT_MAX));
            let lane = gate.lane.as_ref().map(|l| scrub.text(l.as_str(), LANE_MAX));
            let rule = gate_rule(gate, &rules, &scrub);
            rows.push(wire::FlowGateProvenanceRow {
                stage: wire_name(&gate.stage),
                rule,
                decider: gate_decider(gate.decided_by).to_owned(),
                outcome: wire_name(&gate.decision),
                commit,
                lane,
                // H1: gate reasons can quote check commands or expectations, so they stay withheld until the task is final.
                reason: finished.then(|| scrub.text(gate.reason.as_str(), TEXT_MAX)),
                at: gate.created_at.as_str().to_owned(),
            });
        }

        Ok(wire::FlowTaskGates {
            crew: facts.task.crew_id,
            task: facts.task.id,
            finished,
            gates: rows,
            truncated,
        })
    }

    fn resolve_gate_commit(
        &self,
        gate: &Gate,
        evidence_commits: &HashMap<String, String>,
        review: &Value,
    ) -> Result<Option<String>> {
        if let Some(commit) = gate
            .evidence
            .iter()
            .rev()
            .find_map(|id| evidence_commits.get(id.as_str()))
        {
            return Ok(Some(commit.clone()));
        }
        if matches!(
            gate.stage,
            GateStage::Review | GateStage::CodeReview | GateStage::SecurityReview
        ) {
            if let Some(commit) = lane_commit(review, gate.subject.as_str())
                .map(str::trim)
                .filter(|c| !c.is_empty())
            {
                return Ok(Some(commit.to_owned()));
            }
            if let Ok(review_evidence) = self.store.crew_evidence(gate.subject.as_str()) {
                for id in gate.evidence.iter().rev() {
                    if let Some(row) = review_evidence.iter().find(|e| e.id == *id) {
                        let commit = row.commit.as_str().trim();
                        if !commit.is_empty() {
                            return Ok(Some(commit.to_owned()));
                        }
                    }
                }
                if let Some(commit) = review_evidence.iter().rev().find_map(|e| {
                    let c = e.commit.as_str().trim();
                    (!c.is_empty()).then(|| c.to_owned())
                }) {
                    return Ok(Some(commit));
                }
            }
            if let Some(lane_name) = gate.lane.as_ref().map(|l| l.as_str())
                && let Some(commit) = latest_lane_commit(review, lane_name)
            {
                return Ok(Some(commit.to_owned()));
            }
        }
        Ok(None)
    }
}

fn gate_decider(decided_by: GateDecider) -> &'static str {
    match decided_by {
        GateDecider::Code => "code",
        GateDecider::ConfirmedFinding => "finding",
        GateDecider::Person => "person",
    }
}

fn gate_rule(gate: &Gate, rules: &[RuleLane], scrub: &Scrub) -> String {
    match gate.stage {
        GateStage::Checks => "Checks".to_owned(),
        GateStage::CodeReview => "Code review".to_owned(),
        GateStage::SecurityReview => "Security review".to_owned(),
        GateStage::FindingCheck => "Finding check".to_owned(),
        GateStage::PrReview => "Pull request review".to_owned(),
        GateStage::Disagreement => "Disagreement".to_owned(),
        GateStage::Merge => "Merge queue".to_owned(),
        GateStage::Review => match gate.lane.as_ref() {
            Some(lane) => {
                let shown = scrub.text(lane.as_str(), LANE_MAX);
                let matched: Vec<&RuleLane> = rules
                    .iter()
                    .filter(|r| r.lane.as_str() == lane.as_str())
                    .collect();
                if matched.is_empty() {
                    format!("Review · {shown}")
                } else if matched.iter().any(|r| r.locked) {
                    format!("Review · {shown} (repo rule, locked)")
                } else {
                    format!("Review · {shown} (repo rule)")
                }
            }
            None => "Review".to_owned(),
        },
    }
}

fn latest_lane_commit<'a>(review: &'a Value, lane_name: &str) -> Option<&'a str> {
    review["lanes"]
        .as_array()?
        .iter()
        .find(|lane| lane["lane"] == lane_name)
        .and_then(|lane| lane["rounds"].as_array()?.last())
        .and_then(|round| round["commit"].as_str())
        .map(str::trim)
        .filter(|c| !c.is_empty())
}

async fn read_rules_best_effort(checkout: Option<&str>, base: Option<&str>) -> Vec<RuleLane> {
    let (Some(checkout), Some(base)) = (checkout, base) else {
        return Vec::new();
    };
    let root = Path::new(checkout);
    if !root.is_dir() {
        return Vec::new();
    }
    super::super::review::read_rules_at(root, base)
        .await
        .unwrap_or_default()
}
