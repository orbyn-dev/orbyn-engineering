//! Background autonomous maintenance drain and `Continuous` multi-workflow scheduler.

use std::sync::Arc;
use std::time::Instant;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousMaintenancePolicy, AutonomousTriggerRequest, AutonomousWorkflow,
};
use orbyn_crew::maintenance::{
    DispatchDecision, RequestedAction, TriggerOrigin, compute_job_key, evaluate_dispatch,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::MaintenanceContextOverrides;
use super::autonomous_helpers::cx_job;
use crate::app::Core;
use crate::util::now;

const CALLER: &str = "crew_background_autonomous_maintenance_tick";
const ALL_WORKFLOWS: [AutonomousWorkflow; 6] = [
    AutonomousWorkflow::Counterexamples,
    AutonomousWorkflow::BugImmunity,
    AutonomousWorkflow::FutureStateSimulator,
    AutonomousWorkflow::IntentDebugger,
    AutonomousWorkflow::ComplexityReduction,
    AutonomousWorkflow::TimeMachine,
];

struct TickCtx<'a> {
    project_id: &'a str,
    workflow: AutonomousWorkflow,
    revision: &'a str,
    policy_version: &'a str,
    bucket: &'a str,
}

fn in_quiet_hours(policy: &AutonomousMaintenancePolicy, now_unix: i64) -> bool {
    let Some((start, end)) = policy.quiet_hours_start.zip(policy.quiet_hours_end) else {
        return false;
    };
    let hour = now_unix.div_euclid(3600).rem_euclid(24) as u8;
    if start < end {
        hour >= start && hour < end
    } else if start > end {
        hour >= start || hour < end
    } else {
        false
    }
}

impl Core {
    /// Drains queued producer-hook jobs and runs one pass of the `Continuous`
    /// multi-workflow scheduler across trusted projects.
    pub(in crate::crew) async fn crew_background_autonomous_maintenance_tick(
        self: &Arc<Self>,
        now_unix: i64,
        stop: &CancellationToken,
    ) {
        let Ok(projects) = self
            .crew_enabled()
            .then_some(())
            .filter(|()| !stop.is_cancelled())
            .map(|()| self.store.list_projects())
            .transpose()
        else {
            return;
        };
        for project in projects.into_iter().flatten() {
            if stop.is_cancelled() {
                return;
            }
            let Ok(Some(policy)) = project
                .trusted
                .then(|| self.store.get_maintenance_policy(&project.id))
                .transpose()
                .map(Option::flatten)
            else {
                continue;
            };
            if policy.paused || policy.revoked || policy.mode == AutonomousMaintenanceMode::Off {
                continue;
            }
            self.drain_queued_maintenance_jobs(
                &project.id,
                project.is_git,
                &policy,
                now_unix,
                stop,
            )
            .await;
            if stop.is_cancelled() {
                return;
            }
            let Ok(Some(latest)) = self.store.get_maintenance_policy(&project.id) else {
                continue;
            };
            if latest.mode == AutonomousMaintenanceMode::Continuous
                && !latest.paused
                && !latest.revoked
            {
                for wf in ALL_WORKFLOWS {
                    if stop.is_cancelled() {
                        return;
                    }
                    if latest.enabled_workflows.contains(&wf) {
                        self.run_continuous_workflow(
                            &project.id,
                            project.is_git,
                            &latest,
                            wf,
                            now_unix,
                            stop,
                        )
                        .await;
                    }
                }
            }
        }
    }

    async fn drain_queued_maintenance_jobs(
        self: &Arc<Self>,
        project_id: &str,
        is_git: bool,
        policy: &AutonomousMaintenancePolicy,
        now_unix: i64,
        stop: &CancellationToken,
    ) {
        let Ok(jobs) = self.store.list_maintenance_jobs(project_id) else {
            return;
        };
        let mut active_running = jobs
            .iter()
            .filter(|j| j.status == AutonomousJobStatus::Running)
            .count() as u32;
        let mut spent_time = jobs
            .iter()
            .fold(0u32, |acc, j| acc.saturating_add(j.spent_time_secs));
        let mut spent_cost = jobs
            .iter()
            .fold(0u32, |acc, j| acc.saturating_add(j.spent_cost_cents));

        let candidates: Vec<AutonomousMaintenanceJob> = jobs
            .into_iter()
            .filter(|j| {
                policy.enabled_workflows.contains(&j.workflow)
                    && !j.provisional_only
                    && (j.status == AutonomousJobStatus::Queued
                        || (j.status == AutonomousJobStatus::Deferred
                            && j.trigger_origin != "scheduled_revalidation"))
                    && !(j.workflow == AutonomousWorkflow::Counterexamples
                        && j.trigger_origin != "scheduled_revalidation")
            })
            .collect();

        for job in candidates {
            if stop.is_cancelled() {
                return;
            }
            let Ok(Some(live)) = self.store.get_maintenance_policy(project_id) else {
                return;
            };
            if live.paused || live.revoked || live.mode == AutonomousMaintenanceMode::Off {
                return;
            }
            if !live.enabled_workflows.contains(&job.workflow) {
                continue;
            }
            let Some(current) = self
                .store
                .list_maintenance_jobs(project_id)
                .ok()
                .and_then(|all| all.into_iter().find(|j| j.job_key == job.job_key))
            else {
                continue;
            };
            if !matches!(
                current.status,
                AutonomousJobStatus::Queued | AutonomousJobStatus::Deferred
            ) {
                continue;
            }
            let quota_held = !self
                .store
                .list_active_crew_provider_holds(project_id, Some(now_unix))
                .unwrap_or_default()
                .is_empty();
            let quiet = in_quiet_hours(&live, now_unix);
            let set_state = |st, sum, esc| {
                self.store.update_maintenance_job_state(
                    project_id,
                    &current.job_key,
                    st,
                    current.had_external_side_effect,
                    false,
                    current.spent_time_secs,
                    current.spent_cost_cents,
                    sum,
                    esc,
                    &now(),
                )
            };
            if quota_held || quiet {
                if current.status == AutonomousJobStatus::Queued {
                    let msg = if quota_held {
                        "Deferred: active provider hold"
                    } else {
                        "Deferred: quiet hours window"
                    };
                    let _ = set_state(AutonomousJobStatus::Deferred, msg, Some(msg));
                }
                continue;
            }
            if active_running >= live.max_concurrency
                || spent_time >= live.time_budget_secs
                || spent_cost >= live.cost_budget_cents
            {
                break;
            }
            if set_state(
                AutonomousJobStatus::Running,
                "Executing autonomous workflow check",
                None,
            )
            .is_err()
            {
                continue;
            }
            active_running = active_running.saturating_add(1);
            let started = Instant::now();
            let exec = self
                .execute_autonomous_maintenance_job(
                    project_id,
                    is_git,
                    &current,
                    live.approved_runner_digest.clone(),
                    stop,
                )
                .await;
            let secs = started
                .elapsed()
                .as_secs()
                .try_into()
                .unwrap_or(u32::MAX)
                .max(1);
            let confirmed = exec.status == AutonomousJobStatus::Completed && exec.receipt_confirmed;
            let add_secs = if confirmed { secs } else { 0 };
            let settled = self.store.settle_maintenance_job(
                project_id,
                &current.job_key,
                exec.status,
                confirmed,
                add_secs,
                exec.cost_cents,
                &exec.summary,
                exec.escalation_reason.as_deref(),
                &now(),
            );
            active_running = active_running.saturating_sub(1);
            spent_time = spent_time.saturating_add(add_secs);
            spent_cost = spent_cost.saturating_add(exec.cost_cents);
            let (final_st, final_rcpt) = settled
                .as_ref()
                .map(|s| (s.status, s.receipt_confirmed))
                .unwrap_or((exec.status, confirmed));
            self.record_maintenance_audit(
                project_id, "crew.maintenance.job_executed", "crew",
                json!({ "caller": CALLER, "workflow": crate::crew::wire_name(&current.workflow), "jobKey": current.job_key, "triggerOrigin": current.trigger_origin, "status": crate::crew::wire_name(&final_st), "receiptConfirmed": final_rcpt, "result": exec.detail_tag, "executedAt": now() }),
            );
        }
    }

    async fn run_continuous_workflow(
        self: &Arc<Self>,
        project_id: &str,
        is_git: bool,
        policy: &AutonomousMaintenancePolicy,
        wf: AutonomousWorkflow,
        now_unix: i64,
        stop: &CancellationToken,
    ) {
        let interval = i64::from(policy.continuous_interval_secs.unwrap_or(60).max(1));
        let bucket_start = now_unix.div_euclid(interval) * interval;
        let bucket = format!("continuous:{bucket_start}");
        let rev = if is_git {
            let Ok(r) = self.scenario_revision_blocking(project_id, None) else {
                return;
            };
            r
        } else {
            "runner".to_owned()
        };
        let req = AutonomousTriggerRequest {
            workflow: wf,
            source_revision: rev.clone(),
            trigger_origin: "scheduled_revalidation".into(),
            trigger_evidence_digest: format!(
                "continuous:{}:{bucket_start}",
                crate::crew::wire_name(&wf)
            ),
            feature_key: None,
            parent_job_key: None,
            schedule_bucket: Some(bucket.clone()),
        };
        let ov = MaintenanceContextOverrides {
            current_revision: Some(rev.clone()),
            now_unix: Some(now_unix),
            ..Default::default()
        };
        let Ok((engine, _, id, ctx)) = self.prepare_dispatch(project_id, &req, &ov, true, is_git)
        else {
            return;
        };
        let tc = TickCtx {
            project_id,
            workflow: wf,
            revision: &rev,
            policy_version: &policy.policy_version,
            bucket: &bucket,
        };
        match evaluate_dispatch(
            &engine,
            &TriggerOrigin::ScheduledRevalidation,
            &RequestedAction::ObserveCheck,
            &id,
            &ctx,
        ) {
            DispatchDecision::CoalesceDuplicate { .. } => {}
            DispatchDecision::Admit { job_key, .. } => {
                self.exec_continuous_workflow(
                    &tc,
                    is_git,
                    &job_key,
                    policy.approved_runner_digest.clone(),
                    stop,
                )
                .await;
            }
            other => {
                let (st, tag, verb) = match other {
                    DispatchDecision::Defer { reason } => (
                        AutonomousJobStatus::Deferred,
                        format!("deferred:{reason:?}"),
                        "Deferred",
                    ),
                    DispatchDecision::Block { reason } => (
                        AutonomousJobStatus::Blocked,
                        format!("blocked:{reason:?}"),
                        "Blocked",
                    ),
                    DispatchDecision::EscalateToHuman { reason } => (
                        AutonomousJobStatus::Escalated,
                        format!("escalated:{reason:?}"),
                        "Escalated",
                    ),
                    _ => return,
                };
                self.record_continuous_status(
                    &tc,
                    &compute_job_key(&id),
                    st,
                    &format!("{verb} continuous revalidation ({tag})"),
                    Some(&tag),
                    &tag,
                );
            }
        }
    }

    async fn exec_continuous_workflow(
        self: &Arc<Self>,
        tc: &TickCtx<'_>,
        is_git: bool,
        job_key: &str,
        runner_pin: Option<String>,
        stop: &CancellationToken,
    ) {
        let mut job = cx_job(
            job_key.to_owned(),
            tc.project_id,
            tc.revision,
            "scheduled_revalidation",
            format!(
                "Running continuous {} revalidation",
                crate::crew::wire_name(&tc.workflow)
            ),
        );
        job.workflow = tc.workflow;
        if !self.upsert_continuous_job(
            tc,
            job_key,
            AutonomousJobStatus::Running,
            &job.summary,
            None,
        ) {
            return;
        }
        let started = Instant::now();
        let exec = self
            .execute_autonomous_maintenance_job(tc.project_id, is_git, &job, runner_pin, stop)
            .await;
        let secs = started
            .elapsed()
            .as_secs()
            .try_into()
            .unwrap_or(u32::MAX)
            .max(1);
        let confirmed = exec.status == AutonomousJobStatus::Completed && exec.receipt_confirmed;
        let add_secs = if confirmed { secs } else { 0 };
        let settled = self.store.settle_maintenance_job(
            tc.project_id,
            job_key,
            exec.status,
            confirmed,
            add_secs,
            exec.cost_cents,
            &exec.summary,
            exec.escalation_reason.as_deref(),
            &now(),
        );
        let tag = settled
            .as_ref()
            .map(|s| crate::crew::wire_name(&s.status))
            .unwrap_or_else(|_| exec.detail_tag.to_owned());
        self.audit_continuous_tick(tc, &tag);
    }

    fn upsert_continuous_job(
        &self,
        tc: &TickCtx<'_>,
        job_key: &str,
        status: AutonomousJobStatus,
        summary: &str,
        esc: Option<&str>,
    ) -> bool {
        let mut job = cx_job(
            job_key.to_owned(),
            tc.project_id,
            tc.revision,
            "scheduled_revalidation",
            summary.to_owned(),
        );
        job.workflow = tc.workflow;
        job.status = status;
        job.escalation_reason = esc.map(str::to_owned);
        match self.store.insert_or_coalesce_maintenance_job(&job) {
            Ok((_, true)) => true,
            Ok((stored, false))
                if stored.status == AutonomousJobStatus::Deferred
                    && status != AutonomousJobStatus::Deferred =>
            {
                self.store
                    .update_maintenance_job_state(
                        tc.project_id,
                        &stored.job_key,
                        status,
                        false,
                        false,
                        stored.spent_time_secs,
                        stored.spent_cost_cents,
                        summary,
                        esc,
                        &now(),
                    )
                    .is_ok()
            }
            _ => false,
        }
    }

    fn record_continuous_status(
        &self,
        tc: &TickCtx<'_>,
        job_key: &str,
        status: AutonomousJobStatus,
        summary: &str,
        esc: Option<&str>,
        result: &str,
    ) {
        if self.upsert_continuous_job(tc, job_key, status, summary, esc) {
            self.audit_continuous_tick(tc, result);
        }
    }

    fn audit_continuous_tick(&self, tc: &TickCtx<'_>, result: &str) {
        self.record_maintenance_audit(
            tc.project_id, "crew.maintenance.continuous_tick", "crew",
            json!({ "triggerSource": "scheduled_revalidation", "caller": CALLER, "workflow": crate::crew::wire_name(&tc.workflow), "revision": tc.revision, "policyVersion": tc.policy_version, "scheduleBucket": tc.bucket, "executedAt": now(), "result": result }),
        );
    }
}
