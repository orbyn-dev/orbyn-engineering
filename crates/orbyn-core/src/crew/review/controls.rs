//! Person-owned review controls. HTTP supplies no actor or authorization flag;
//! no model tool can answer consent or waive a required lane.

use std::sync::Arc;

use orbyn_contracts::{AuthState, CrewError, CrewToken, RouteDecision, RouteRole, Thread};
use serde_json::{Value, json};

use super::lanes::{ReviewRunOptions, ReviewRunRequest, Run, lane_locked};
use super::rules::read_rules_at;
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::crew::leases::internal;
use crate::crew::router::{RouteFailure, RouteInput, route};
use crate::crew::score::EvalHistory;
use crate::crew::tool::{invalid, stamp_now};
use crate::error::{CoreError, Result};
use crate::store::{AddedLane, CrewReview, ReviewConsent, ReviewControl};

fn core_error(error: CrewError) -> CoreError {
    CoreError::Invalid(error.message)
}

fn same_engine(decision: &RouteDecision) -> bool {
    decision
        .reasons
        .iter()
        .any(|r| r.code.as_str() == "same_engine_as_author")
}

impl Core {
    pub(crate) fn review_lane_removed(&self, subject: &str, lane: &str) -> Result<bool> {
        Ok(self
            .store
            .crew_review_controls(subject)?
            .iter()
            .any(|c| c.kind == "remove_lane" && c.state == "removed" && c.lane == lane))
    }

    /// UI's local-person boundary. Stored scope is returned for display, never
    /// accepted back from the client as a grant.
    pub fn crew_review_controls(&self, subject: &str) -> Result<Value> {
        self.crew_preview_only()?;
        let controls = self.store.crew_review_controls(subject)?;
        Ok(json!({"task":subject,"controls":controls}))
    }

    /// Once or wait, for the exact current request. Allow starts a new separate
    /// reviewer run through normal admission; it never reopens a finished run.
    pub async fn crew_review_consent(
        self: &Arc<Self>,
        subject: &str,
        body: &Value,
    ) -> Result<Value> {
        self.crew_preview_only()?;
        let fields = body
            .as_object()
            .ok_or_else(|| CoreError::Invalid("an object is required".into()))?;
        if fields
            .keys()
            .any(|k| !["request", "choice"].contains(&k.as_str()))
        {
            return Err(CoreError::Invalid(
                "only request and choice are accepted".into(),
            ));
        }
        let id = body["request"]
            .as_str()
            .ok_or_else(|| CoreError::Invalid("request is required".into()))?;
        let allow = match body["choice"].as_str() {
            Some("once") => true,
            Some("wait") => false,
            _ => return Err(CoreError::Invalid("choice is once or wait".into())),
        };
        let request = self
            .store
            .crew_review_controls(subject)?
            .into_iter()
            .find(|c| c.id == id && c.kind == "same_engine")
            .ok_or_else(|| CoreError::NotFound("review consent".into()))?;
        let run = self
            .store
            .crew_run(subject)?
            .ok_or_else(|| CoreError::NotFound("crew run".into()))?;
        let thread = self.store.thread(&run.lead_thread_id)?;
        let (task, _) = self.review_subject(&thread, subject).map_err(core_error)?;
        let thread = self
            .correction_review_thread(&thread, subject)
            .await
            .map_err(core_error)?;
        let latest = self
            .store
            .crew_reviews_of(subject)?
            .iter()
            .filter(|r| r.role == "review" && r.lane == request.lane)
            .map(|r| r.round)
            .max()
            .unwrap_or(0);
        let head = crate::source_control::git::git_hardened(
            std::path::Path::new(&thread.cwd),
            &["rev-parse", "HEAD"],
        )
        .await?;
        if request.round != latest + 1
            || request.commit != crate::source_control::git::text(&head)
            || self.review_lane_removed(subject, &request.lane)?
        {
            return Err(CoreError::Invalid("this review consent is stale".into()));
        }
        let answered = self
            .store
            .answer_review_consent(id, allow, crate::util::unix_now())?;
        if !allow {
            return Ok(
                json!({"task":subject,"subject":subject,"request":id,"state":"wait","consent":answered,"started":false}),
            );
        }
        let stamper = self
            .review_stamper(&thread, &thread.engine)
            .map_err(core_error)?;
        let mut answer = self
            .start_review_run(
                &thread,
                &stamper,
                &task,
                &CrewToken::new(request.lane).map_err(CoreError::Invalid)?,
                &request.commit,
                Run::Lane,
            )
            .await
            .map_err(core_error)?;
        answer["subject"] = json!(subject);
        answer["request"] = json!(id);
        answer["started"] = json!(answer["worker"].is_string() && answer["routed"] == true);
        Ok(answer)
    }

    /// A person may waive an unlocked required lane for this subject. The rule
    /// comes from its pinned base; a dirty rule file cannot loosen it.
    pub async fn crew_remove_review_lane(&self, subject: &str, body: &Value) -> Result<Value> {
        self.crew_preview_only()?;
        let fields = body
            .as_object()
            .ok_or_else(|| CoreError::Invalid("an object is required".into()))?;
        if fields
            .keys()
            .any(|k| !["lane", "reason"].contains(&k.as_str()))
        {
            return Err(CoreError::Invalid(
                "only lane and reason are accepted".into(),
            ));
        }
        let lane = CrewToken::new(body["lane"].as_str().unwrap_or_default())
            .map_err(CoreError::Invalid)?;
        let reason = body["reason"].as_str().unwrap_or_default().trim();
        if reason.is_empty() || reason.chars().count() > 1000 {
            return Err(CoreError::Invalid("reason is 1 to 1000 characters".into()));
        }
        refuse_secret(body).map_err(core_error)?;
        let _held = self.crew_starts.lock().await;
        let run = self
            .store
            .crew_run(subject)?
            .ok_or_else(|| CoreError::NotFound("crew run".into()))?;
        let thread = self.store.thread(&run.lead_thread_id)?;
        self.review_subject(&thread, subject).map_err(core_error)?;
        refuse_leak(
            body,
            &self.crew_key_needles(&thread.id).map_err(core_error)?,
        )
        .map_err(core_error)?;
        let base = run
            .base_commit
            .ok_or_else(|| CoreError::Invalid("the task has no pinned base".into()))?;
        let rules = read_rules_at(std::path::Path::new(&thread.cwd), &base)
            .await
            .map_err(CoreError::Invalid)?;
        if rules.iter().any(|r| r.lane == lane && r.locked) {
            return Err(CoreError::Invalid("a locked lane cannot be removed".into()));
        }
        if !rules.iter().any(|r| r.lane == lane)
            && ![super::CODE_LANE, super::SECURITY_LANE].contains(&lane.as_str())
        {
            return Err(CoreError::Invalid("this is not a required lane".into()));
        }
        self.store.remove_review_lane(
            subject,
            lane.as_str(),
            &base,
            reason,
            crate::util::unix_now(),
        )?;
        let receipt = self
            .store
            .crew_review_controls(subject)?
            .into_iter()
            .find(|r| r.kind == "remove_lane" && r.state == "removed" && r.lane == lane.as_str())
            .ok_or_else(|| CoreError::Internal("the lane removal receipt is missing".into()))?;
        Ok(
            json!({"task":subject,"receipt":orbyn_contracts::CrewLaneRemovalReceipt {id:receipt.id,lane:receipt.lane,reason:receipt.reason},"controls":self.store.crew_review_controls(subject)?}),
        )
    }

    /// A person may dismiss a finding as not a problem with an optional one-line reason.
    /// Never runs a model, never modifies stored findings, and writes the audit row first.
    pub async fn crew_dismiss_finding(&self, finding_id: &str, body: &Value) -> Result<Value> {
        self.crew_preview_only()?;
        let finding = orbyn_contracts::CrewHash::new(finding_id).map_err(CoreError::Invalid)?;
        let fields = body
            .as_object()
            .ok_or_else(|| CoreError::Invalid("an object is required".into()))?;
        if fields.keys().any(|k| k != "reason") {
            return Err(CoreError::Invalid("only reason is accepted".into()));
        }
        let reason = match fields.get("reason") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                if raw.contains('\n') || raw.contains('\r') {
                    return Err(CoreError::Invalid("reason must be a single line".into()));
                }
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > 200 {
                    return Err(CoreError::Invalid(
                        "reason is at most 200 characters".into(),
                    ));
                } else {
                    Some(trimmed.to_owned())
                }
            }
            Some(_) => return Err(CoreError::Invalid("reason must be a string".into())),
        };
        refuse_secret(body).map_err(core_error)?;
        let _held = self.crew_starts.lock().await;
        let stored = self
            .store
            .crew_finding(finding.as_str())?
            .ok_or_else(|| CoreError::NotFound("finding".into()))?;
        if self
            .store
            .crew_review(&stored.task_id)?
            .is_some_and(|r| r.role == "finding_check")
        {
            return Err(CoreError::NotFound("finding".into()));
        }
        let run = self
            .store
            .crew_run(&stored.subject_id)?
            .ok_or_else(|| CoreError::NotFound("crew run".into()))?;
        let thread = self.store.thread(&run.lead_thread_id)?;
        self.review_subject(&thread, &stored.subject_id)
            .map_err(core_error)?;
        refuse_leak(
            body,
            &self.crew_key_needles(&thread.id).map_err(core_error)?,
        )
        .map_err(core_error)?;
        let dismissal = self.store.dismiss_crew_finding(
            &stored.subject_id,
            finding.as_str(),
            &stored.lane,
            reason.as_deref(),
            crate::util::unix_now(),
        )?;
        self.snapshot_review_gates(&stored.subject_id)
            .map_err(core_error)?;
        Ok(json!({
            "task": stored.subject_id,
            "finding": dismissal.finding_id,
            "lane": dismissal.lane,
            "dismissal": {
                "reason": dismissal.reason,
                "at": dismissal.created_unix,
            },
        }))
    }

    /// Person-owned addition or queueing of a review lane (`lane-add` / `lane-after-pass`).
    pub async fn crew_add_review_lane(
        self: &Arc<Self>,
        subject: &str,
        body: &Value,
    ) -> Result<Value> {
        self.crew_preview_only()?;
        crate::crew::valid_id(subject)?;
        let fields = body
            .as_object()
            .ok_or_else(|| CoreError::Invalid("an object is required".into()))?;
        if let Some(extra) = fields.keys().find(|k| {
            !["role", "lane", "engine", "tier", "instructions", "when"].contains(&k.as_str())
        }) {
            return Err(CoreError::Invalid(format!("{extra}: not accepted")));
        }
        let role_field = match fields.get("role") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err(CoreError::Invalid("role must be a string".into())),
        };
        let lane_field = match fields.get("lane") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err(CoreError::Invalid("lane must be a string".into())),
        };
        if let (Some(role), Some(lane)) = (role_field, lane_field)
            && role != lane
        {
            return Err(CoreError::Invalid(
                "role and lane must match when both are provided".into(),
            ));
        }
        let raw_lane = role_field.or(lane_field).unwrap_or_default();
        let lane = CrewToken::new(raw_lane).map_err(CoreError::Invalid)?;
        let instructions = match fields.get("instructions") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.chars().count() > 1000 {
                    return Err(CoreError::Invalid(
                        "instructions must be 1 to 1000 characters".into(),
                    ));
                }
                Some(trimmed.to_owned())
            }
            Some(_) => return Err(CoreError::Invalid("instructions must be a string".into())),
        };
        let engine = match fields.get("engine") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                Some(CrewToken::new(raw.trim()).map_err(CoreError::Invalid)?)
            }
            Some(_) => return Err(CoreError::Invalid("engine must be a string".into())),
        };
        let (requested_tier, route_tier) = match fields.get("tier") {
            None | Some(Value::Null) => (None, None),
            Some(Value::String(s)) if s == "standard" => (
                Some("standard".to_owned()),
                Some(orbyn_contracts::RouteTier::Worker),
            ),
            Some(Value::String(s)) if s == "lead" => (
                Some("lead".to_owned()),
                Some(orbyn_contracts::RouteTier::Lead),
            ),
            Some(_) => return Err(CoreError::Invalid("tier must be standard or lead".into())),
        };
        let when_mode = match fields.get("when") {
            None | Some(Value::Null) => "now",
            Some(Value::String(s)) if s == "now" => "now",
            Some(Value::String(s)) if s == "next_round" => "next_round",
            Some(_) => return Err(CoreError::Invalid("when must be now or next_round".into())),
        };
        refuse_secret(body).map_err(core_error)?;

        let held = self.crew_starts.lock().await;
        let task = self
            .store
            .crew_task(subject)?
            .ok_or_else(|| CoreError::NotFound("crew task".into()))?;
        let run = self
            .store
            .crew_run(subject)?
            .ok_or_else(|| CoreError::NotFound("crew run".into()))?;
        let lead_thread = self.store.thread(&run.lead_thread_id)?;
        self.review_subject(&lead_thread, subject)
            .map_err(core_error)?;
        refuse_leak(
            body,
            &self.crew_key_needles(&lead_thread.id).map_err(core_error)?,
        )
        .map_err(core_error)?;
        let thread = self
            .correction_review_thread(&lead_thread, subject)
            .await
            .map_err(core_error)?;
        let cwd = std::path::PathBuf::from(&thread.cwd);

        if requested_tier.as_deref() == Some("standard")
            && (lane.as_str() == super::SECURITY_LANE
                || lane_locked(&cwd, run.base_commit.as_deref(), &lane).await)
        {
            return Err(CoreError::Invalid(
                "security and locked lanes require the lead tier".into(),
            ));
        }

        let engine_check = if let Some(eng) = &engine {
            let machine = self.crew_machine(Some(&thread.project_id)).await?;
            if !machine.views.iter().any(|v| v.id == *eng) {
                return Err(CoreError::Invalid(format!(
                    "engine: {eng} is not a configured engine"
                )));
            }
            Some((eng, machine))
        } else {
            None
        };

        if self.store.crew_merge(subject)?.is_some()
            || self
                .store
                .merge_entry(subject)?
                .is_some_and(|e| matches!(e.state.as_str(), "merged" | "merging"))
        {
            return Err(CoreError::Refused {
                status: 409,
                code: "task_ended",
                message: "Cannot add a review lane to a task that has already merged.".into(),
                detail: Value::Null,
            });
        }
        if matches!(task.state.as_str(), "stopped" | "cancelled") {
            return Err(CoreError::Refused {
                status: 409,
                code: "task_ended",
                message: format!("Cannot add a review lane to a {} task.", task.state),
                detail: Value::Null,
            });
        }
        if when_mode == "now" && task.state != "passed" {
            return Err(CoreError::Refused {
                status: 409,
                code: "task_not_passed",
                message: format!(
                    "Task is {}; wait until it passes or queue with when: next_round.",
                    task.state
                ),
                detail: Value::Null,
            });
        }

        let reviews = self.store.crew_reviews_of(subject)?;
        let added_lanes = self.store.crew_added_lanes(subject)?;
        let mut distinct = std::collections::BTreeSet::new();
        for a in added_lanes.iter().filter(|a| a.state != "cancelled") {
            distinct.insert(a.lane.as_str());
        }
        for r in reviews.iter().filter(|r| {
            r.role == "review"
                && !added_lanes.iter().any(|a| {
                    a.state == "cancelled" && a.lane_task_id.as_deref() == Some(r.task_id.as_str())
                })
        }) {
            distinct.insert(r.lane.as_str());
        }
        if distinct.len() >= crate::crew::flow::LANES_MAX && !distinct.contains(lane.as_str()) {
            return Err(CoreError::Refused {
                status: 409,
                code: "lane_limit",
                message: format!(
                    "This task already has the maximum {} review lanes.",
                    crate::crew::flow::LANES_MAX
                ),
                detail: Value::Null,
            });
        }

        if self.review_lane_removed(subject, lane.as_str())? {
            return Err(CoreError::Refused {
                status: 409,
                code: "lane_removed",
                message: "This lane was removed by a person.".into(),
                detail: Value::Null,
            });
        }

        if let Some((eng, machine)) = engine_check
            && let Some(chosen_view) = machine.views.iter().find(|v| v.id == *eng)
        {
            let author_engine = self
                .store
                .crew_route_decisions(subject)?
                .last()
                .map(|d| d.engine.clone());
            if let Some(author) = author_engine {
                let author_family = machine
                    .views
                    .iter()
                    .find(|v| v.id == author)
                    .map_or_else(|| author.as_str().to_owned(), |v| v.family.clone());
                let is_same_engine = *eng == author || chosen_view.family == author_family;
                if is_same_engine {
                    let other_distinct_available = machine.views.iter().any(|v| {
                        v.family != author_family
                            && !v.turned_off
                            && v.installed
                            && v.crew_refusal.is_none()
                            && matches!(
                                v.auth,
                                AuthState::LoggedIn | AuthState::NotApplicable | AuthState::Unknown
                            )
                    });
                    let security_disallows_same = lane.as_str() == super::SECURITY_LANE
                        && self.crew_autopilot_mode(&thread.project_id, &thread.id) != Mode::Full;
                    if other_distinct_available || security_disallows_same {
                        return Err(CoreError::Refused {
                            status: 409,
                            code: "same_engine_conflict",
                            message: format!(
                                "Reviewer engine {eng} matches the builder engine; choose a distinct engine for cross-engine review."
                            ),
                            detail: Value::Null,
                        });
                    }
                }
            }
        }

        let group_is_security = lane.as_str() == super::SECURITY_LANE;
        let current_commit = if task.state == "passed" {
            if when_mode == "now" {
                Some(self.review_commit(&task, &cwd).await.map_err(core_error)?)
            } else {
                self.review_commit(&task, &cwd).await.ok()
            }
        } else {
            None
        };
        let after_pass = if let Some(current_commit) = current_commit.as_deref() {
            let controls = self.store.crew_review_controls(subject)?;
            let mut all_latest_round: std::collections::BTreeMap<&str, u32> =
                std::collections::BTreeMap::new();
            let mut latest_by_lane: std::collections::BTreeMap<&str, &CrewReview> =
                std::collections::BTreeMap::new();
            for r in reviews.iter().filter(|r| r.role == "review") {
                let entry = all_latest_round.entry(r.lane.as_str()).or_insert(0);
                *entry = (*entry).max(r.round);
                if (r.lane == super::SECURITY_LANE) != group_is_security {
                    continue;
                }
                if added_lanes.iter().any(|a| {
                    a.state == "cancelled" && a.lane_task_id.as_deref() == Some(r.task_id.as_str())
                }) {
                    continue;
                }
                if controls
                    .iter()
                    .any(|c| c.kind == "remove_lane" && c.state == "removed" && c.lane == r.lane)
                {
                    continue;
                }
                let replace = latest_by_lane
                    .get(r.lane.as_str())
                    .is_none_or(|prev| r.round > prev.round);
                if replace {
                    latest_by_lane.insert(r.lane.as_str(), r);
                }
            }
            let pending_consent_in_group = controls.iter().any(|c| {
                c.kind == "same_engine"
                    && matches!(c.state.as_str(), "waiting" | "wait" | "allowed")
                    && (c.lane == super::SECURITY_LANE) == group_is_security
                    && !controls.iter().any(|r| {
                        r.kind == "remove_lane" && r.state == "removed" && r.lane == c.lane
                    })
                    && c.round == all_latest_round.get(c.lane.as_str()).copied().unwrap_or(0) + 1
            });
            let mut all_passed = !latest_by_lane.is_empty();
            for review in latest_by_lane.values() {
                let gate = self
                    .review_lane_gate(subject, &review.lane, current_commit)
                    .map_err(core_error)?;
                if !matches!(
                    gate.as_ref().map(|g| &g.decision),
                    Some(orbyn_contracts::GateDecision::Pass)
                ) {
                    all_passed = false;
                    break;
                }
            }
            all_passed && !pending_consent_in_group
        } else {
            false
        };

        if when_mode == "next_round" {
            if added_lanes.iter().any(|a| {
                a.state == "queued" && a.when_mode == "next_round" && a.lane == lane.as_str()
            }) {
                return Err(CoreError::Refused {
                    status: 409,
                    code: "lane_already_queued",
                    message: format!("Lane {lane} is already queued for the next round."),
                    detail: Value::Null,
                });
            }
            let now = crate::util::unix_now();
            let entry = AddedLane {
                id: crate::util::new_id(),
                subject_id: subject.to_owned(),
                lane: lane.as_str().to_owned(),
                instructions,
                requested_engine: engine.map(|e| e.as_str().to_owned()),
                requested_tier,
                when_mode: "next_round".to_owned(),
                after_pass,
                lane_task_id: None,
                state: "queued".to_owned(),
                actor: "person".to_owned(),
                created_unix: now,
                updated_unix: now,
            };
            let stored = self.store.insert_added_lane(&entry)?;
            return Ok(json!({
                "task": subject,
                "id": stored.id,
                "lane": stored.lane,
                "when": "next_round",
                "state": "queued",
                "after_pass": stored.after_pass,
                "added_by": "person",
                "started": false,
            }));
        }

        let commit = current_commit
            .ok_or_else(|| CoreError::Invalid("the passed task has no commit to review".into()))?;
        let stamper = self
            .review_stamper(&thread, &thread.engine)
            .map_err(core_error)?;
        let options = ReviewRunOptions {
            instructions: instructions.clone(),
            engine: engine.clone(),
            tier: route_tier,
            person_added: true,
        };
        let now = crate::util::unix_now();
        let entry = AddedLane {
            id: crate::util::new_id(),
            subject_id: subject.to_owned(),
            lane: lane.as_str().to_owned(),
            instructions,
            requested_engine: engine.map(|e| e.as_str().to_owned()),
            requested_tier,
            when_mode: "now".to_owned(),
            after_pass,
            lane_task_id: None,
            state: "queued".to_owned(),
            actor: "person".to_owned(),
            created_unix: now,
            updated_unix: now,
        };
        let stored = self.store.insert_added_lane(&entry)?;
        // Release crew_starts before launch_crew_task acquires it.
        drop(held);
        let mut answer = match Box::pin(self.start_review_run_with(ReviewRunRequest {
            thread: &thread,
            stamper: &stamper,
            subject: &task,
            lane: &lane,
            commit: &commit,
            kind: Run::Lane,
            options: &options,
        }))
        .await
        {
            Ok(answer) => answer,
            Err(error) => {
                let _ = self.store.delete_unlaunched_added_lane(&stored.id);
                return Err(core_error(error));
            }
        };

        if answer["routed"] == true
            && (answer["worker"].is_object() || answer["worker"].is_string())
        {
            let Some(lane_task_id) = answer["task"].as_str().map(str::to_owned).or_else(|| {
                self.store
                    .crew_reviews_of(subject)
                    .ok()?
                    .into_iter()
                    .filter(|r| r.role == "review" && r.lane == lane.as_str())
                    .max_by_key(|r| r.round)
                    .map(|r| r.task_id)
            }) else {
                let _ = self.store.delete_unlaunched_added_lane(&stored.id);
                return Err(CoreError::Internal(
                    "launched review lane has no task id".into(),
                ));
            };
            if let Err(error) = self.store.mark_added_lane_launched(
                &stored.id,
                &lane_task_id,
                crate::util::unix_now(),
            ) {
                if let Some(lane_task) = self.store.crew_task(&lane_task_id)?
                    && !crate::crew::lifecycle::is_final(&lane_task.state)
                {
                    let _ = self
                        .crew_cancel_task(
                            &lane_task_id,
                            Some("Added lane launch aborted"),
                            "person",
                        )
                        .await;
                }
                let _ = self.store.delete_unlaunched_added_lane(&stored.id);
                return Err(error);
            }
            let lane_row = self
                .crew_flow_task(subject)?
                .lanes
                .into_iter()
                .find(|l| l.task == lane_task_id);
            answer["id"] = json!(stored.id);
            answer["task"] = json!(subject);
            answer["lane"] = json!(stored.lane);
            answer["lane_task_id"] = json!(lane_task_id);
            answer["lane_row"] = serde_json::to_value(lane_row)?;
            answer["added_by"] = json!("person");
            answer["after_pass"] = json!(stored.after_pass);
            answer["when"] = json!("now");
            answer["started"] = json!(true);
            return Ok(answer);
        }

        if let Some(lane_task_id) = answer["task"].as_str().map(str::to_owned) {
            if let Err(error) = self.store.mark_added_lane_launched(
                &stored.id,
                &lane_task_id,
                crate::util::unix_now(),
            ) {
                let _ = self.store.delete_unlaunched_added_lane(&stored.id);
                return Err(error);
            }
            answer["id"] = json!(stored.id);
            answer["lane_task_id"] = json!(lane_task_id);
            answer["added_by"] = json!("person");
            answer["when"] = json!("now");
        } else {
            let _ = self.store.delete_unlaunched_added_lane(&stored.id);
        }

        answer["task"] = json!(subject);
        answer["lane"] = json!(lane.as_str());
        answer["after_pass"] = json!(after_pass);
        answer["started"] = json!(false);
        Ok(answer)
    }

    /// Person-owned cancellation of a person-added or queued review lane. Never waives repo-rule or default lanes.
    pub async fn crew_cancel_added_lane(
        self: &Arc<Self>,
        subject: &str,
        body: &Value,
    ) -> Result<Value> {
        self.crew_preview_only()?;
        crate::crew::valid_id(subject)?;
        let fields = body
            .as_object()
            .ok_or_else(|| CoreError::Invalid("an object is required".into()))?;
        if let Some(extra) = fields
            .keys()
            .find(|k| !["role", "lane", "id"].contains(&k.as_str()))
        {
            return Err(CoreError::Invalid(format!("{extra}: not accepted")));
        }
        let role_field = match fields.get("role") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(CrewToken::new(trimmed).map_err(CoreError::Invalid)?)
                }
            }
            Some(_) => return Err(CoreError::Invalid("role must be a string".into())),
        };
        let lane_field = match fields.get("lane") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(CrewToken::new(trimmed).map_err(CoreError::Invalid)?)
                }
            }
            Some(_) => return Err(CoreError::Invalid("lane must be a string".into())),
        };
        if let (Some(role), Some(lane)) = (&role_field, &lane_field)
            && role != lane
        {
            return Err(CoreError::Invalid(
                "role and lane must match when both are provided".into(),
            ));
        }
        let lane = role_field.or(lane_field);
        let id = match fields.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_owned())
                }
            }
            Some(_) => return Err(CoreError::Invalid("id must be a string".into())),
        };
        if lane.is_none() && id.is_none() {
            return Err(CoreError::Invalid("lane or id is required".into()));
        }

        self.store
            .crew_task(subject)?
            .ok_or_else(|| CoreError::NotFound("crew task".into()))?;

        let _held = self.crew_starts.lock().await;
        let added = self.store.crew_added_lanes(subject)?;
        let entry = if let Some(id) = id.as_deref() {
            added
                .into_iter()
                .find(|a| {
                    a.id == id
                        && a.state != "cancelled"
                        && lane.as_ref().is_none_or(|l| a.lane == l.as_str())
                })
                .ok_or_else(|| CoreError::NotFound("added lane".into()))?
        } else {
            let target_lane = lane.as_ref().expect("checked above");
            added
                .into_iter()
                .rev()
                .find(|a| a.lane == target_lane.as_str() && a.state != "cancelled")
                .ok_or_else(|| CoreError::NotFound("added lane".into()))?
        };

        if entry.state == "launched"
            && let Some(tid) = entry.lane_task_id.as_deref()
        {
            if let Some(lane_task) = self.store.crew_task(tid)?
                && !crate::crew::lifecycle::is_final(&lane_task.state)
            {
                match self
                    .crew_cancel_task(tid, Some("Cancelled added review lane"), "person")
                    .await
                {
                    Ok(_) | Err(CoreError::TaskEnded) => {}
                    Err(error) => return Err(error),
                }
            }
            let lane_finding_ids: std::collections::BTreeSet<String> = self
                .store
                .crew_findings_of(subject)?
                .into_iter()
                .filter(|f| f.task_id == tid)
                .map(|f| f.finding.id.as_str().to_owned())
                .collect();
            if !lane_finding_ids.is_empty() {
                for review in self
                    .store
                    .crew_reviews_of(subject)?
                    .into_iter()
                    .filter(|r| {
                        r.role == "finding_check"
                            && r.check_of
                                .as_deref()
                                .is_some_and(|id| lane_finding_ids.contains(id))
                    })
                {
                    if let Some(check_task) = self.store.crew_task(&review.task_id)?
                        && !crate::crew::lifecycle::is_final(&check_task.state)
                    {
                        match self
                            .crew_cancel_task(
                                &review.task_id,
                                Some("Cancelled added review lane"),
                                "person",
                            )
                            .await
                        {
                            Ok(_) | Err(CoreError::TaskEnded) => {}
                            Err(error) => return Err(error),
                        }
                    }
                }
            }
        }

        let cancelled = self.store.cancel_added_lane(
            &entry.id,
            subject,
            &entry.lane,
            crate::util::unix_now(),
        )?;
        Ok(json!({
            "task": subject,
            "id": cancelled.id,
            "lane": cancelled.lane,
            "lane_task_id": cancelled.lane_task_id,
            "state": "cancelled",
            "cancelled": true,
        }))
    }

    /// Before creating a review task, discover the actual candidate using the
    /// same pure router and filters. No refused round is created just to ask.
    pub(super) async fn review_consent_needed(
        &self,
        thread: &Thread,
        brief: &orbyn_contracts::Brief,
        review: &CrewReview,
        author_engine: Option<CrewToken>,
        lane_keeps_lead: bool,
        auto_person_consent: bool,
    ) -> std::result::Result<Option<ReviewControl>, CrewError> {
        if review.role != "review" {
            return Ok(None);
        }
        if self
            .review_lane_removed(&review.subject_id, &review.lane)
            .map_err(internal)?
        {
            return Err(invalid("this required lane was removed by a person"));
        }
        let (_, classes) = self.crew_path_classes(thread, brief, false).await;
        let machine = self
            .crew_machine(Some(&thread.project_id))
            .await
            .map_err(internal)?;
        let lane = CrewToken::new(review.lane.clone()).map_err(invalid)?;
        let input = RouteInput {
            brief,
            run_id: orbyn_contracts::CrewId::new(crate::util::new_id()).map_err(invalid)?,
            created_at: stamp_now()?,
            role: Some(RouteRole::Review),
            lane: Some(lane),
            lane_keeps_lead,
            author_engine,
            lead_engine: CrewToken::new(thread.engine.clone()).ok(),
            default_engine: machine.default_engine.clone(),
            classes: Some(&classes),
        };
        let decision = match route(
            &input,
            &machine.views,
            &self.crew_router_config_with_mappings(&thread.project_id)?,
            &EvalHistory::default(),
        ) {
            Ok(d) => d,
            Err(RouteFailure::Invalid(e)) => return Err(e),
            // The actual start path records ordinary route refusals as before.
            Err(RouteFailure::Refused(_)) => return Ok(None),
        };
        if !same_engine(&decision) {
            return Ok(None);
        }
        // Preflight persists a request before normal route persistence runs, so
        // apply the same secret/key boundary before storing candidate metadata.
        let shown = orbyn_contracts::CrewObject::RouteDecision(decision.clone()).to_value();
        refuse_secret(&shown)?;
        refuse_leak(&shown, &self.crew_key_needles(&thread.id)?)?;
        if !auto_person_consent
            && self.full_security_fallback(thread, review, &decision, &machine.views)
        {
            return Ok(None);
        }
        let scope = ReviewConsent {
            subject: &review.subject_id,
            lane: &review.lane,
            commit: &review.commit,
            round: review.round,
            engine: decision.engine.as_str(),
            model: decision.model.as_str(),
        };
        let control = self
            .store
            .request_review_consent(&scope, crate::util::unix_now())
            .map_err(internal)?;
        if auto_person_consent {
            if matches!(control.state.as_str(), "waiting" | "wait") {
                self.store
                    .answer_review_consent(&control.id, true, crate::util::unix_now())
                    .map_err(internal)?;
            }
            return Ok(None);
        }
        if control.state == "allowed" && control.actor == "person" {
            Ok(None)
        } else {
            Ok(Some(control))
        }
    }

    fn full_security_fallback(
        &self,
        thread: &Thread,
        review: &CrewReview,
        decision: &RouteDecision,
        views: &[crate::crew::EngineView],
    ) -> bool {
        let family = views
            .iter()
            .find(|v| v.id == decision.engine)
            .map(|v| v.family.as_str());
        review.role == "review"
            && review.lane == super::SECURITY_LANE
            && self.crew_autopilot_mode(&thread.project_id, &thread.id) == Mode::Full
            && family.is_some_and(|f| {
                !views.iter().any(|v| {
                    v.family != f
                        && v.installed
                        && matches!(
                            v.auth,
                            AuthState::LoggedIn | AuthState::NotApplicable | AuthState::Unknown
                        )
                })
            })
    }

    /// Actual start admission, under crew_starts. This must run before the route
    /// is stored or an engine is launched. Preflight alone never grants authority.
    pub(in crate::crew) async fn admit_review_route(
        &self,
        thread: &Thread,
        review: Option<&CrewReview>,
        decision: &mut RouteDecision,
        views: &[crate::crew::EngineView],
        now: i64,
    ) -> std::result::Result<(), CrewError> {
        let Some(review) = review else {
            return Ok(());
        };
        if self
            .review_lane_removed(&review.subject_id, &review.lane)
            .map_err(internal)?
        {
            return Err(invalid("this required lane was removed by a person"));
        }
        if !same_engine(decision) {
            return Ok(());
        }
        if review.role != "review" || decision.role != RouteRole::Review {
            return Err(invalid(
                "an independent finding check cannot use the author's vendor",
            ));
        }
        let head = crate::source_control::git::git_hardened(
            std::path::Path::new(&thread.cwd),
            &["rev-parse", "HEAD"],
        )
        .await
        .map_err(internal)?;
        if crate::source_control::git::text(&head) != review.commit {
            return Err(invalid("this same-engine review names a stale head"));
        }
        if decision.assigned_by != orbyn_contracts::RouteAssigner::Person
            && self.full_security_fallback(thread, review, decision, views)
        {
            return stamp_same_engine_authority(
                decision,
                "same_engine_full_security",
                "Autopilot Full: separate lead-tier Security review, no other vendor signed in; High risk.",
            );
        }
        let scope = ReviewConsent {
            subject: &review.subject_id,
            lane: &review.lane,
            commit: &review.commit,
            round: review.round,
            engine: decision.engine.as_str(),
            model: decision.model.as_str(),
        };
        if !self
            .store
            .consume_review_consent(&scope, now)
            .map_err(internal)?
        {
            return Err(invalid(
                "same-engine review needs the person's current once consent",
            ));
        }
        stamp_same_engine_authority(
            decision,
            "same_engine_person_once",
            "The person allowed this exact same-engine review once.",
        )
    }

    /// Persistent route reasons are the badge source. Same-engine Security raises
    /// risk to High (human policy decision, 16 November 2026); it never lowers it.
    pub fn review_security_requires_high(&self, subject: &str) -> Result<bool> {
        let added_lanes = self.store.crew_added_lanes(subject)?;
        for review in self.store.crew_reviews_of(subject)?.iter().filter(|r| {
            r.role == "review"
                && r.lane == super::SECURITY_LANE
                && !added_lanes.iter().any(|a| {
                    a.state == "cancelled" && a.lane_task_id.as_deref() == Some(r.task_id.as_str())
                })
        }) {
            if self
                .store
                .crew_route_decisions(&review.task_id)?
                .iter()
                .any(same_engine)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Execution-path refresh for a lane that completed after queueing. Views
    /// remain read-only; the durable queue and after-merge window retain High.
    pub(in crate::crew) fn refresh_merge_review_risk(
        &self,
        entry: &crate::store::MergeEntry,
    ) -> Result<crate::crew::Risk> {
        if self.review_security_requires_high(&entry.task_id)? {
            self.store.raise_merge_review_risk(
                &entry.task_id,
                "Same engine as author: Security review raises risk to High.",
            )?;
            Ok(crate::crew::Risk::High)
        } else {
            Ok(crate::crew::Risk::parse(&entry.risk).unwrap_or(crate::crew::Risk::High))
        }
    }
}

fn stamp_same_engine_authority(
    decision: &mut RouteDecision,
    code: &str,
    text: &str,
) -> std::result::Result<(), CrewError> {
    if decision.reasons.len() >= 32 {
        let optional = decision
            .reasons
            .iter()
            .rposition(|r| r.code.as_str().starts_with("score_"))
            .ok_or_else(|| {
                invalid("the route has no room for its same-engine authorization record")
            })?;
        decision.reasons.remove(optional);
    }
    decision.reasons.push(orbyn_contracts::RouteReason {
        code: CrewToken::new(code).map_err(invalid)?,
        text: crate::crew::verify::short(text)?,
    });
    decision.id = orbyn_contracts::CrewObject::RouteDecision(decision.clone()).computed_id()?;
    decision.validate()
}
