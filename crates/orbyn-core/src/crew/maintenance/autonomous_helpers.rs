//! Pure conversions, context assembly, and dispatch-outcome persistence for autonomous maintenance.

use std::time::{SystemTime, UNIX_EPOCH};

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousMaintenancePolicy, AutonomousTriggerOutcome, AutonomousTriggerRequest,
    AutonomousWorkflow, FutureStateRehearsalRequest, FutureStateScenarioKind, IntentDebugRequest,
};
use orbyn_crew::maintenance::{
    BlockReason, DispatchDecision, JobIdentityInput, MaintenanceMode, MaintenancePolicy,
    MaintenanceWorkflow, RequestedAction, RuntimeContext, TriggerOrigin, compute_job_key,
};
use tokio::sync::watch;

use super::MaintenanceContextOverrides;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::{now, sha256_hex};

pub(super) fn workflow_to_engine(w: AutonomousWorkflow) -> MaintenanceWorkflow {
    match w {
        AutonomousWorkflow::Counterexamples => MaintenanceWorkflow::Counterexamples,
        AutonomousWorkflow::BugImmunity => MaintenanceWorkflow::BugImmunity,
        AutonomousWorkflow::FutureStateSimulator => MaintenanceWorkflow::FutureStateSimulator,
        AutonomousWorkflow::IntentDebugger => MaintenanceWorkflow::IntentDebugger,
        AutonomousWorkflow::ComplexityReduction => MaintenanceWorkflow::ComplexityReduction,
        AutonomousWorkflow::TimeMachine => MaintenanceWorkflow::TimeMachine,
    }
}

pub(super) fn mode_to_engine(m: AutonomousMaintenanceMode) -> MaintenanceMode {
    match m {
        AutonomousMaintenanceMode::Off => MaintenanceMode::Off,
        AutonomousMaintenanceMode::Observe => MaintenanceMode::Observe,
        AutonomousMaintenanceMode::Autonomous => MaintenanceMode::Autonomous,
        AutonomousMaintenanceMode::Continuous => MaintenanceMode::Continuous,
    }
}

pub(super) fn policy_to_engine(
    p: &AutonomousMaintenancePolicy,
    trusted: bool,
) -> Result<MaintenancePolicy> {
    let quiet_hours_utc = match (p.quiet_hours_start, p.quiet_hours_end) {
        (Some(s), Some(e)) => Some((s, e)),
        (None, None) => None,
        _ => return Err(CoreError::Invalid("quiet hours start/end mismatch".into())),
    };
    let enabled_workflows = p
        .enabled_workflows
        .iter()
        .copied()
        .map(workflow_to_engine)
        .collect();
    Ok(MaintenancePolicy {
        project_trusted: trusted,
        mode: mode_to_engine(p.mode),
        enabled_workflows,
        allowed_paths: p.allowed_paths.iter().cloned().collect(),
        allowed_tools: p.allowed_tools.iter().cloned().collect(),
        allowed_roles: p.allowed_roles.iter().cloned().collect(),
        approved_runner_digest: p.approved_runner_digest.clone(),
        max_concurrency: p.max_concurrency,
        time_budget_secs: p.time_budget_secs,
        cost_budget_cents: p.cost_budget_cents,
        quiet_hours_utc,
        continuous_interval_secs: p.continuous_interval_secs,
        paused: p.paused,
        revoked: p.revoked,
    })
}

pub(super) fn parse_origin(raw: &str, parent: Option<&str>) -> Result<TriggerOrigin> {
    let p = parent.unwrap_or_default().to_owned();
    match raw.trim() {
        "user_correction"
        | "UserCorrection"
        | "permanent_policy_change"
        | "PermanentPolicyChange" => Ok(TriggerOrigin::UserCorrection),
        "confirmed_fix" | "ConfirmedFix" | "confirmed_bug_fix" | "confirmed_behavioral_failure" => {
            Ok(TriggerOrigin::ConfirmedFix)
        }
        "storage_change" | "StorageChange" => Ok(TriggerOrigin::StorageChange),
        "dependency_change" | "DependencyChange" => Ok(TriggerOrigin::DependencyChange),
        "feature_completed" | "FeatureCompleted" => Ok(TriggerOrigin::FeatureCompleted),
        "reproducible_regression" | "ReproducibleRegression" | "observe_check" | "ObserveCheck" => {
            Ok(TriggerOrigin::ReproducibleRegression)
        }
        "scheduled_revalidation" | "ScheduledRevalidation" => {
            Ok(TriggerOrigin::ScheduledRevalidation)
        }
        "repair_outcome" | "RepairOutcome" => Ok(TriggerOrigin::RepairOutcome { parent_job_id: p }),
        "verifier_outcome" | "VerifierOutcome" => {
            Ok(TriggerOrigin::VerifierOutcome { parent_job_id: p })
        }
        _ => Err(CoreError::Invalid(format!("unsupported origin: {raw}"))),
    }
}

pub(super) fn default_action(
    req: &AutonomousTriggerRequest,
    mode: MaintenanceMode,
) -> RequestedAction {
    match req.trigger_origin.trim() {
        "observe_check" | "ObserveCheck" | "scheduled_revalidation" | "ScheduledRevalidation" => {
            RequestedAction::ObserveCheck
        }
        "permanent_policy_change" | "PermanentPolicyChange" => {
            RequestedAction::PermanentPolicyChange
        }
        _ if req.workflow != AutonomousWorkflow::Counterexamples => RequestedAction::ObserveCheck,
        _ if mode == MaintenanceMode::Observe && req.feature_key.is_none() => {
            RequestedAction::ObserveCheck
        }
        _ => RequestedAction::IsolatedRepair {
            feature_key: req.feature_key.clone().unwrap_or_else(|| "default".into()),
        },
    }
}

fn reason_str(d: &DispatchDecision) -> String {
    match d {
        DispatchDecision::Admit { .. } => "job admitted".into(),
        DispatchDecision::CoalesceDuplicate { .. } => "duplicate coalesced".into(),
        DispatchDecision::Block {
            reason: BlockReason::RecursiveRepairBlocked,
        } => "recursive repair trigger blocked".into(),
        _ => format!("maintenance dispatch: {d:?}"),
    }
}

pub(super) fn build_ctx(
    core: &Core,
    project_id: &str,
    req: &AutonomousTriggerRequest,
    ov: &MaintenanceContextOverrides,
    jobs: &[AutonomousMaintenanceJob],
    owner_is_git: bool,
) -> Result<RuntimeContext> {
    let active_jobs = jobs
        .iter()
        .filter(|j| {
            j.status == AutonomousJobStatus::Running
                || (j.status == AutonomousJobStatus::Queued
                    && j.workflow == AutonomousWorkflow::Counterexamples)
        })
        .count() as u32;
    let sum = |f: fn(&AutonomousMaintenanceJob) -> u32| {
        jobs.iter().fold(0u32, |a, j| a.saturating_add(f(j)))
    };
    let existing_job_keys = jobs
        .iter()
        .filter(|j| j.status != AutonomousJobStatus::Deferred)
        .map(|j| j.job_key.clone())
        .collect();
    let repairs = match req.feature_key.as_deref() {
        Some(fk) => core.store.count_autonomous_repairs_for_feature_rev(
            project_id,
            req.workflow,
            fk,
            &req.source_revision,
        )?,
        None => 0,
    };
    let current_revision = match &ov.current_revision {
        Some(rev) => rev.clone(),
        None if owner_is_git => core.scenario_revision_blocking(project_id, None)?,
        None => req.source_revision.clone(),
    };
    let secs = ov.now_unix.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    });
    let quota_held = !core
        .store
        .list_active_crew_provider_holds(project_id, ov.now_unix)?
        .is_empty();
    let runner_available = ov.runner_available.unwrap_or(match req.workflow {
        AutonomousWorkflow::Counterexamples => core.crew.counterexamples.runner().is_some(),
        AutonomousWorkflow::BugImmunity => core.crew.counterexamples.immunity_evaluator().is_some(),
        AutonomousWorkflow::FutureStateSimulator
        | AutonomousWorkflow::IntentDebugger
        | AutonomousWorkflow::ComplexityReduction
        | AutonomousWorkflow::TimeMachine => true,
    });
    Ok(RuntimeContext {
        current_revision,
        active_jobs,
        spent_time_secs: sum(|j| j.spent_time_secs),
        spent_cost_cents: sum(|j| j.spent_cost_cents),
        current_hour_utc: secs.div_euclid(3600).rem_euclid(24) as u8,
        quota_held,
        runner_available,
        existing_job_keys,
        repair_attempts_for_feature_rev: repairs,
    })
}

pub(super) fn cx_job(
    job_key: String,
    project_id: &str,
    source_revision: &str,
    trigger_origin: &str,
    summary: String,
) -> AutonomousMaintenanceJob {
    let ts = now();
    AutonomousMaintenanceJob {
        job_key,
        project_id: project_id.to_owned(),
        workflow: orbyn_contracts::AutonomousWorkflow::Counterexamples,
        source_revision: source_revision.to_owned(),
        trigger_origin: trigger_origin.into(),
        parent_job_key: None,
        feature_key: None,
        status: AutonomousJobStatus::Running,
        provisional_only: false,
        had_external_side_effect: false,
        receipt_confirmed: false,
        spent_time_secs: 0,
        spent_cost_cents: 0,
        summary,
        escalation_reason: None,
        created_at: ts.clone(),
        updated_at: ts,
    }
}

pub(super) fn persist_outcome(
    core: &Core,
    project_id: &str,
    req: &AutonomousTriggerRequest,
    decision: DispatchDecision,
    identity: &JobIdentityInput,
    jobs: &[AutonomousMaintenanceJob],
) -> Result<AutonomousTriggerOutcome> {
    let reason = reason_str(&decision);
    let ts = now();
    let out = |d: &str, k, s, p| AutonomousTriggerOutcome {
        decision: d.into(),
        job_key: k,
        status: s,
        provisional_only: p,
        reason: reason.clone(),
    };
    let mk_job = |k, s, p, sum, esc| {
        let mut j = cx_job(
            k,
            project_id,
            &req.source_revision,
            &req.trigger_origin,
            sum,
        );
        j.workflow = req.workflow;
        j.parent_job_key = req.parent_job_key.clone();
        j.feature_key = req.feature_key.clone();
        j.status = s;
        j.provisional_only = p;
        j.escalation_reason = esc;
        j.created_at = ts.clone();
        j.updated_at = ts.clone();
        j
    };
    match decision {
        DispatchDecision::Admit {
            job_key,
            provisional_only,
        } => {
            let is_provisional = provisional_only
                || (req.trigger_origin == "scheduled_revalidation"
                    && req.workflow != AutonomousWorkflow::FutureStateSimulator);
            let job = mk_job(
                job_key,
                AutonomousJobStatus::Queued,
                is_provisional,
                format!("Admitted {}", req.trigger_origin),
                None,
            );
            let (stored, created) = core.store.insert_or_coalesce_maintenance_job(&job)?;
            if !created && stored.status == AutonomousJobStatus::Deferred {
                let updated = core.store.update_maintenance_job_state(
                    project_id,
                    &stored.job_key,
                    AutonomousJobStatus::Queued,
                    false,
                    false,
                    stored.spent_time_secs,
                    stored.spent_cost_cents,
                    &job.summary,
                    None,
                    &ts,
                )?;
                return Ok(out(
                    "admit",
                    Some(updated.job_key),
                    updated.status,
                    updated.provisional_only,
                ));
            }
            let d = if created {
                "admit"
            } else {
                "coalesce_duplicate"
            };
            Ok(out(
                d,
                Some(stored.job_key),
                stored.status,
                stored.provisional_only,
            ))
        }
        DispatchDecision::CoalesceDuplicate { existing_job_key } => {
            let ex = jobs.iter().find(|j| j.job_key == existing_job_key);
            Ok(out(
                "coalesce_duplicate",
                Some(existing_job_key),
                ex.map(|j| j.status).unwrap_or(AutonomousJobStatus::Queued),
                ex.is_some_and(|j| j.provisional_only),
            ))
        }
        DispatchDecision::Defer { .. } => {
            Ok(out("defer", None, AutonomousJobStatus::Deferred, false))
        }
        DispatchDecision::Block { .. } => {
            Ok(out("block", None, AutonomousJobStatus::Blocked, false))
        }
        DispatchDecision::EscalateToHuman { .. } => {
            let job = mk_job(
                compute_job_key(identity),
                AutonomousJobStatus::Escalated,
                false,
                reason.clone(),
                Some(reason.clone()),
            );
            let (stored, _) = core.store.insert_or_coalesce_maintenance_job(&job)?;
            Ok(out(
                "escalate_to_human",
                Some(stored.job_key),
                stored.status,
                stored.provisional_only,
            ))
        }
    }
}

pub(super) fn bridge_digest(parts: &[&str]) -> String {
    sha256_hex(parts.join("\0").as_bytes())[..32].to_owned()
}

pub(super) fn bridge_req(
    workflow: AutonomousWorkflow,
    source_revision: &str,
    trigger_origin: &str,
    trigger_evidence_digest: String,
    feature_key: Option<String>,
) -> AutonomousTriggerRequest {
    AutonomousTriggerRequest {
        workflow,
        source_revision: source_revision.to_owned(),
        trigger_origin: trigger_origin.to_owned(),
        trigger_evidence_digest,
        feature_key,
        parent_job_key: None,
        schedule_bucket: None,
    }
}

pub(super) fn set_bridge_job_state(
    core: &Core,
    project_id: &str,
    job_key: Option<&str>,
    status: AutonomousJobStatus,
    confirmed: bool,
    summary: &str,
    escalation: Option<&str>,
) {
    if let Some(key) = job_key {
        let _ = core.store.update_maintenance_job_state(
            project_id,
            key,
            status,
            false,
            confirmed,
            1,
            1,
            summary,
            escalation,
            &now(),
        );
    }
}

pub(super) fn admit_bridge_job(
    core: &Core,
    project_id: &str,
    req: AutonomousTriggerRequest,
    running_summary: &str,
    overrides: Option<MaintenanceContextOverrides>,
) -> Result<(AutonomousTriggerOutcome, bool)> {
    let outcome = core.trigger_autonomous_maintenance(project_id, req, overrides)?;
    let admitted = outcome.decision == "admit" && outcome.status == AutonomousJobStatus::Queued;
    if admitted {
        set_bridge_job_state(
            core,
            project_id,
            outcome.job_key.as_deref(),
            AutonomousJobStatus::Running,
            false,
            running_summary,
            None,
        );
    }
    Ok((outcome, admitted))
}

pub(super) enum BridgeOutcome {
    Completed(String),
    Cancelled(String),
    #[allow(dead_code)]
    Escalated(String),
}

pub(super) fn finish_bridge_job<T>(
    core: &Core,
    project_id: &str,
    job_key: Option<&str>,
    res: Result<T>,
    fail_label: &str,
    on_ok: impl FnOnce(&T) -> Result<BridgeOutcome>,
) -> Result<T> {
    let settle_err = |err: CoreError| -> CoreError {
        let msg = err.to_string();
        set_bridge_job_state(
            core,
            project_id,
            job_key,
            AutonomousJobStatus::Escalated,
            false,
            fail_label,
            Some(&msg),
        );
        err
    };
    let val = res.map_err(settle_err)?;
    let outcome = on_ok(&val).map_err(settle_err)?;
    let (status, confirmed, summary, esc) = match &outcome {
        BridgeOutcome::Completed(s) => (AutonomousJobStatus::Completed, true, s.as_str(), None),
        BridgeOutcome::Cancelled(s) => (AutonomousJobStatus::Cancelled, false, s.as_str(), None),
        BridgeOutcome::Escalated(s) => (
            AutonomousJobStatus::Escalated,
            false,
            s.as_str(),
            Some(s.as_str()),
        ),
    };
    set_bridge_job_state(core, project_id, job_key, status, confirmed, summary, esc);
    Ok(val)
}

pub(super) fn continuous_bucket(interval: u32, now_unix_secs: Option<u64>) -> String {
    let secs = now_unix_secs.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });
    format!("interval:{interval}:{}", secs / u64::from(interval))
}

pub(super) fn settle_scheduled_bookkeeping(
    core: &Core,
    project_id: &str,
    outcome: &mut AutonomousTriggerOutcome,
    rev: &str,
) {
    set_bridge_job_state(
        core,
        project_id,
        outcome.job_key.as_deref(),
        AutonomousJobStatus::Completed,
        false,
        &format!("Scheduled revalidation bookkeeping at {rev} (provisional)"),
        None,
    );
    outcome.status = AutonomousJobStatus::Completed;
}

pub(super) async fn run_scheduled_future_state_tick(
    core: &Core,
    project_id: &str,
    outcome: &mut AutonomousTriggerOutcome,
    is_git: bool,
    rev: &str,
) -> Result<()> {
    let (_tx, cancel) = watch::channel(false);
    let rehearsal = FutureStateRehearsalRequest {
        seed: 6040,
        scenario_kind: FutureStateScenarioKind::ProfileMigration,
        operations: Vec::new(),
        fault_mode: None,
        source_revision: is_git.then(|| rev.to_owned()),
        target_revision: is_git.then(|| rev.to_owned()),
        max_steps: Some(12),
        budget_ms: Some(10_000),
    };
    let res = core
        .crew_futures_run_rehearsal(project_id, rehearsal, cancel)
        .await;
    let resp = finish_bridge_job(
        core,
        project_id,
        outcome.job_key.as_deref(),
        res,
        "Scheduled Future-State revalidation failed",
        |r| {
            let msg = format!("Scheduled Future-State rehearsal at {}", r.revision);
            Ok(if r.cancelled {
                BridgeOutcome::Cancelled(format!("{msg} (cancelled)"))
            } else {
                BridgeOutcome::Completed(msg)
            })
        },
    )?;
    outcome.status = if resp.cancelled {
        AutonomousJobStatus::Cancelled
    } else {
        AutonomousJobStatus::Completed
    };
    Ok(())
}

pub(super) fn merge_intent_extra(
    req: &mut IntentDebugRequest,
    extra: Option<&IntentDebugRequest>,
    decision_id: &str,
) {
    if let Some(extra) = extra
        && extra
            .decision_id
            .as_deref()
            .is_none_or(|id| id == decision_id)
    {
        req.premises = extra.premises.clone();
        req.consumer_obligations = extra.consumer_obligations.clone();
        req.observations = extra.observations.clone();
        if extra.target_revision.is_some() {
            req.target_revision = extra.target_revision.clone();
        }
    }
}
