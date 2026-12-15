use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, EngineStatus, ProjectCrewProfile, ProjectCrewProfileState,
};

use super::validation::unavailable_reason;
use crate::agents::provider_facts::ProviderFacts;
use crate::error::CoreError;

/// Structured error returned when resolving the project's single-source-of-truth `Reviewer` bot.
/// Enforces `NoSilentModelSwap` and always points the caller to Project Crew Setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewerSetupError {
    /// The project's Crew profile is not yet `Ready` (`Unconfigured`, `Probing`, or `Proposed`).
    ProfileNotReady {
        state: ProjectCrewProfileState,
        action: String,
    },
    /// The project's Crew profile has no enabled `Reviewer` bot.
    MissingReviewerBot { action: String },
    /// The profile or the `Reviewer` bot's provider is `Stale` (signed out, missing, or broken).
    Stale {
        stale_reasons: Vec<String>,
        action: String,
    },
}

impl std::fmt::Display for ReviewerSetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProfileNotReady { state, action } => write!(
                f,
                "Project Crew profile is {state:?} and not ready for review. {action}"
            ),
            Self::MissingReviewerBot { action } => {
                write!(f, "No enabled Reviewer bot is configured. {action}")
            }
            Self::Stale {
                stale_reasons,
                action,
            } => write!(
                f,
                "Reviewer bot configuration is stale ({}). {action}",
                stale_reasons.join("; ")
            ),
        }
    }
}

impl std::error::Error for ReviewerSetupError {}

impl From<ReviewerSetupError> for CoreError {
    fn from(err: ReviewerSetupError) -> Self {
        match err {
            ReviewerSetupError::Stale { .. } => CoreError::Stale(err.to_string()),
            ReviewerSetupError::ProfileNotReady { .. }
            | ReviewerSetupError::MissingReviewerBot { .. } => CoreError::Invalid(err.to_string()),
        }
    }
}

/// Resolves the enabled `Reviewer` bot from `profile` as the single source of truth for
/// pre-PR / independent review, enforcing `NoSilentModelSwap`.
pub fn resolve_reviewer_bot(
    profile: &ProjectCrewProfile,
    engines: &[EngineStatus],
) -> std::result::Result<CrewBotConfig, ReviewerSetupError> {
    const SETUP_ACTION: &str =
        "Open Project Crew Setup to configure or reconnect your Reviewer bot's provider.";

    if profile.state == ProjectCrewProfileState::Stale {
        let reasons = if profile.stale_reasons.is_empty() {
            vec!["project crew profile is stale".to_owned()]
        } else {
            profile.stale_reasons.clone()
        };
        return Err(ReviewerSetupError::Stale {
            stale_reasons: reasons,
            action: SETUP_ACTION.to_owned(),
        });
    }

    if profile.state != ProjectCrewProfileState::Ready {
        return Err(ReviewerSetupError::ProfileNotReady {
            state: profile.state,
            action: SETUP_ACTION.to_owned(),
        });
    }

    let Some(reviewer) = profile
        .roster
        .iter()
        .find(|b| b.enabled && b.role == CrewBotRole::Reviewer)
    else {
        return Err(ReviewerSetupError::MissingReviewerBot {
            action: SETUP_ACTION.to_owned(),
        });
    };

    match engines.iter().find(|s| s.id == reviewer.provider) {
        None => Err(ReviewerSetupError::Stale {
            stale_reasons: vec![format!(
                "bot '{}' provider '{}' is not installed or was removed",
                reviewer.name, reviewer.provider
            )],
            action: SETUP_ACTION.to_owned(),
        }),
        Some(status) => {
            if let Some(unavail) = ProviderFacts::of(status).unavailable() {
                Err(ReviewerSetupError::Stale {
                    stale_reasons: vec![format!(
                        "bot '{}' provider '{}' is unavailable ({})",
                        reviewer.name,
                        reviewer.provider,
                        unavailable_reason(&unavail)
                    )],
                    action: SETUP_ACTION.to_owned(),
                })
            } else {
                Ok(reviewer.clone())
            }
        }
    }
}
