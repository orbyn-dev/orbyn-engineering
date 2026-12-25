//! Where a review stands, derived and never stored: which lanes ran in which rounds, what each finding's check
//! says, and whether the finding is open, fixed or regressed. A finding has no state of its own. Its check is a Gate
//! (`finding_check`) and its standing comes from comparing the rounds of its lane by fingerprint. Only a finding a
//! check confirmed, and that is still open, blocks; an unconfirmed or unchecked finding never does.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    CheckOutcome, CrewError, CrewHash, CrewId, CrewObject, CrewResult, CrewToken, Evidence, Gate,
    GateDecider, GateDecision, GateStage, ResultState, RouteDecision,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::leases::{core_author, internal};
use crate::crew::tool::invalid;
use crate::crew::verify::short;
use crate::store::{
    AddedLane, CrewFix, CrewReview, CrewRun, CrewTask, FindingDismissal, FindingRepro,
    ReviewControl, StoredFinding,
};
use crate::tools::mcp::McpBinding;

/// A finding against the later rounds of its lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingStatus {
    /// In the lane's latest finished round, or filed in a round not yet finished.
    Open,
    /// Reported in an earlier round and absent from the lane's latest finished round.
    Fixed,
    /// In the latest finished round after an earlier round had shown it fixed.
    Regressed,
    /// Reported again in a later round; that later finding stands for it.
    Superseded,
}

impl FindingStatus {
    fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Fixed => "fixed",
            Self::Regressed => "regressed",
            Self::Superseded => "superseded",
        }
    }
}

/// What a review run spent, read from the usage its own stored result carries (`crew::settle` writes it from the
/// run's worker thread): turns, wall-clock minutes and the tokens the engine itself reported.
///
/// A fake engine reports no tokens, so `tokens_reported` stays false and a test's number cannot pass for a
/// measurement. `None` is never a zero: a run that has not ended, or an engine that reports nothing, says nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LaneCost {
    runs: u64,
    turns: Option<u64>,
    minutes: Option<u64>,
    tokens_in: Option<u64>,
    tokens_out: Option<u64>,
}

impl LaneCost {
    fn add(&mut self, cost: Self) {
        self.runs = self.runs.saturating_add(cost.runs);
        for (into, from) in [
            (&mut self.turns, cost.turns),
            (&mut self.minutes, cost.minutes),
            (&mut self.tokens_in, cost.tokens_in),
            (&mut self.tokens_out, cost.tokens_out),
        ] {
            if let Some(value) = from {
                *into = Some(into.unwrap_or(0).saturating_add(value));
            }
        }
    }

    /// Whether any run in the total was told a token count by its engine. Only then is a token total a
    /// measurement rather than a test's stand-in.
    fn tokens_reported(self) -> bool {
        self.tokens_in.is_some() || self.tokens_out.is_some()
    }

    fn value(self) -> Value {
        json!({
            "runs": self.runs,
            "turns": self.turns,
            "minutes": self.minutes,
            "tokens_in": self.tokens_in,
            "tokens_out": self.tokens_out,
            "tokens_reported": self.tokens_reported(),
        })
    }
}

/// The standing of a finding of `fingerprint` filed in `round`, given the fingerprints each finished round of
/// its lane reported, oldest first. A round that did not finish counts for nothing.
pub fn status_of(rounds: &[(u32, Vec<String>)], round: u32, fingerprint: &str) -> FindingStatus {
    let Some((latest, reported)) = rounds.last() else {
        return FindingStatus::Open;
    };
    if round > *latest {
        return FindingStatus::Open;
    }
    if !reported.iter().any(|f| f == fingerprint) {
        return FindingStatus::Fixed;
    }
    if round < *latest {
        return FindingStatus::Superseded;
    }
    let seen: Vec<bool> = rounds
        .iter()
        .map(|(_, found)| found.iter().any(|f| f == fingerprint))
        .collect();
    let first = seen.iter().position(|s| *s).unwrap_or(0);
    if seen[first..].iter().any(|s| !*s) {
        FindingStatus::Regressed
    } else {
        FindingStatus::Open
    }
}

struct ReviewBatch {
    reviews: BTreeMap<String, Vec<CrewReview>>,
    controls: BTreeMap<String, Vec<ReviewControl>>,
    added_lanes: BTreeMap<String, Vec<AddedLane>>,
    findings: BTreeMap<String, Vec<StoredFinding>>,
    fixes: BTreeMap<String, Vec<CrewFix>>,
    gates: BTreeMap<String, Vec<Gate>>,
    dismissals: BTreeMap<String, Vec<FindingDismissal>>,
    tasks: BTreeMap<String, CrewTask>,
    results: BTreeMap<String, Vec<CrewResult>>,
    evidence: BTreeMap<String, Vec<Evidence>>,
    runs: BTreeMap<String, CrewRun>,
    routes: BTreeMap<String, Vec<RouteDecision>>,
    repros: BTreeMap<String, FindingRepro>,
}

fn spent_on_review_batch(results: Option<&Vec<CrewResult>>) -> LaneCost {
    let base = LaneCost {
        runs: 1,
        ..LaneCost::default()
    };
    results.and_then(|rs| rs.last()).map_or(base, |r| LaneCost {
        runs: 1,
        turns: r.usage.turns,
        minutes: r.usage.minutes,
        tokens_in: r.usage.tokens_in,
        tokens_out: r.usage.tokens_out,
    })
}

fn slice<'a, T>(m: &'a BTreeMap<String, Vec<T>>, k: &str) -> &'a [T] {
    m.get(k).map_or(&[], Vec::as_slice)
}

fn lane_gate_from_cache(
    rev: &CrewReview,
    findings: &Value,
    finding_lanes: &BTreeMap<String, String>,
    b: &ReviewBatch,
) -> Result<Option<Gate>, CrewError> {
    let Some(task) = b.tasks.get(&rev.task_id) else {
        return Ok(None);
    };
    let Some(passed) = slice(&b.results, &task.id)
        .iter()
        .rfind(|r| r.state == ResultState::Passed)
    else {
        return Ok(None);
    };
    let Some(ro_c) = passed
        .checks
        .iter()
        .find(|c| c.check.as_str() == "chk-read-only")
    else {
        return Ok(None);
    };
    let Some(ro) = slice(&b.evidence, &task.id)
        .iter()
        .find(|e| e.id == ro_c.evidence && e.check == ro_c.check)
    else {
        return Ok(None);
    };
    let valid_run = task.state == "passed"
        && passed.r#final
        && passed.run_id.as_str() == task.run_id
        && passed.brief.as_str() == task.id
        && passed
            .commit
            .as_ref()
            .is_some_and(|c| c.as_str() == rev.commit)
        && ro_c.outcome == CheckOutcome::Pass
        && ro.outcome == CheckOutcome::Pass
        && ro.run_id.as_str() == task.run_id
        && ro.commit.as_str() == rev.commit;
    let held = findings.as_array().into_iter().flatten().any(|f| {
        f["lane"] == rev.lane
            && f["dismissed"].is_null()
            && (f["blocks"] == true || matches!(f["check"].as_str(), Some("unchecked" | "pending")))
    });
    let reason = if !valid_run {
        "The latest round has no completed valid read-only verification."
    } else if held {
        "This lane has a confirmed blocker or findings still awaiting a code-owned check."
    } else {
        "The latest read-only run completed at this commit and no unresolved finding holds the lane. This is not proof of code correctness."
    };
    let subject = b
        .tasks
        .get(&rev.subject_id)
        .ok_or_else(|| invalid("the reviewed task is missing"))?;
    let mut cited = vec![ro.id.clone()];
    let mut created_at = ro.created_at.clone();
    for g in slice(&b.gates, &subject.id)
        .iter()
        .filter(|g| g.stage == GateStage::FindingCheck || g.stage == GateStage::Checks)
    {
        if finding_lanes
            .get(g.subject.as_str())
            .is_some_and(|l| l == &rev.lane)
        {
            for id in &g.evidence {
                if !cited.contains(id) && cited.len() < 64 {
                    cited.push(id.clone());
                }
            }
            if g.created_at.as_str() > created_at.as_str() {
                created_at = g.created_at.clone();
            }
        }
    }
    for d in slice(&b.dismissals, &subject.id)
        .iter()
        .filter(|d| d.lane == rev.lane)
    {
        let at = crate::crew::leases::timestamp(d.created_unix)?;
        if at.as_str() > created_at.as_str() {
            created_at = at;
        }
    }
    let mut gate = Gate {
        v: 0,
        id: CrewHash::new(format!("sha256:{}", "0".repeat(64))).map_err(invalid)?,
        crew_id: CrewId::new(subject.crew_id.clone()).map_err(invalid)?,
        author: core_author(),
        created_at,
        run_id: CrewId::new(subject.run_id.clone()).map_err(invalid)?,
        stage: GateStage::Review,
        subject: CrewHash::new(rev.task_id.clone()).map_err(invalid)?,
        decision: if valid_run && !held {
            GateDecision::Pass
        } else {
            GateDecision::Fail
        },
        decided_by: GateDecider::Code,
        evidence: cited,
        reason: short(reason)?,
        lane: Some(CrewToken::new(rev.lane.clone()).map_err(invalid)?),
    };
    gate.validate()?;
    gate.id = CrewObject::Gate(gate.clone()).computed_id()?;
    Ok(Some(gate))
}

impl Core {
    pub(super) fn crew_status_tool(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let (thread, _) = self.review_lead(binding, "crew_review_status")?;
        let id = args
            .get("task")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("task: required"))?;
        let (subject, _) = self.review_subject(&thread, id)?;
        self.review_status(&subject.id)
    }

    /// Bulk review status hydration for a slice of work-task subject ids (`O(1)` queries).
    pub(in crate::crew) fn review_statuses_by_subjects(
        &self,
        subjects: &[String],
    ) -> Result<BTreeMap<String, Value>, CrewError> {
        if subjects.is_empty() {
            return Ok(BTreeMap::new());
        }
        let s = &self.store;
        let reviews = s.crew_reviews_by_tasks(subjects).map_err(internal)?;
        let controls = s
            .crew_review_controls_by_tasks(subjects)
            .map_err(internal)?;
        let added_lanes = s.crew_added_lanes_by_tasks(subjects).map_err(internal)?;
        let findings = s.crew_findings_by_tasks(subjects).map_err(internal)?;
        let fixes = s.crew_fixes_by_tasks(subjects).map_err(internal)?;
        let gates = s.crew_gates_by_tasks(subjects).map_err(internal)?;
        let dismissals = s
            .crew_finding_dismissals_by_tasks(subjects)
            .map_err(internal)?;
        let rtids: Vec<String> = reviews
            .values()
            .flatten()
            .map(|r| r.task_id.clone())
            .collect();
        let mut all_ids = rtids.clone();
        all_ids.extend(fixes.values().flatten().map(|f| f.fix_task_id.clone()));
        all_ids.extend(reviews.keys().cloned());
        let fids: Vec<String> = findings
            .values()
            .flatten()
            .map(|f| f.finding.id.as_str().to_owned())
            .collect();
        let batch = ReviewBatch {
            tasks: s.crew_tasks_by_ids(&all_ids).map_err(internal)?,
            results: s.crew_results_by_tasks(&rtids).map_err(internal)?,
            evidence: s.crew_evidence_by_tasks(&rtids).map_err(internal)?,
            runs: s.crew_runs_by_tasks(&rtids).map_err(internal)?,
            routes: s.crew_route_decisions_by_tasks(&rtids).map_err(internal)?,
            repros: s.crew_finding_repros_by_findings(&fids).map_err(internal)?,
            reviews,
            controls,
            added_lanes,
            findings,
            fixes,
            gates,
            dismissals,
        };
        subjects
            .iter()
            .map(|sub| Ok((sub.clone(), Self::review_status_with_batch(sub, &batch)?)))
            .collect()
    }

    /// The review of finished work, as the lead reads it.
    pub fn review_status(&self, subject: &str) -> Result<Value, CrewError> {
        Ok(self
            .review_statuses_by_subjects(&[subject.to_owned()])?
            .remove(subject)
            .unwrap_or_default())
    }

    fn review_status_with_batch(subject: &str, batch: &ReviewBatch) -> Result<Value, CrewError> {
        let reviews = slice(&batch.reviews, subject);
        let controls = slice(&batch.controls, subject);
        let added_lanes = slice(&batch.added_lanes, subject);
        let is_cancelled_added = |task_id: &str| {
            added_lanes
                .iter()
                .any(|a| a.state == "cancelled" && a.lane_task_id.as_deref() == Some(task_id))
        };
        // What an independent second review filed is evidence for a check, not a finding of the lane.
        let second_runs: Vec<&str> = reviews
            .iter()
            .filter(|r| r.role == "finding_check")
            .map(|r| r.task_id.as_str())
            .collect();
        let all_findings = slice(&batch.findings, subject);
        let finding_lanes: BTreeMap<String, String> = all_findings
            .iter()
            .map(|f| (f.finding.id.as_str().to_owned(), f.lane.clone()))
            .collect();
        let cancelled_findings: BTreeSet<String> = all_findings
            .iter()
            .filter(|f| {
                !second_runs.contains(&f.task_id.as_str()) && is_cancelled_added(&f.task_id)
            })
            .map(|f| f.finding.id.as_str().to_owned())
            .collect();
        let findings: Vec<_> = all_findings
            .iter()
            .filter(|f| {
                !second_runs.contains(&f.task_id.as_str()) && !is_cancelled_added(&f.task_id)
            })
            .collect();
        let fixes = slice(&batch.fixes, subject);
        let gates = slice(&batch.gates, subject);
        let dismissals: BTreeMap<String, FindingDismissal> = slice(&batch.dismissals, subject)
            .iter()
            .map(|d| (d.finding_id.clone(), d.clone()))
            .collect();

        // Lane -> its rounds, with the fingerprints a finished round reported.
        let mut lanes: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut finished: BTreeMap<String, Vec<(u32, Vec<String>)>> = BTreeMap::new();
        let mut seconds = Vec::new();
        // What the lanes cost, per run and in total, and what only the second blind lane cost (#1864).
        let mut lane_cost = LaneCost::default();
        let mut second_cost = LaneCost::default();
        for review in reviews {
            let state = batch
                .tasks
                .get(&review.task_id)
                .map_or_else(|| "gone".to_owned(), |t| t.state.clone());
            if review.role == "finding_check" {
                if review
                    .check_of
                    .as_deref()
                    .is_some_and(|id| cancelled_findings.contains(id))
                {
                    continue;
                }
                let cost = spent_on_review_batch(batch.results.get(&review.task_id));
                second_cost.add(cost);
                seconds.push(json!({
                    "finding": review.check_of, "lane": review.lane, "task": review.task_id, "state": state,
                    "cost": cost.value(),
                }));
                continue;
            }
            let cancelled_added = is_cancelled_added(&review.task_id);
            let cost = spent_on_review_batch(batch.results.get(&review.task_id));
            if !cancelled_added {
                lane_cost.add(cost);
            }
            lanes.entry(review.lane.clone()).or_default().push(json!({
                "round": review.round, "task": review.task_id, "state": state, "commit": review.commit,
                "cancelled_added": cancelled_added,
                "cost": cost.value(),
                "same_engine_as_author": batch.runs.get(&review.task_id)
                    .is_some_and(|r| r.worker_thread_id.is_some())
                    && batch.routes.get(&review.task_id)
                    .is_some_and(|ds| ds.iter().any(|d| d.reasons.iter().any(|r| r.code.as_str() == "same_engine_as_author"))),
            }));
            if state == "passed" && !cancelled_added {
                let prints = findings
                    .iter()
                    .filter(|f| f.task_id == review.task_id)
                    .map(|f| f.fingerprint.clone())
                    .collect();
                finished
                    .entry(review.lane.clone())
                    .or_default()
                    .push((review.round, prints));
            }
        }
        for rounds in finished.values_mut() {
            rounds.sort_by_key(|(round, _)| *round);
        }

        let decision = |finding: &str| {
            gates
                .iter()
                .find(|g| g.stage == GateStage::FindingCheck && g.subject.as_str() == finding)
                .map(|g| g.decision)
        };
        let waiting = |finding: &str| {
            seconds.iter().any(|s| {
                // A second review that could not be routed (`needs_person`) is not running, and does not hold the check.
                s["finding"] == finding
                    && matches!(s["state"].as_str(), Some(state) if !crate::crew::lifecycle::is_final(state) && state != "needs_person")
            })
        };
        let state_of = |task: &str| {
            batch
                .tasks
                .get(task)
                .map_or_else(String::new, |t| t.state.clone())
        };
        // A place is a lane and a file: a reworded claim is the same place. It blocks once a finding there is confirmed,
        // and stops blocking only when a fix that names it, and whose key proves the file changed, has passed and no later
        // finished round reports the place again. A model's silence clears nothing.
        let place =
            |f: &crate::store::StoredFinding| (f.lane.clone(), f.finding.path.as_str().to_owned());
        let mut shown = Vec::new();
        let mut blocked = false;
        for stored in &findings {
            let stored = *stored;
            let here = place(stored);
            let cluster: Vec<&crate::store::StoredFinding> = findings
                .iter()
                .copied()
                .filter(|o| place(o) == here)
                .collect();
            let confirmed = cluster.iter().any(|o| {
                !dismissals.contains_key(o.finding.id.as_str())
                    && decision(o.finding.id.as_str()) == Some(GateDecision::Confirmed)
            });
            let place_fixes: Vec<&crate::store::CrewFix> = fixes
                .iter()
                .filter(|f| {
                    cluster
                        .iter()
                        .any(|o| o.finding.id.as_str() == f.finding_id)
                })
                .collect();
            let fix_round = place_fixes
                .iter()
                .filter(|f| state_of(&f.fix_task_id) == "passed")
                .filter_map(|f| {
                    cluster
                        .iter()
                        .find(|o| o.finding.id.as_str() == f.finding_id)
                })
                .map(|o| o.round)
                .max();
            let reappeared = fix_round.is_some_and(|round| {
                cluster
                    .iter()
                    .any(|o| o.round > round && state_of(&o.task_id) == "passed")
            });
            // A fix clears a place only if a confirmed finding there has a repro: the lead's repro was in the fix's key, or the
            // lead supplied one that passed after it. A finding confirmed by agreement alone has none, so it keeps blocking.
            let proven = cluster.iter().any(|o| {
                !dismissals.contains_key(o.finding.id.as_str())
                    && decision(o.finding.id.as_str()) == Some(GateDecision::Confirmed)
                    && batch.repros.contains_key(o.finding.id.as_str())
            });
            let blocks_place = confirmed && (fix_round.is_none() || !proven || reappeared);
            let own = decision(stored.finding.id.as_str());
            let check = match (own, confirmed) {
                (Some(GateDecision::Confirmed), _) | (None, true) => "confirmed",
                (Some(_), _) => "unconfirmed",
                (None, false) if waiting(stored.finding.id.as_str()) => "pending",
                (None, false) => "unchecked",
            };
            let status = status_of(
                finished.get(&stored.lane).map_or(&[][..], Vec::as_slice),
                stored.round,
                &stored.fingerprint,
            );
            let latest = cluster
                .last()
                .is_some_and(|o| o.finding.id == stored.finding.id);
            let cleared = fix_round.is_some_and(|r| stored.round <= r) && proven && !reappeared;
            let status_name = match status {
                _ if cleared => "fixed",
                // Absent from a later round with no fix that proves it: unreported, still what it was.
                FindingStatus::Fixed => "unreported",
                other => other.name(),
            };
            let dismissed = dismissals.get(stored.finding.id.as_str());
            let blocks = dismissed.is_none() && blocks_place && latest && check == "confirmed";
            blocked |= blocks;
            let fix = place_fixes.first();
            let loop_stopped =
                blocks && fix.is_some_and(|f| f.finding_id != stored.finding.id.as_str());
            let status_name = if dismissed.is_some() {
                "dismissed"
            } else {
                status_name
            };
            shown.push(json!({
                "id": stored.finding.id, "lane": stored.lane, "round": stored.round,
                "severity": stored.finding.severity, "path": stored.finding.path,
                "line": stored.finding.line, "claim": stored.finding.claim,
                "check": check, "status": status_name, "blocks": blocks,
                "fix_task": fix.map(|f| &f.fix_task_id), "loop_stopped": loop_stopped,
                "dismissed": dismissed.map_or(Value::Null, |d| json!({
                    "reason": d.reason, "at": d.created_unix,
                })),
            }));
        }
        let shown_val = json!(shown);
        let lanes: Vec<Value> = lanes
            .into_iter()
            .map(|(lane, rounds)| {
                let latest = reviews
                    .iter()
                    .filter(|r| {
                        r.role == "review" && r.lane == lane && !is_cancelled_added(&r.task_id)
                    })
                    .max_by_key(|r| r.round);
                let gate = latest
                    .map(|r| lane_gate_from_cache(r, &shown_val, &finding_lanes, batch))
                    .transpose()?
                    .flatten();
                let removed = controls
                    .iter()
                    .any(|c| c.kind == "remove_lane" && c.state == "removed" && c.lane == lane);
                Ok(json!({ "lane": lane, "rounds": rounds, "gate": gate, "removed": removed }))
            })
            .collect::<Result<_, CrewError>>()?;
        Ok(json!({
            "task": subject,
            "lanes": lanes,
            "second_reviews": seconds,
            "findings": shown,
            "blocked": blocked,
            "controls": controls,
            "cost": { "lanes": lane_cost.value(), "second_lane": second_cost.value() },
        }))
    }
}
