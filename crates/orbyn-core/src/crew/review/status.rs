//! Where a review stands, derived and never stored: which lanes ran in which rounds, what each finding's check
//! says, and whether the finding is open, fixed or regressed. A finding has no state of its own. Its check is a Gate
//! (`finding_check`) and its standing comes from comparing the rounds of its lane by fingerprint. Only a finding a
//! check confirmed, and that is still open, blocks; an unconfirmed or unchecked finding never does.

use std::collections::BTreeMap;

use orbyn_contracts::{CrewError, GateDecision, GateStage};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::leases::internal;
use crate::crew::tool::invalid;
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

impl Core {
    /// What one review run spent, as the result it stored records it. A run that has not ended yet, or whose
    /// engine reports no usage, has nothing to state: the fields stay null rather than zero.
    fn spent_on_review(data: &crate::store::CrewTaskData) -> LaneCost {
        let Some(result) = data.results.last() else {
            return LaneCost {
                runs: 1,
                ..LaneCost::default()
            };
        };
        LaneCost {
            runs: 1,
            turns: result.usage.turns,
            minutes: result.usage.minutes,
            tokens_in: result.usage.tokens_in,
            tokens_out: result.usage.tokens_out,
        }
    }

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

    /// The review of finished work, as the lead reads it.
    pub fn review_status(&self, subject: &str) -> Result<Value, CrewError> {
        let batch = self
            .store
            .crew_flow_batch([subject], crate::store::CrewRead::Review)
            .map_err(internal)?;
        Self::review_from_batch(&batch, subject)
    }

    pub(in crate::crew) fn review_from_batch(
        batch: &crate::store::CrewFlowBatch,
        subject: &str,
    ) -> Result<Value, CrewError> {
        let data = batch.get(subject).map_err(internal)?;
        let reviews = &data.reviews;
        let controls = &data.controls;
        let added_lanes = &data.added_lanes;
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
        let all_findings = &data.findings;
        let cancelled_findings: std::collections::BTreeSet<String> = all_findings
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
        let gates = &data.gates;
        let dismissals: BTreeMap<_, _> = data
            .dismissals
            .iter()
            .map(|d| (d.finding_id.as_str(), d))
            .collect();

        // Lane -> its rounds, with the fingerprints a finished round reported.
        let mut lanes: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut finished: BTreeMap<String, Vec<(u32, Vec<String>)>> = BTreeMap::new();
        let mut seconds = Vec::new();
        // What the lanes cost, per run and in total, and what only the second blind lane cost (#1864).
        let mut lane_cost = LaneCost::default();
        let mut second_cost = LaneCost::default();
        for review in reviews {
            let lane = batch.get(&review.task_id).map_err(internal)?;
            let state = lane.task.as_ref().map_or("gone", |t| t.state.as_str());
            if review.role == "finding_check" {
                if review
                    .check_of
                    .as_deref()
                    .is_some_and(|id| cancelled_findings.contains(id))
                {
                    continue;
                }
                let cost = Self::spent_on_review(lane);
                second_cost.add(cost);
                seconds.push(json!({
                    "finding": review.check_of, "lane": review.lane, "task": review.task_id, "state": state,
                    "cost": cost.value(),
                }));
                continue;
            }
            let cancelled_added = is_cancelled_added(&review.task_id);
            let cost = Self::spent_on_review(lane);
            if !cancelled_added {
                lane_cost.add(cost);
            }
            lanes.entry(review.lane.clone()).or_default().push(json!({
                "round": review.round, "task": review.task_id, "state": state, "commit": review.commit,
                "cancelled_added": cancelled_added,
                "cost": cost.value(),
                "same_engine_as_author": lane.run.as_ref()
                    .is_some_and(|r| r.worker_thread_id.is_some())
                    && lane.routes
                    .iter().any(|d| d.reasons.iter().any(|r| r.code.as_str() == "same_engine_as_author")),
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
            data.fixes
                .iter()
                .find(|(f, _)| f.fix_task_id == task)
                .and_then(|(_, s)| s.as_deref())
                .or_else(|| {
                    batch
                        .get(task)
                        .ok()?
                        .task
                        .as_ref()
                        .map(|t| t.state.as_str())
                })
                .unwrap_or_default()
        };
        // A place is a lane and a file: a reworded claim is the same place. It blocks once a finding there is confirmed,
        // and stops blocking only when a fix that names it, and whose key proves the file changed, has passed and no later
        // finished round reports the place again. A model's silence clears nothing.
        let place =
            |f: &crate::store::StoredFinding| (f.lane.clone(), f.finding.path.as_str().to_owned());
        let mut shown = Vec::new();
        let mut blocked = false;
        for stored in &findings {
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
            let place_fixes: Vec<&crate::store::CrewFix> = data
                .fixes
                .iter()
                .map(|(f, _)| f)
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
                    && data.repros.contains(o.finding.id.as_str())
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
                "id": stored.finding.id,
                "lane": stored.lane,
                "round": stored.round,
                "severity": stored.finding.severity,
                "path": stored.finding.path,
                "line": stored.finding.line,
                "claim": stored.finding.claim,
                "check": check,
                "status": status_name,
                "blocks": blocks,
                "fix_task": fix.map(|f| &f.fix_task_id),
                "loop_stopped": loop_stopped,
                "dismissed": dismissed.map_or(Value::Null, |d| json!({
                    "reason": d.reason,
                    "at": d.created_unix,
                })),
            }));
        }
        let lanes: Vec<Value> = lanes
            .into_iter()
            .map(|(lane, rounds)| {
                let latest = reviews
                    .iter()
                    .filter(|r| {
                        r.role == "review" && r.lane == lane && !is_cancelled_added(&r.task_id)
                    })
                    .max_by_key(|r| r.round);
                let gate = match latest {
                    Some(review) => Self::lane_gate(batch, review, &review.commit, &json!(shown))?,
                    None => None,
                };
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
