//! Pure dispatch evaluation, anti-runaway guardrails, and restart reconciliation.

use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeContext {
    pub current_revision: String,
    pub active_jobs: u32,
    pub spent_time_secs: u32,
    pub spent_cost_cents: u32,
    pub current_hour_utc: u8,
    pub quota_held: bool,
    pub runner_available: bool,
    pub existing_job_keys: BTreeSet<String>,
    pub repair_attempts_for_feature_rev: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeferReason {
    QuietHours,
    QuotaHold,
    ConcurrencyFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BlockReason {
    PolicyOff,
    ProjectUntrusted,
    WorkflowDisabled,
    ModeForbidsMutation,
    PausedOrRevoked,
    BudgetExhausted,
    StaleRevision,
    MissingRunner,
    CalibrationRejected,
    InvalidProvisionalInput,
    SelfVerificationForbidden,
    RecursiveRepairBlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EscalationReason {
    RepairAttemptsExhausted,
    PermanentPolicyChangeRequiresHuman,
    UncertainPriorEffect,
    AmbiguousIntent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum DispatchDecision {
    Admit {
        job_key: String,
        provisional_only: bool,
    },
    CoalesceDuplicate {
        existing_job_key: String,
    },
    Defer {
        reason: DeferReason,
    },
    Block {
        reason: BlockReason,
    },
    EscalateToHuman {
        reason: EscalationReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RestartDisposition {
    PauseForHumanUncertainEffect,
    SafeResume,
    AlreadySettled,
}

fn pick<T: Copy>(rules: &[(bool, T)]) -> Option<T> {
    rules.iter().find_map(|&(c, v)| c.then_some(v))
}

/// Evaluates whether a maintenance job request is admitted, coalesced, deferred, blocked, or escalated.
pub fn evaluate_dispatch(
    p: &MaintenancePolicy,
    origin: &TriggerOrigin,
    action: &RequestedAction,
    input: &JobIdentityInput,
    ctx: &RuntimeContext,
) -> DispatchDecision {
    use {
        BlockReason::*, DeferReason::*, DispatchDecision::*, EscalationReason::*,
        MaintenanceMode::*, RequestedAction::*, TriggerOrigin::*,
    };
    let rep = matches!(action, IsolatedRepair { .. });
    let sched = matches!(origin, ScheduledRevalidation);
    let self_v = matches!(action, IndependentVerify { repair_bot_id: r, verifier_bot_id: v } if !valid_text(r) || !valid_text(v) || r.trim() == v.trim());
    let (cal, bad_prov, prov) = match *action {
        ProvisionalCounterexample {
            is_calibration: c,
            schema_valid: s,
            digest_verified: d,
        } => (c, !(s && d), true),
        _ => (false, false, false),
    };
    let v = valid_text;
    let bad_in = p.validate().is_err()
        || ctx.current_hour_utc >= 24
        || !v(&input.project_id)
        || !v(&input.source_revision)
        || !v(&input.trigger_evidence_digest)
        || !v(&input.policy_version)
        || !v(&ctx.current_revision)
        || input.schedule_bucket.as_deref().is_some_and(|b| !v(b))
        || (sched && input.schedule_bucket.is_none());
    let wf = p.enabled_workflows.contains(&input.workflow);
    let out = matches!(origin, RepairOutcome { .. } | VerifierOutcome { .. });
    let early = [
        (p.paused || p.revoked, PausedOrRevoked),
        (p.mode == Off, PolicyOff),
        (!p.project_trusted, ProjectUntrusted),
        (!wf, WorkflowDisabled),
        (sched && p.mode != Continuous, ModeForbidsMutation),
        (p.mode == Observe && rep, ModeForbidsMutation),
        (out && rep, RecursiveRepairBlocked),
        (self_v, SelfVerificationForbidden),
        (cal, CalibrationRejected),
        (bad_prov || bad_in, InvalidProvisionalInput),
    ];
    let blk = |reason| Block { reason };
    if let Some(reason) = pick(&early) {
        return blk(reason);
    }
    if input.source_revision != ctx.current_revision || input.policy_version != p.policy_version() {
        return blk(StaleRevision);
    }
    let k = compute_job_key(input);
    if ctx.existing_job_keys.contains(&k) {
        return CoalesceDuplicate {
            existing_job_key: k,
        };
    }
    let esc = |reason| EscalateToHuman { reason };
    if matches!(action, PermanentPolicyChange) {
        return esc(PermanentPolicyChangeRequiresHuman);
    }
    if rep && ctx.repair_attempts_for_feature_rev >= 2 {
        return esc(RepairAttemptsExhausted);
    }
    if !ctx.runner_available {
        return blk(MissingRunner);
    }
    if ctx.spent_time_secs >= p.time_budget_secs || ctx.spent_cost_cents >= p.cost_budget_cents {
        return blk(BudgetExhausted);
    }
    let quiet = p
        .quiet_hours_utc
        .is_some_and(|(s, e)| (s < e) ^ !(s.min(e)..s.max(e)).contains(&ctx.current_hour_utc));
    let def = [
        (quiet, QuietHours),
        (ctx.quota_held, QuotaHold),
        (ctx.active_jobs >= p.max_concurrency, ConcurrencyFull),
    ];
    if let Some(reason) = pick(&def) {
        return Defer { reason };
    }
    Admit {
        job_key: k,
        provisional_only: prov,
    }
}

/// Reconciles an interrupted maintenance job after process restart.
pub fn reconcile_after_restart(
    was_running: bool,
    had_external_side_effect: bool,
    receipt_confirmed: bool,
) -> RestartDisposition {
    use RestartDisposition::*;
    match (was_running, had_external_side_effect, receipt_confirmed) {
        (_, true, false) => PauseForHumanUncertainEffect,
        (_, _, true) => AlreadySettled,
        _ => SafeResume,
    }
}
