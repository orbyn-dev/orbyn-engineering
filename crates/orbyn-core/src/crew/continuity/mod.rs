//! Crew Continuity & Explicit Authorized Fallback Policy.
//!
//! Preserves `NoSilentModelSwap` as the strict default:
//! - Any interruption where `turn_acted == true` or `replay_safety != BeforeAccept`
//!   (`AfterAccept` or `Unknown`) ALWAYS returns `ResumeDecision::PauseForOwner` so
//!   external side effects are never blindly repeated.
//! - When `replay_safety == BeforeAccept && !turn_acted`:
//!   - Under default `Strict` mode (including when no policy row exists), silent model
//!     swapping is refused: rate-limit/quota interruptions with a known reset time return
//!     `WaitForHoldReset`, and all other interruptions return `PauseForOwner`.
//!   - Under `AuthorizedFallback` mode, the first target in `ordered_targets` that is not
//!     under an active hold and satisfies capability parity (when required) is selected,
//!     and an append-only `crew.continuity.fallback_authorized` audit row is recorded
//!     BEFORE dispatch. If no eligible target exists, execution pauses for the owner.

use std::collections::HashSet;

use orbyn_contracts::{
    CheckpointStatus, CrewContinuityState, CrewFallbackPolicy, CrewProviderHold,
    CrewWorkerCheckpoint, FallbackPolicyMode, FallbackTarget, ProviderHoldReason,
    ReplaySafetyClass, ResumeDecision, SaveCheckpointRequest, SetFallbackPolicyRequest,
};
use serde_json::json;

use crate::app::Core;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::util::{now, parse_time, unix_now};

mod restart;
mod worker;

#[cfg(test)]
mod tests;

const MAX_ID_CHARS: usize = 128;
const MAX_OBJECTIVE_CHARS: usize = 600;
const MAX_ITEM_CHARS: usize = 400;
const MAX_REASON_CHARS: usize = 400;
const MAX_LIST_ITEMS: usize = 64;
const MAX_FALLBACK_TARGETS: usize = 16;

/// Available provider/model target and its declared runtime capabilities on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetCapabilities {
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    pub capabilities: Vec<String>,
}

/// Inputs for classifying a worker interruption and deciding safe continuation.
#[derive(Clone, Debug)]
pub struct InterruptionContext {
    pub project_id: String,
    pub bot_id: String,
    pub run_id: Option<String>,
    pub thread_id: Option<String>,
    pub replay_safety: ReplaySafetyClass,
    pub turn_acted: bool,
    pub interruption_reason: Option<ProviderHoldReason>,
    pub hold_until: Option<String>,
    pub required_capabilities: Vec<String>,
    pub available_capabilities: Vec<TargetCapabilities>,
    /// Optional RFC 3339 timestamp override for deterministic evaluation.
    pub now: Option<String>,
}

fn validate_safe_text(
    text: &str,
    max_chars: usize,
    allow_empty: bool,
    field: &str,
) -> Result<String> {
    let trimmed = text.trim();
    if !allow_empty && trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {max_chars} characters."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    if find_secret(&json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets or credentials."
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_text_list(items: Vec<String>, field: &str) -> Result<Vec<String>> {
    if items.len() > MAX_LIST_ITEMS {
        return Err(CoreError::Invalid(format!(
            "{field} accepts at most {MAX_LIST_ITEMS} entries."
        )));
    }
    let mut cleaned = Vec::with_capacity(items.len());
    for item in items {
        cleaned.push(validate_safe_text(&item, MAX_ITEM_CHARS, false, field)?);
    }
    Ok(cleaned)
}

fn validate_targets(targets: Vec<FallbackTarget>) -> Result<Vec<FallbackTarget>> {
    if targets.len() > MAX_FALLBACK_TARGETS {
        return Err(CoreError::Invalid(format!(
            "orderedTargets accepts at most {MAX_FALLBACK_TARGETS} entries."
        )));
    }
    let mut seen = HashSet::new();
    let mut cleaned = Vec::with_capacity(targets.len());
    for target in targets {
        let provider = validate_safe_text(&target.provider, MAX_ID_CHARS, false, "provider")?;
        let model = validate_safe_text(&target.model, MAX_ID_CHARS, false, "model")?;
        let effort = match target.effort {
            Some(value) => Some(validate_safe_text(&value, 64, false, "effort")?),
            None => None,
        };
        let key = (
            provider.to_ascii_lowercase(),
            model.to_ascii_lowercase(),
            effort.as_deref().map(str::to_ascii_lowercase),
        );
        if !seen.insert(key) {
            return Err(CoreError::Invalid(format!(
                "Duplicate fallback target {provider}/{model}."
            )));
        }
        cleaned.push(FallbackTarget {
            provider,
            model,
            effort,
        });
    }
    Ok(cleaned)
}

fn is_target_held(
    target: &FallbackTarget,
    active_holds: &[CrewProviderHold],
    now_unix: i64,
) -> bool {
    active_holds.iter().any(|hold| {
        hold.cleared_at.is_none()
            && hold.provider.eq_ignore_ascii_case(&target.provider)
            && hold.model.eq_ignore_ascii_case(&target.model)
            && parse_time(&hold.held_until).is_some_and(|until| until > now_unix)
    })
}

fn candidate_matches_target(candidate: &TargetCapabilities, target: &FallbackTarget) -> bool {
    if !candidate.provider.eq_ignore_ascii_case(&target.provider)
        || !candidate.model.eq_ignore_ascii_case(&target.model)
    {
        return false;
    }
    match (&target.effort, &candidate.effort) {
        (Some(req), Some(avail)) => req.eq_ignore_ascii_case(avail),
        (Some(_), None) => true,
        (None, _) => true,
    }
}

fn satisfies_capability_parity(
    candidate: &TargetCapabilities,
    required_capabilities: &[String],
) -> bool {
    required_capabilities.iter().all(|req| {
        candidate
            .capabilities
            .iter()
            .any(|cap| cap.eq_ignore_ascii_case(req))
    })
}

/// Pure input bundle for [`classify_interruption`].
pub struct ClassificationInput<'a> {
    pub replay_safety: ReplaySafetyClass,
    pub turn_acted: bool,
    pub interruption_reason: Option<ProviderHoldReason>,
    pub hold_until: Option<&'a str>,
    pub bot_policy: Option<&'a CrewFallbackPolicy>,
    pub active_holds: &'a [CrewProviderHold],
    pub required_capabilities: &'a [String],
    pub available_capabilities: &'a [TargetCapabilities],
    pub now_unix: i64,
}

/// Pure protocol-state replay classifier.
///
/// Guarantees:
/// - `turn_acted == true` or `replay_safety != BeforeAccept` ALWAYS returns `PauseForOwner`.
/// - Missing policy defaults to `Strict` (`NoSilentModelSwap`).
/// - `AuthorizedFallback` picks the first un-held, available target that meets capability parity.
pub fn classify_interruption(input: &ClassificationInput<'_>) -> ResumeDecision {
    // Hard safety rule: never auto-retry or swap if the turn may have acted or acceptance is not proven negative.
    if input.turn_acted || input.replay_safety != ReplaySafetyClass::BeforeAccept {
        let reason = if input.turn_acted {
            "Worker turn already performed actions; owner confirmation is required before resuming so external side effects are never blindly repeated.".to_owned()
        } else {
            match input.replay_safety {
                ReplaySafetyClass::AfterAccept => {
                    "Interruption occurred after request acceptance; owner reconciliation is required before resuming.".to_owned()
                }
                ReplaySafetyClass::Unknown => {
                    "Replay safety is unknown; owner confirmation is required before resuming.".to_owned()
                }
                ReplaySafetyClass::BeforeAccept => unreachable!(),
            }
        };
        return ResumeDecision::PauseForOwner { reason };
    }

    let mode = input
        .bot_policy
        .map(|policy| policy.mode)
        .unwrap_or(FallbackPolicyMode::Strict);

    match mode {
        FallbackPolicyMode::Strict => {
            if matches!(
                input.interruption_reason,
                Some(ProviderHoldReason::RateLimit | ProviderHoldReason::QuotaExhausted)
            ) && let Some(reset_at) = input.hold_until
                && parse_time(reset_at).is_some_and(|until| until > input.now_unix)
            {
                return ResumeDecision::WaitForHoldReset {
                    held_until: reset_at.to_owned(),
                    reason: "NoSilentModelSwap (strict policy): waiting for provider hold reset instead of swapping models.".to_owned(),
                };
            }
            ResumeDecision::PauseForOwner {
                reason: "NoSilentModelSwap (strict policy): silent model swap is disabled; owner action required.".to_owned(),
            }
        }
        FallbackPolicyMode::AuthorizedFallback => {
            let Some(policy) = input.bot_policy else {
                return ResumeDecision::PauseForOwner {
                    reason: "No fallback policy configured; owner action required.".to_owned(),
                };
            };
            for target in &policy.ordered_targets {
                if is_target_held(target, input.active_holds, input.now_unix) {
                    continue;
                }
                let Some(candidate) = input
                    .available_capabilities
                    .iter()
                    .find(|cap| candidate_matches_target(cap, target))
                else {
                    continue;
                };
                if policy.require_capability_parity
                    && !satisfies_capability_parity(candidate, input.required_capabilities)
                {
                    continue;
                }
                return ResumeDecision::UseAuthorizedFallback {
                    target: target.clone(),
                    reason: format!(
                        "Authorized fallback selected {}/{} before request acceptance.",
                        target.provider, target.model
                    ),
                };
            }
            ResumeDecision::PauseForOwner {
                reason: "No eligible authorized fallback target is currently available with required capabilities; owner action required.".to_owned(),
            }
        }
    }
}

impl Core {
    fn continuity_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    pub fn crew_continuity_state(&self, project_id: &str) -> Result<CrewContinuityState> {
        self.continuity_access(project_id)?;
        let checkpoints = self.store.list_crew_worker_checkpoints(project_id)?;
        let active_holds = self
            .store
            .list_active_crew_provider_holds(project_id, None)?;
        let policies = self.store.list_crew_fallback_policies(project_id)?;
        Ok(CrewContinuityState {
            project_id: project_id.to_owned(),
            checkpoints,
            active_holds,
            policies,
        })
    }

    pub fn crew_save_worker_checkpoint(
        &self,
        project_id: &str,
        mut req: SaveCheckpointRequest,
    ) -> Result<CrewWorkerCheckpoint> {
        self.continuity_access(project_id)?;
        let redactor = self.display_redactor()?;
        req.run_id = validate_safe_text(&req.run_id, MAX_ID_CHARS, false, "runId")?;
        req.bot_id = validate_safe_text(&req.bot_id, MAX_ID_CHARS, false, "botId")?;
        req.thread_id = match req.thread_id {
            Some(id) => Some(validate_safe_text(&id, MAX_ID_CHARS, false, "threadId")?),
            None => None,
        };
        req.objective = redactor.dotted(&validate_safe_text(
            &req.objective,
            MAX_OBJECTIVE_CHARS,
            false,
            "objective",
        )?);
        req.completed_steps = validate_text_list(req.completed_steps, "completedSteps")?
            .into_iter()
            .map(|item| redactor.dotted(&item))
            .collect();
        req.changed_files = validate_text_list(req.changed_files, "changedFiles")?;
        req.assumptions = validate_text_list(req.assumptions, "assumptions")?
            .into_iter()
            .map(|item| redactor.dotted(&item))
            .collect();
        req.remaining_tasks = validate_text_list(req.remaining_tasks, "remainingTasks")?
            .into_iter()
            .map(|item| redactor.dotted(&item))
            .collect();
        req.verified_evidence = validate_text_list(req.verified_evidence, "verifiedEvidence")?
            .into_iter()
            .map(|item| redactor.dotted(&item))
            .collect();
        req.checkpoint_ref = match req.checkpoint_ref {
            Some(r) => Some(validate_safe_text(
                &r,
                MAX_ID_CHARS,
                false,
                "checkpointRef",
            )?),
            None => None,
        };
        req.interruption_reason = match req.interruption_reason {
            Some(r) => Some(redactor.dotted(&validate_safe_text(
                &r,
                MAX_REASON_CHARS,
                false,
                "interruptionReason",
            )?)),
            None => None,
        };
        self.store
            .save_crew_worker_checkpoint(project_id, &req, "core")
    }

    pub fn crew_resume_worker_checkpoint(
        &self,
        project_id: &str,
        checkpoint_id: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        self.continuity_access(project_id)?;
        let checkpoint_id = validate_safe_text(checkpoint_id, MAX_ID_CHARS, false, "checkpointId")?;
        self.store.transition_crew_worker_checkpoint(
            project_id,
            &checkpoint_id,
            CheckpointStatus::Resumed,
            "checkpoint_resumed",
            "person",
        )
    }

    pub fn crew_abandon_worker_checkpoint(
        &self,
        project_id: &str,
        checkpoint_id: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        self.continuity_access(project_id)?;
        let checkpoint_id = validate_safe_text(checkpoint_id, MAX_ID_CHARS, false, "checkpointId")?;
        self.store.transition_crew_worker_checkpoint(
            project_id,
            &checkpoint_id,
            CheckpointStatus::Abandoned,
            "checkpoint_abandoned",
            "person",
        )
    }

    pub fn crew_record_provider_hold(
        &self,
        project_id: &str,
        provider: &str,
        model: &str,
        reason: ProviderHoldReason,
        held_until: &str,
    ) -> Result<CrewProviderHold> {
        self.continuity_access(project_id)?;
        let provider = validate_safe_text(provider, MAX_ID_CHARS, false, "provider")?;
        let model = validate_safe_text(model, MAX_ID_CHARS, false, "model")?;
        let held_until = validate_safe_text(held_until, 64, false, "heldUntil")?;
        self.store.record_crew_provider_hold(
            project_id,
            &provider,
            &model,
            reason,
            &held_until,
            "core",
        )
    }

    pub fn crew_clear_provider_hold(
        &self,
        project_id: &str,
        hold_id: &str,
    ) -> Result<CrewProviderHold> {
        self.continuity_access(project_id)?;
        let hold_id = validate_safe_text(hold_id, MAX_ID_CHARS, false, "holdId")?;
        self.store
            .clear_crew_provider_hold(project_id, &hold_id, "person")
    }

    pub fn crew_active_provider_holds(
        &self,
        project_id: &str,
        as_of: Option<&str>,
    ) -> Result<Vec<CrewProviderHold>> {
        self.continuity_access(project_id)?;
        let as_of_unix = match as_of {
            Some(ts) => Some(parse_time(ts).ok_or_else(|| {
                CoreError::Invalid("asOf must be a valid RFC 3339 timestamp.".into())
            })?),
            None => None,
        };
        self.store
            .list_active_crew_provider_holds(project_id, as_of_unix)
    }

    pub fn crew_set_fallback_policy(
        &self,
        project_id: &str,
        mut req: SetFallbackPolicyRequest,
    ) -> Result<CrewFallbackPolicy> {
        self.continuity_access(project_id)?;
        req.bot_id = validate_safe_text(&req.bot_id, MAX_ID_CHARS, false, "botId")?;
        req.ordered_targets = validate_targets(req.ordered_targets)?;
        self.store
            .set_crew_fallback_policy(project_id, &req, "person")
    }

    /// Evaluates a worker interruption against persisted fallback policy and active holds.
    ///
    /// When `UseAuthorizedFallback` is chosen, writes the `crew.continuity.fallback_authorized`
    /// append-only audit row BEFORE returning so no fallback dispatch occurs unaudited.
    pub fn evaluate_interruption(&self, ctx: &InterruptionContext) -> Result<ResumeDecision> {
        self.continuity_access(&ctx.project_id)?;
        let bot_id = validate_safe_text(&ctx.bot_id, MAX_ID_CHARS, false, "botId")?;
        let now_unix = match ctx.now.as_deref() {
            Some(ts) => parse_time(ts).ok_or_else(|| {
                CoreError::Invalid("now must be a valid RFC 3339 timestamp.".into())
            })?,
            None => parse_time(&now()).unwrap_or_else(unix_now),
        };
        let policy = self
            .store
            .get_crew_fallback_policy(&ctx.project_id, &bot_id)?;
        let active_holds = self
            .store
            .list_active_crew_provider_holds(&ctx.project_id, Some(now_unix))?;

        let decision = classify_interruption(&ClassificationInput {
            replay_safety: ctx.replay_safety,
            turn_acted: ctx.turn_acted,
            interruption_reason: ctx.interruption_reason,
            hold_until: ctx.hold_until.as_deref(),
            bot_policy: policy.as_ref(),
            active_holds: &active_holds,
            required_capabilities: &ctx.required_capabilities,
            available_capabilities: &ctx.available_capabilities,
            now_unix,
        });

        if let ResumeDecision::UseAuthorizedFallback { ref target, .. } = decision {
            let route = self.recovery_route_for(&target.provider);
            let checkpoint_id = self.latest_paused_checkpoint(&ctx.project_id, &bot_id);
            let recovery = json!({
                "recoveryRoute": {
                    "owner": route.owner.as_str(),
                    "version": route.version,
                    "manual": route.manual,
                    "auto": route.auto,
                },
                "checkpointId": checkpoint_id,
            });
            self.store.record_authorized_fallback_audit(
                &ctx.project_id,
                &bot_id,
                ctx.thread_id.clone(),
                ctx.run_id.clone(),
                target,
                ctx.interruption_reason,
                Some(&recovery),
            )?;
        }

        Ok(decision)
    }

    /// Effective compaction route of a provider candidate; unknown drivers fail closed.
    pub(crate) fn recovery_route_for(
        &self,
        provider: &str,
    ) -> crate::agents::context_recovery::CompactionRoute {
        match self.engines.driver(provider) {
            Ok(driver) => {
                crate::agents::context_recovery::route_for(&self.store, provider, driver.as_ref())
            }
            Err(_) => crate::agents::context_recovery::CompactionRoute::unsupported(),
        }
    }

    /// Newest PausedForOwner checkpoint for a bot, preserved across an authorized fallback.
    /// `list_crew_worker_checkpoints` is newest-first (`ORDER BY updated_at DESC, id DESC`); pick
    /// the maximum explicitly as well so a future ordering change cannot mislabel the audit.
    fn latest_paused_checkpoint(&self, project_id: &str, bot_id: &str) -> Option<String> {
        self.store
            .list_crew_worker_checkpoints(project_id)
            .ok()?
            .into_iter()
            .filter(|checkpoint| {
                checkpoint.bot_id.eq_ignore_ascii_case(bot_id)
                    && checkpoint.status == CheckpointStatus::PausedForOwner
            })
            .max_by(|left, right| {
                (left.updated_at.as_str(), left.id.as_str())
                    .cmp(&(right.updated_at.as_str(), right.id.as_str()))
            })
            .map(|checkpoint| checkpoint.id)
    }
}
