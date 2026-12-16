//! Only newly acquired items can switch providers. An interrupted run is never retried here.
use orbyn_contracts::{
    BotEffort, BotQueueItem, CrewBotConfig, EngineStatus, FallbackPolicyMode, ReplaySafetyClass,
    ResumeDecision,
};

use super::{Core, resolve_explicit_model};
use crate::crew::continuity::{InterruptionContext, TargetCapabilities};

impl Core {
    pub(in crate::crew::channel_runner) async fn apply_worker_hold(
        &self,
        project: &str,
        bot: &CrewBotConfig,
        item: &mut BotQueueItem,
        statuses: &[EngineStatus],
    ) -> Result<(), String> {
        let provider = item
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&bot.provider);
        let holds =
            self.crew_active_provider_holds(project, None)
                .map_err(|error| match error {
                    crate::error::CoreError::FolderUntrusted => {
                        "project folder is not trusted".into()
                    }
                    other => other.public_message(),
                })?;
        if !holds.iter().any(|h| h.provider == provider) {
            return Ok(());
        }
        let model = resolve_explicit_model(item.model.as_deref(), &bot.model);
        let catalog = self.engines.models(provider, false).await.ok();
        let resolved = catalog.as_ref().and_then(|c| {
            c.models.iter().find(|m| match &model {
                Some(id) => m.id == *id || m.label == *id,
                None => m.is_default,
            })
        });
        let id = resolved.map(|m| &m.id).or(model.as_ref());
        let Some(hold) = holds.iter().find(|h| {
            h.provider == provider && id.is_none_or(|id| h.model.eq_ignore_ascii_case(id))
        }) else {
            return Ok(());
        };
        let blocked = || format!("Crew provider is on hold until {}.", hold.held_until);
        let policy = self
            .store
            .get_crew_fallback_policy(project, &bot.id)
            .map_err(|e| e.public_message())?
            .filter(|p| p.mode == FallbackPolicyMode::AuthorizedFallback)
            .ok_or_else(blocked)?;
        let original = statuses
            .iter()
            .find(|s| s.id == provider)
            .ok_or_else(blocked)?;
        let mut available = Vec::new();
        for target in &policy.ordered_targets {
            let Some(status) = statuses.iter().find(|s| s.id == target.provider) else {
                continue;
            };
            // Never broaden permissions or lose host enforcement across a switch.
            let from = &original.capabilities;
            let to = &status.capabilities;
            if from.permission_modes != to.permission_modes
                || from.managed != to.managed
                || (from.sandbox && !to.sandbox)
                || (from.approvals && !to.approvals)
                || (from.mcp && !to.mcp)
                || self
                    .check_bot_provider_available(&bot.name, &target.provider, statuses)
                    .is_err()
            {
                continue;
            }
            let Ok(catalog) = self.engines.models(&target.provider, false).await else {
                continue;
            };
            let Some(model) = catalog.models.iter().find(|m| m.id == target.model) else {
                continue;
            };
            if catalog.fallback
                || target.effort.as_ref().is_some_and(|e| {
                    !model
                        .options
                        .iter()
                        .chain(&catalog.options)
                        .any(|o| o.id == "effort" && o.values.iter().any(|v| v.id == *e))
                })
            {
                continue;
            }
            available.push(TargetCapabilities {
                provider: target.provider.clone(),
                model: target.model.clone(),
                effort: target.effort.clone(),
                capabilities: vec![],
            });
        }
        let decision = self
            .evaluate_interruption(&InterruptionContext {
                project_id: project.into(),
                bot_id: bot.id.clone(),
                run_id: None,
                thread_id: None,
                replay_safety: ReplaySafetyClass::BeforeAccept,
                turn_acted: false,
                interruption_reason: Some(hold.reason),
                hold_until: Some(hold.held_until.clone()),
                required_capabilities: vec![],
                available_capabilities: available,
                now: None,
            })
            .map_err(|e| e.public_message())?;
        let ResumeDecision::UseAuthorizedFallback { target, .. } = decision else {
            return Err(blocked());
        };
        item.effort = Some(match target.effort.as_deref() {
            None => BotEffort::Default,
            Some("low") => BotEffort::Low,
            Some("medium") => BotEffort::Medium,
            Some("high") => BotEffort::High,
            Some("xhigh") => BotEffort::ExtraHigh,
            Some("max") => BotEffort::Max,
            _ => return Err(blocked()),
        });
        item.provider = Some(target.provider);
        item.model = Some(target.model);
        Ok(())
    }
}
