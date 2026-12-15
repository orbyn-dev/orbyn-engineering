use std::sync::Arc;

use orbyn_contracts::{AuthState, CrewToken};
use serde_json::{Value, json};

use super::super::lanes::{ReviewRunOptions, ReviewRunRequest, Run, lane_locked};
use super::core_error;
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::error::{CoreError, Result};
use crate::store::{AddedLane, CrewReview};

impl Core {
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

        let held = self.crew.starts.lock().await;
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
            && (lane.as_str() == super::super::SECURITY_LANE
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
                    let security_disallows_same = lane.as_str() == super::super::SECURITY_LANE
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

        let group_is_security = lane.as_str() == super::super::SECURITY_LANE;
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
                if (r.lane == super::super::SECURITY_LANE) != group_is_security {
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
                    && (c.lane == super::super::SECURITY_LANE) == group_is_security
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
}
