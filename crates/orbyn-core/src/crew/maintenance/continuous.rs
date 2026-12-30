//! Background `Continuous` autonomous maintenance scheduler tick.

use std::sync::Arc;
use std::time::Instant;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceMode, AutonomousMaintenancePolicy,
    AutonomousTriggerRequest, AutonomousWorkflow, CounterexampleFixture, CounterexampleScenario,
    RunStatus, ScenarioStatus,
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

struct TickCtx<'a> {
    now_unix: i64,
    project_id: &'a str,
    revision: &'a str,
    policy_version: &'a str,
    bucket: &'a str,
}

impl Core {
    /// Runs one pass of the `Continuous` autonomous maintenance scheduler across trusted projects.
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
            if policy.mode == AutonomousMaintenanceMode::Continuous
                && !policy.paused
                && !policy.revoked
                && policy
                    .enabled_workflows
                    .contains(&AutonomousWorkflow::Counterexamples)
            {
                self.run_continuous_cx(&project.id, project.is_git, &policy, now_unix, stop)
                    .await;
            }
        }
    }

    async fn run_continuous_cx(
        self: &Arc<Self>,
        project_id: &str,
        is_git: bool,
        policy: &AutonomousMaintenancePolicy,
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
            workflow: AutonomousWorkflow::Counterexamples,
            source_revision: rev.clone(),
            trigger_origin: "scheduled_revalidation".into(),
            trigger_evidence_digest: format!("continuous:counterexamples:{bucket_start}"),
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
            now_unix,
            project_id,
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
                self.exec_continuous_cx(&tc, &job_key, policy.approved_runner_digest.clone(), stop)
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
                    None,
                );
            }
        }
    }

    async fn exec_continuous_cx(
        self: &Arc<Self>,
        tc: &TickCtx<'_>,
        job_key: &str,
        runner_pin: Option<String>,
        stop: &CancellationToken,
    ) {
        let Some(scenario) = self.pick_continuous_scenario(tc.project_id) else {
            self.record_continuous_status(
                tc,
                job_key,
                AutonomousJobStatus::Blocked,
                "Unsupported: no eligible Counterexamples scenario to revalidate",
                Some("unsupported:no_eligible_scenario"),
                "unsupported_no_eligible_scenario",
                None,
            );
            return;
        };
        if !self.upsert_continuous_job(
            tc,
            job_key,
            AutonomousJobStatus::Running,
            &format!("Running continuous revalidation for '{}'", scenario.title),
            None,
        ) {
            return;
        }
        let started = Instant::now();
        let outcome = self
            .counterexample_run_continuous_revalidation(tc.project_id, &scenario, runner_pin, stop)
            .await;
        let secs = started
            .elapsed()
            .as_secs()
            .try_into()
            .unwrap_or(u32::MAX)
            .max(1);
        let (st, receipt, cost, sum, esc, res, run_id) = match outcome {
            Ok(run) if matches!(run.status, RunStatus::Passed | RunStatus::Failed) => {
                let tag = if run.status == RunStatus::Passed {
                    "passed"
                } else {
                    "failed_finding_recorded"
                };
                let sum = format!(
                    "Continuous revalidation {tag} for '{}' (run {})",
                    scenario.title, run.id
                );
                (
                    AutonomousJobStatus::Completed,
                    true,
                    1,
                    sum,
                    None,
                    tag,
                    Some(run.id),
                )
            }
            Ok(run) if run.status == RunStatus::Cancelled => (
                AutonomousJobStatus::Cancelled,
                false,
                0,
                "Continuous revalidation cancelled".into(),
                Some("cancelled"),
                "cancelled",
                Some(run.id),
            ),
            Ok(run) => (
                AutonomousJobStatus::Blocked,
                false,
                0,
                run.error
                    .clone()
                    .unwrap_or_else(|| "Continuous revalidation incomplete".into()),
                Some("run_blocked_or_inconclusive"),
                "blocked_inconclusive",
                Some(run.id),
            ),
            Err(error) => (
                AutonomousJobStatus::Blocked,
                false,
                0,
                error.public_message(),
                Some("execution_error"),
                "blocked_error",
                None,
            ),
        };
        let _ = self.store.settle_maintenance_job(
            tc.project_id,
            job_key,
            st,
            receipt,
            secs,
            cost,
            &sum,
            esc,
            &now(),
        );
        self.audit_continuous_tick(tc, res, Some(&scenario.id), run_id.as_deref());
    }

    fn pick_continuous_scenario(&self, project_id: &str) -> Option<CounterexampleScenario> {
        let mut list = self.store.counterexample_scenarios(project_id).ok()?;
        list.retain(|s| {
            s.superseded_by.is_none()
                && s.status == ScenarioStatus::Active
                && s.spec.fixture != CounterexampleFixture::ReviewsSwitchIdentityFixture
        });
        list.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list.into_iter().next()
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
        let claiming = status == AutonomousJobStatus::Running;
        job.status = if claiming {
            AutonomousJobStatus::Queued
        } else {
            status
        };
        job.escalation_reason = esc.map(str::to_owned);
        match self.store.insert_or_coalesce_maintenance_job(&job) {
            Ok((_, true)) if !claiming => true,
            Ok((stored, _))
                if claiming
                    || (stored.status == AutonomousJobStatus::Deferred
                        && status != AutonomousJobStatus::Deferred) =>
            {
                self.store
                    .transition_pending_maintenance_job(
                        &stored,
                        tc.policy_version,
                        status,
                        summary,
                        esc,
                        tc.now_unix,
                    )
                    .unwrap_or(false)
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_continuous_status(
        &self,
        tc: &TickCtx<'_>,
        job_key: &str,
        status: AutonomousJobStatus,
        summary: &str,
        esc: Option<&str>,
        result: &str,
        sid: Option<&str>,
    ) {
        if self.upsert_continuous_job(tc, job_key, status, summary, esc) {
            self.audit_continuous_tick(tc, result, sid, None);
        }
    }

    fn audit_continuous_tick(
        &self,
        tc: &TickCtx<'_>,
        result: &str,
        sid: Option<&str>,
        run_id: Option<&str>,
    ) {
        self.record_maintenance_audit(
            tc.project_id,
            "crew.maintenance.continuous_tick",
            "crew",
            json!({
                "triggerSource": "scheduled_revalidation", "caller": CALLER, "revision": tc.revision,
                "policyVersion": tc.policy_version, "scheduleBucket": tc.bucket, "scenarioId": sid,
                "runId": run_id, "executedAt": now(), "result": result,
            }),
        );
    }
}
