use std::sync::Arc;

use orbyn_contracts::{AuthState, CrewError, CrewToken, RouteDecision, RouteRole, Thread};
use serde_json::{Value, json};

use super::same_engine;
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::crew::leases::internal;
use crate::crew::router::{RouteFailure, RouteInput, route};
use crate::crew::score::EvalHistory;
use crate::crew::tool::{invalid, stamp_now};
use crate::error::{CoreError, Result};
use crate::store::{CrewReview, ReviewConsent, ReviewControl};

impl Core {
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
    pub(in crate::crew::review) async fn review_consent_needed(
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
            && review.lane == super::super::SECURITY_LANE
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
                && r.lane == super::super::SECURITY_LANE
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
