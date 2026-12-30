//! Core Autonomous Engineering Maintenance runtime: policy lifecycle, dispatch gating,
//! deduplication, bounded repair tracking, pause/revoke emergency stop, and restart reconcile.

use std::sync::Arc;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousMaintenancePolicy, AutonomousTriggerOutcome, AutonomousTriggerRequest,
    AutonomousWorkflow, CounterexampleFixture, CounterexampleScenario, ScenarioStatus,
    SetMaintenancePolicyRequest,
};
use orbyn_crew::maintenance::{
    DispatchDecision, JobIdentityInput, MaintenanceMode, MaintenancePolicy, RequestedAction,
    TriggerOrigin, compute_job_key, evaluate_dispatch,
};

use super::autonomous_helpers::{
    build_ctx, cx_job, default_action, parse_origin, persist_outcome, policy_to_engine,
    workflow_to_engine,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::now;

#[derive(Debug, Clone, Default)]
pub struct MaintenanceContextOverrides {
    pub current_revision: Option<String>,
    pub runner_available: Option<bool>,
    pub now_unix: Option<i64>,
}

impl Core {
    pub fn set_autonomous_maintenance_policy(
        &self,
        project_id: &str,
        req: SetMaintenancePolicyRequest,
        actor: &str,
    ) -> Result<AutonomousMaintenancePolicy> {
        self.maintenance_access(project_id)?;
        let ts = now();
        let mut val = serde_json::to_value(req)?;
        let obj = val
            .as_object_mut()
            .ok_or_else(|| CoreError::Internal("object".into()))?;
        obj.insert("projectId".into(), project_id.into());
        obj.insert("policyVersion".into(), "".into());
        obj.insert("updatedAt".into(), ts.clone().into());
        let mut wire: AutonomousMaintenancePolicy = serde_json::from_value(val)?;
        let engine = policy_to_engine(&wire, true)?;
        engine
            .validate()
            .map_err(|msg| CoreError::Invalid(msg.into()))?;
        wire.policy_version = engine.policy_version();
        let saved = self
            .store
            .upsert_maintenance_policy(project_id, &wire, actor)?;
        if wire.paused || wire.revoked || wire.mode == AutonomousMaintenanceMode::Off {
            self.store.cancel_active_maintenance_jobs(
                project_id,
                "policy paused, revoked, or turned off",
                &ts,
            )?;
        }
        Ok(saved)
    }

    fn update_policy_hold(
        &self,
        project_id: &str,
        paused: Option<bool>,
        revoke: bool,
        actor: &str,
        cancel_reason: Option<&str>,
    ) -> Result<AutonomousMaintenancePolicy> {
        self.maintenance_access(project_id)?;
        let ts = now();
        let mut wire: AutonomousMaintenancePolicy =
            match self.store.get_maintenance_policy(project_id)? {
                Some(p) => p,
                None => serde_json::from_value(serde_json::json!({
                    "projectId": project_id, "mode": "off", "maxConcurrency": 0,
                    "timeBudgetSecs": 0, "costBudgetCents": 0, "policyVersion": "", "updatedAt": ts
                }))?,
            };
        if let Some(p) = paused {
            wire.paused = p;
        }
        if revoke {
            wire.revoked = true;
        }
        wire.updated_at = ts.clone();
        wire.policy_version = policy_to_engine(&wire, true)?.policy_version();
        let saved = self
            .store
            .upsert_maintenance_policy(project_id, &wire, actor)?;
        if let Some(reason) = cancel_reason {
            self.store
                .cancel_active_maintenance_jobs(project_id, reason, &ts)?;
        }
        Ok(saved)
    }

    pub fn pause_autonomous_maintenance(
        &self,
        project_id: &str,
        paused: bool,
        actor: &str,
    ) -> Result<AutonomousMaintenancePolicy> {
        self.update_policy_hold(
            project_id,
            Some(paused),
            false,
            actor,
            paused.then_some("paused by person"),
        )
    }

    pub fn revoke_autonomous_maintenance(
        &self,
        project_id: &str,
        actor: &str,
    ) -> Result<AutonomousMaintenancePolicy> {
        self.update_policy_hold(project_id, None, true, actor, Some("revoked by person"))
    }

    /// Person-only receipt resolution, never a retry or a verification verdict.
    pub fn resolve_autonomous_effect(
        &self,
        project_id: &str,
        job_key: &str,
        discard: bool,
    ) -> Result<AutonomousMaintenancePolicy> {
        self.maintenance_access(project_id)?;
        let previous = self
            .store
            .get_maintenance_policy(project_id)?
            .filter(|p| p.project_id == project_id)
            .ok_or_else(|| CoreError::Invalid("missing maintenance policy".into()))?;
        let mut next = previous.clone();
        if discard {
            next.revoked = true;
        } else {
            next.paused = false;
        }
        let version = policy_to_engine(&next, true)?.policy_version();
        self.store
            .resolve_maintenance_effect(&previous, job_key, discard, &version, &now())
    }

    pub fn trigger_autonomous_maintenance(
        &self,
        project_id: &str,
        req: AutonomousTriggerRequest,
        ctx_overrides: Option<MaintenanceContextOverrides>,
    ) -> Result<AutonomousTriggerOutcome> {
        self.trigger_with_policy_version(project_id, req, ctx_overrides)
            .map(|(outcome, _)| outcome)
    }

    fn trigger_with_policy_version(
        &self,
        project_id: &str,
        req: AutonomousTriggerRequest,
        ctx_overrides: Option<MaintenanceContextOverrides>,
    ) -> Result<(AutonomousTriggerOutcome, String)> {
        self.maintenance_access(project_id)?;
        let ov = ctx_overrides.unwrap_or_default();
        let owner = self.store.project(project_id)?;
        let (policy, jobs, id, ctx) =
            self.prepare_dispatch(project_id, &req, &ov, owner.trusted, owner.is_git)?;
        let origin = parse_origin(&req.trigger_origin, req.parent_job_key.as_deref())?;
        let action = default_action(&req, policy.mode);
        let decision = evaluate_dispatch(&policy, &origin, &action, &id, &ctx);
        let outcome = persist_outcome(self, project_id, &req, decision, &id, &jobs)?;
        Ok((outcome, id.policy_version))
    }

    pub fn reconcile_autonomous_maintenance_on_startup(&self) -> Result<usize> {
        self.store.reconcile_maintenance_jobs_on_startup(&now())
    }

    pub(super) fn prepare_dispatch(
        &self,
        project_id: &str,
        req: &AutonomousTriggerRequest,
        ov: &MaintenanceContextOverrides,
        trusted: bool,
        is_git: bool,
    ) -> Result<(
        MaintenancePolicy,
        Vec<AutonomousMaintenanceJob>,
        JobIdentityInput,
        orbyn_crew::maintenance::RuntimeContext,
    )> {
        let policy = match self.store.get_maintenance_policy(project_id)? {
            Some(saved) => policy_to_engine(&saved, trusted)?,
            None => MaintenancePolicy {
                project_trusted: trusted,
                mode: MaintenanceMode::Off,
                ..Default::default()
            },
        };
        let jobs = self.store.list_maintenance_jobs(project_id)?;
        let id = JobIdentityInput {
            project_id: project_id.to_owned(),
            workflow: workflow_to_engine(req.workflow),
            source_revision: req.source_revision.clone(),
            trigger_evidence_digest: req.trigger_evidence_digest.clone(),
            policy_version: policy.policy_version(),
            schedule_bucket: req.schedule_bucket.clone(),
        };
        let ctx = build_ctx(self, project_id, req, ov, &jobs, is_git)?;
        Ok((policy, jobs, id, ctx))
    }

    pub(crate) fn validate_provisional_counterexample(
        &self,
        project_id: &str,
        scenario: &CounterexampleScenario,
        digest_verified: bool,
    ) -> Result<(Option<String>, String)> {
        if scenario.status != ScenarioStatus::Draft {
            return Err(CoreError::Invalid(
                "Provisional execution only admits draft scenarios.".into(),
            ));
        }
        let owner = self.store.project(project_id)?;
        let saved = self
            .store
            .get_maintenance_policy(project_id)?
            .ok_or_else(|| CoreError::Invalid("Autonomous policy is not configured.".into()))?;
        let req = AutonomousTriggerRequest {
            workflow: AutonomousWorkflow::Counterexamples,
            source_revision: "provisional".into(),
            trigger_origin: "observe_check".into(),
            trigger_evidence_digest: format!("prov:{}:{}", scenario.id, scenario.digest),
            feature_key: None,
            parent_job_key: None,
            schedule_bucket: None,
        };
        let ov = MaintenanceContextOverrides {
            current_revision: Some("provisional".into()),
            runner_available: None,
            now_unix: None,
        };
        let (engine, _, id, ctx) =
            self.prepare_dispatch(project_id, &req, &ov, owner.trusted, false)?;
        let act = RequestedAction::ProvisionalCounterexample {
            is_calibration: scenario.spec.fixture
                == CounterexampleFixture::ReviewsSwitchIdentityFixture,
            schema_valid: true,
            digest_verified,
        };
        match evaluate_dispatch(
            &engine,
            &TriggerOrigin::ReproducibleRegression,
            &act,
            &id,
            &ctx,
        ) {
            DispatchDecision::Admit { job_key, .. } => Ok((saved.approved_runner_digest, job_key)),
            other => Err(CoreError::Invalid(format!(
                "Provisional execution blocked or deferred: {other:?}"
            ))),
        }
    }

    pub(crate) fn allows_provisional_counterexample_start(
        &self,
        project_id: &str,
        fixture: CounterexampleFixture,
    ) -> bool {
        fixture != CounterexampleFixture::ReviewsSwitchIdentityFixture
            && self
                .store
                .get_maintenance_policy(project_id)
                .ok()
                .flatten()
                .is_some_and(|p| {
                    !p.paused
                        && !p.revoked
                        && p.enabled_workflows
                            .contains(&AutonomousWorkflow::Counterexamples)
                        && matches!(
                            p.mode,
                            AutonomousMaintenanceMode::Observe
                                | AutonomousMaintenanceMode::Autonomous
                                | AutonomousMaintenanceMode::Continuous
                        )
                })
    }

    pub(crate) fn allows_provisional_counterexample_repair(
        &self,
        project_id: &str,
        fixture: CounterexampleFixture,
    ) -> bool {
        fixture != CounterexampleFixture::ReviewsSwitchIdentityFixture
            && self
                .store
                .get_maintenance_policy(project_id)
                .ok()
                .flatten()
                .is_some_and(|p| {
                    !p.paused
                        && !p.revoked
                        && p.enabled_workflows
                            .contains(&AutonomousWorkflow::Counterexamples)
                        && matches!(
                            p.mode,
                            AutonomousMaintenanceMode::Autonomous
                                | AutonomousMaintenanceMode::Continuous
                        )
                })
    }

    pub(crate) fn record_provisional_execution_started(
        &self,
        project_id: &str,
        job_key: &str,
        run_id: &str,
        revision: &str,
    ) {
        let mut job = cx_job(
            job_key.to_owned(),
            project_id,
            revision,
            "observe_check",
            format!("Started provisional Counterexamples run {run_id}"),
        );
        job.provisional_only = true;
        if let Ok((stored, created)) = self.store.insert_or_coalesce_maintenance_job(&job)
            && !created
            && stored.status == AutonomousJobStatus::Deferred
        {
            let _ = self.store.update_maintenance_job_state(
                project_id,
                &stored.job_key,
                AutonomousJobStatus::Running,
                false,
                false,
                stored.spent_time_secs,
                stored.spent_cost_cents,
                &job.summary,
                None,
                &now(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_provisional_execution_spend(
        &self,
        project_id: &str,
        job_key: Option<&str>,
        run_id: &str,
        revision: &str,
        status: AutonomousJobStatus,
        time_secs: u32,
        cost_cents: u32,
    ) {
        let summary = format!("Executed provisional Counterexamples run {run_id}");
        if let Some(key) = job_key {
            let receipt = status == AutonomousJobStatus::Completed;
            let esc = (status == AutonomousJobStatus::Blocked)
                .then_some("provisional counterexamples run blocked or errored");
            if self
                .store
                .settle_maintenance_job(
                    project_id,
                    key,
                    status,
                    receipt,
                    time_secs.max(1),
                    cost_cents,
                    &summary,
                    esc,
                    &now(),
                )
                .is_ok()
            {
                return;
            }
        }
        let mut job = cx_job(
            format!("prov-exec:{run_id}"),
            project_id,
            revision,
            "observe_check",
            summary,
        );
        job.status = status;
        job.provisional_only = true;
        job.receipt_confirmed = status == AutonomousJobStatus::Completed;
        job.spent_time_secs = time_secs.max(1);
        job.spent_cost_cents = cost_cents.max(1);
        let _ = self.store.insert_or_coalesce_maintenance_job(&job);
    }

    fn active_cx_job(
        &self,
        project_id: &str,
        feature_key: &str,
        source_revision: &str,
    ) -> Option<AutonomousMaintenanceJob> {
        self.store
            .list_maintenance_jobs(project_id)
            .ok()?
            .into_iter()
            .find(|j| {
                j.workflow == AutonomousWorkflow::Counterexamples
                    && j.feature_key.as_deref() == Some(feature_key)
                    && j.source_revision == source_revision
                    && matches!(
                        j.status,
                        AutonomousJobStatus::Queued | AutonomousJobStatus::Running
                    )
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn advance_autonomous_repair_attempt(
        &self,
        project_id: &str,
        feature_key: &str,
        source_revision: &str,
        finding_digest: &str,
        next_attempt: u32,
        add_time_secs: u32,
        add_cost_cents: u32,
    ) {
        let Some(prev) = self.active_cx_job(project_id, feature_key, source_revision) else {
            return;
        };
        let _ = self.store.update_maintenance_job_state(
            project_id,
            &prev.job_key,
            AutonomousJobStatus::Cancelled,
            true,
            false,
            prev.spent_time_secs.saturating_add(add_time_secs.max(1)),
            prev.spent_cost_cents.saturating_add(add_cost_cents.max(1)),
            &format!("Repair attempt failed verification; redispatched attempt {next_attempt}"),
            None,
            &now(),
        );
        let pv = self
            .store
            .get_maintenance_policy(project_id)
            .ok()
            .flatten()
            .map(|p| p.policy_version)
            .unwrap_or_default();
        let wf = workflow_to_engine(AutonomousWorkflow::Counterexamples);
        let key = compute_job_key(&JobIdentityInput {
            project_id: project_id.to_owned(),
            workflow: wf,
            source_revision: source_revision.to_owned(),
            trigger_evidence_digest: format!("{finding_digest}:attempt:{next_attempt}"),
            policy_version: pv,
            schedule_bucket: None,
        });
        let mut next = cx_job(
            key,
            project_id,
            source_revision,
            "reproducible_regression",
            format!("Dispatched repair attempt {next_attempt}"),
        );
        next.parent_job_key = Some(prev.job_key);
        next.feature_key = Some(feature_key.to_owned());
        next.had_external_side_effect = true;
        let _ = self.store.insert_or_coalesce_maintenance_job(&next);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn settle_autonomous_counterexample_job(
        &self,
        project_id: &str,
        feature_key: &str,
        source_revision: &str,
        passed: bool,
        summary: &str,
        escalation: Option<&str>,
        add_time_secs: u32,
        add_cost_cents: u32,
    ) {
        let Some(job) = self.active_cx_job(project_id, feature_key, source_revision) else {
            return;
        };
        let status = if passed {
            AutonomousJobStatus::Completed
        } else {
            AutonomousJobStatus::Escalated
        };
        let _ = self.store.settle_maintenance_job(
            project_id,
            &job.job_key,
            status,
            passed,
            add_time_secs,
            add_cost_cents,
            summary,
            escalation,
            &now(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn dispatch_provisional_counterexample_finding(
        self: &Arc<Self>,
        project: &str,
        scenario_id: &str,
        fixture: CounterexampleFixture,
        revision: &str,
        finding_id: &str,
        finding_digest: &str,
    ) {
        if !self.allows_provisional_counterexample_repair(project, fixture) {
            return;
        }
        let req = AutonomousTriggerRequest {
            workflow: AutonomousWorkflow::Counterexamples,
            source_revision: revision.to_owned(),
            trigger_origin: "reproducible_regression".into(),
            trigger_evidence_digest: finding_digest.to_owned(),
            feature_key: Some(scenario_id.to_owned()),
            parent_job_key: None,
            schedule_bucket: None,
        };
        let Ok((out, version)) = self.trigger_with_policy_version(project, req, None) else {
            return;
        };
        let Some(key) = out
            .job_key
            .filter(|_| out.status == AutonomousJobStatus::Queued)
        else {
            return;
        };
        let Ok(jobs) = self.store.list_maintenance_jobs(project) else {
            return;
        };
        let Some(job) = jobs.iter().find(|j| {
            j.job_key == key
                && j.status == AutonomousJobStatus::Queued
                && j.feature_key.as_deref() == Some(scenario_id)
        }) else {
            return;
        };
        let transition = |status, summary: &str, reason: Option<&str>| {
            self.store.transition_pending_maintenance_job(
                job,
                &version,
                status,
                summary,
                reason,
                time::OffsetDateTime::now_utc().unix_timestamp(),
            )
        };
        let mut claimed = false;
        let result = self
            .counterexample_auto_dispatch_if(project, finding_id, || {
                claimed = transition(AutonomousJobStatus::Running, "Dispatched repair", None)?;
                Ok(claimed)
            })
            .await;
        let settled = match result {
            Ok(true) => return,
            Ok(false) => transition(
                AutonomousJobStatus::Blocked,
                "Repair skipped",
                Some("Finding or job no longer eligible for automatic repair"),
            ),
            Err(error) if claimed => self
                .store
                .settle_maintenance_job(
                    project,
                    &key,
                    AutonomousJobStatus::Escalated,
                    false,
                    0,
                    0,
                    "Repair dispatch failed",
                    Some(&error.to_string()),
                    &now(),
                )
                .map(|_| true),
            Err(error) => transition(
                AutonomousJobStatus::Escalated,
                "Repair dispatch failed",
                Some(&error.to_string()),
            ),
        };
        if let Err(error) = settled {
            tracing::warn!(%error, job = %key, "could not settle skipped or failed repair");
        }
    }
}
