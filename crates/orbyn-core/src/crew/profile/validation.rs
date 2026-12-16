use std::collections::HashSet;

use orbyn_contracts::{CrewBotConfig, CrewGlobalSettings, ProjectCrewProfileState};

use crate::agents::provider_facts::Unavailable;
use crate::error::{CoreError, Result};
use crate::store::Store;

/// Validates Region A state transitions for `ProjectCrewProfile`.
pub fn validate_profile_transition(
    from: ProjectCrewProfileState,
    to: ProjectCrewProfileState,
) -> Result<()> {
    use ProjectCrewProfileState::*;
    let allowed = matches!(
        (from, to),
        (Unconfigured, Probing)
            | (Probing, Proposed)
            | (Proposed, Ready)
            | (Ready, Stale)
            | (Stale, Probing)
            | (Ready, Probing)
    );
    if allowed {
        Ok(())
    } else {
        Err(CoreError::InvalidTransition {
            from: format!("{from:?}"),
            to: format!("{to:?}"),
        })
    }
}

pub(super) fn validate_bot_roster(store: &Store, roster: &mut [CrewBotConfig]) -> Result<()> {
    let mut seen_ids = HashSet::new();
    for bot in roster {
        if bot.id.trim().is_empty() {
            return Err(CoreError::Invalid("bot id must not be empty".into()));
        }
        if !seen_ids.insert(bot.id.to_ascii_lowercase()) {
            return Err(CoreError::Invalid(format!("duplicate bot id '{}'", bot.id)));
        }
        if bot.name.trim().is_empty() {
            return Err(CoreError::Invalid(format!(
                "bot '{}' name must not be empty",
                bot.id
            )));
        }
        if bot.enabled && bot.provider.trim().is_empty() {
            return Err(CoreError::Invalid(format!(
                "enabled bot '{}' must specify a provider",
                bot.name
            )));
        }
        crate::crew::skills::validate_bot_skill_profile(store, &mut bot.skill_profile, &bot.id)?;
    }
    Ok(())
}

pub(super) fn validate_global_settings(
    store: &Store,
    settings: &mut CrewGlobalSettings,
) -> Result<()> {
    if settings.max_parallel_bots == 0 {
        return Err(CoreError::Invalid(
            "max_parallel_bots must be at least 1".into(),
        ));
    }
    if settings.turn_budget == 0 {
        return Err(CoreError::Invalid("turn_budget must be at least 1".into()));
    }
    validate_bot_roster(store, &mut settings.default_roster)
}

pub(super) fn unavailable_reason(reason: &Unavailable) -> String {
    match reason {
        Unavailable::NotInstalled => "not installed".to_owned(),
        Unavailable::SignedOut => "signed out".to_owned(),
        Unavailable::SignInUnconfirmed => "sign-in unconfirmed".to_owned(),
        Unavailable::Broken(note) => format!("incompatible version: {note}"),
        Unavailable::StartFailed(note) => format!("launch failed: {note}"),
        Unavailable::Problem(note) => format!("provider problem: {note}"),
    }
}
