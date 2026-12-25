//! Person-owned review controls. HTTP supplies no actor or authorization flag;
//! no model tool can answer consent or waive a required lane.

mod add_lane;
mod gate;

use std::sync::Arc;

use orbyn_contracts::{CrewError, CrewToken, RouteDecision};
use serde_json::{Value, json};

use super::lanes::{ReviewRunOptions, ReviewRunRequest, Run};
use super::rules::read_rules_at;
use crate::app::Core;
use crate::crew::guard::{refuse_leak, refuse_secret};
use crate::error::{CoreError, Result};

pub(super) fn core_error(error: CrewError) -> CoreError {
    CoreError::Invalid(error.message)
}

pub(super) fn same_engine(decision: &RouteDecision) -> bool {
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
        let lane = CrewToken::new(request.lane).map_err(CoreError::Invalid)?;
        let options = ReviewRunOptions::default();
        let mut answer = self
            .start_review_run_with(ReviewRunRequest {
                thread: &thread,
                stamper: &stamper,
                subject: &task,
                lane: &lane,
                commit: &request.commit,
                kind: Run::Lane,
                options: &options,
            })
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
        let _held = self.crew.starts.lock().await;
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
        let _held = self.crew.starts.lock().await;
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
}
