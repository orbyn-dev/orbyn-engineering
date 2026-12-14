//! Region A — Project Crew Profile (`ProjectCrewStore` + `SetupProber`).
//!
//! Enforces explicit Region A transitions (`Unconfigured -> Probing -> Proposed -> Ready -> Stale`,
//! `Stale -> Probing`, `Ready -> Probing`), `StrictDepthOne` (`max_depth == 1`), and
//! `NoSilentModelSwap` (stale/unavailable providers transition `Ready -> Stale` with explicit
//! `stale_reasons` and never silently substitute another provider/model).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
    CrewWorkMode, EngineModels, EngineStatus, ModelOption, ProjectCrewProfile,
    ProjectCrewProfileState, SetupProbeProposal,
};
use serde_json::Value;

use crate::agents::provider_facts::{ProviderFacts, Unavailable};
use crate::agents::selection::{EFFORT, explicit_model, is_default_model_sentinel};
use crate::conversation::automations::rfc3339;
use crate::error::{CoreError, Result};
use crate::store::Store;
use crate::util::unix_now;

/// Configured goal roles, independent of the scheduler's live occupancy and leases.
#[derive(Default)]
pub(super) struct GoalRosterReadiness<'a> {
    pub workers: usize,
    pub writers: Vec<&'a CrewBotConfig>,
    pub has_codex_tester: bool,
    pub has_codex_reviewer: bool,
}

impl GoalRosterReadiness<'_> {
    /// Parallel coding requires separate checkouts. A single writer can still work serially.
    pub fn writer_capacity(&self, project_limit: u32, worktrees_enabled: bool) -> usize {
        let isolated = self
            .writers
            .iter()
            .filter(|bot| worktrees_enabled && bot.worktree_isolated)
            .count();
        let serial = usize::from(!self.writers.is_empty());
        isolated.max(serial).min(project_limit as usize)
    }
}

pub(super) fn goal_roster_readiness(profile: &ProjectCrewProfile) -> GoalRosterReadiness<'_> {
    use super::channel_runner::{is_chief_bot, is_writer_bot_config};

    let mut ready = GoalRosterReadiness::default();
    for bot in profile
        .roster
        .iter()
        .filter(|b| b.enabled && !is_chief_bot(b))
    {
        match bot.role {
            CrewBotRole::Tester => ready.has_codex_tester |= bot.provider == "codex",
            CrewBotRole::Reviewer => ready.has_codex_reviewer |= bot.provider == "codex",
            _ => {
                ready.workers += 1;
                if is_writer_bot_config(bot) {
                    ready.writers.push(bot);
                }
            }
        }
    }
    ready
}

/// Returns true when `catalog` is a non-fallback, error-free model list reported directly by
/// the engine (`source == "engine"`).
pub(crate) fn is_authoritative_catalog(catalog: &EngineModels) -> bool {
    catalog.source == "engine"
        && !catalog.fallback
        && catalog.error.is_none()
        && !catalog.models.is_empty()
}

/// Maps a [`BotEffort`] to the engine wire override string, omitting overrides for `Default`.
pub(crate) fn bot_effort_wire(effort: BotEffort) -> Option<&'static str> {
    match effort {
        BotEffort::Default => None,
        BotEffort::Low => Some("low"),
        BotEffort::Medium => Some("medium"),
        BotEffort::High => Some("high"),
        BotEffort::ExtraHigh => Some("xhigh"),
        BotEffort::Max => Some("max"),
    }
}

/// Parses an engine effort wire value (or accepted alias) into a [`BotEffort`].
pub(crate) fn bot_effort_from_wire(id: &str) -> Option<BotEffort> {
    match id.trim().to_ascii_lowercase().as_str() {
        "" | "default" => Some(BotEffort::Default),
        "low" => Some(BotEffort::Low),
        "medium" => Some(BotEffort::Medium),
        "high" => Some(BotEffort::High),
        "xhigh" | "extra_high" | "extra high" => Some(BotEffort::ExtraHigh),
        "max" => Some(BotEffort::Max),
        _ => None,
    }
}

fn effort_option_for_model<'a>(
    catalog: &'a EngineModels,
    model_id: &str,
) -> Option<&'a ModelOption> {
    let model = match explicit_model(Some(model_id)) {
        Some(id) => catalog.models.iter().find(|model| model.id == id),
        None => catalog
            .models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| catalog.models.first()),
    };
    model
        .into_iter()
        .flat_map(|model| &model.options)
        .chain(&catalog.options)
        .find(|option| option.id == EFFORT)
}

/// Resolves a proposed bot's `effort` against an optional engine catalog without silently
/// overriding custom models or non-authoritative catalogs.
pub(crate) fn resolve_proposed_bot_effort(
    preferred: BotEffort,
    catalog: Option<&EngineModels>,
    model_id: &str,
) -> BotEffort {
    let Some(cat) = catalog.filter(|c| is_authoritative_catalog(c)) else {
        return preferred;
    };
    let is_custom_unlisted =
        explicit_model(Some(model_id)).is_some_and(|id| !cat.models.iter().any(|m| m.id == id));
    let Some(opt) = effort_option_for_model(cat, model_id) else {
        return if is_custom_unlisted {
            preferred
        } else {
            BotEffort::Default
        };
    };
    if preferred == BotEffort::Default {
        return BotEffort::Default;
    }
    if let Some(wire) = bot_effort_wire(preferred)
        && opt.values.iter().any(|v| v.id == wire)
    {
        return preferred;
    }
    if is_custom_unlisted {
        return BotEffort::Default;
    }
    opt.values
        .iter()
        .find(|v| v.default)
        .and_then(|v| bot_effort_from_wire(&v.id))
        .unwrap_or(BotEffort::Default)
}

/// Picks the engine's real default model ID from an authoritative catalog, falling back to
/// `"default"` when no authoritative catalog is available.
pub(crate) fn default_model_id(catalog: Option<&EngineModels>) -> String {
    catalog
        .filter(|c| is_authoritative_catalog(c))
        .and_then(|c| {
            c.models
                .iter()
                .find(|m| m.is_default)
                .or_else(|| c.models.first())
        })
        .map(|m| m.id.clone())
        .unwrap_or_else(|| "default".to_owned())
}

/// Result of resolving a configured bot model string against an engine's catalog and custom
/// models list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedBotModel {
    Default,
    ExactId(String),
    MatchedLabel {
        id: String,
        #[allow(dead_code)]
        label: String,
    },
    Unrecognized {
        configured: String,
    },
}

/// Resolves `raw` against `custom_models` and an optional `catalog` without silently swapping
/// to a different model.
pub(crate) fn resolve_bot_model(
    raw: &str,
    catalog: Option<&EngineModels>,
    custom_models: &[String],
) -> ResolvedBotModel {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_default_model_sentinel(trimmed) {
        return ResolvedBotModel::Default;
    }
    if custom_models.iter().any(|id| id == trimmed) {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    }
    let Some(cat) = catalog.filter(|c| is_authoritative_catalog(c)) else {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    };
    if cat.models.iter().any(|m| m.id == trimmed) {
        return ResolvedBotModel::ExactId(trimmed.to_owned());
    }
    let matches: Vec<_> = cat
        .models
        .iter()
        .filter(|m| m.label.trim().eq_ignore_ascii_case(trimmed))
        .collect();
    if matches.len() == 1 {
        ResolvedBotModel::MatchedLabel {
            id: matches[0].id.clone(),
            label: matches[0].label.clone(),
        }
    } else {
        ResolvedBotModel::Unrecognized {
            configured: trimmed.to_owned(),
        }
    }
}

/// Returns the user-configured `custom_models` IDs for `engine` from stored preferences.
pub(crate) fn custom_models_for_engine(store: &Store, engine: &str) -> Vec<String> {
    crate::settings::preferences::stored_preference(store, "custom_models", None)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item["engine"] == engine)
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect()
}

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

fn validate_bot_roster(store: &Store, roster: &mut [CrewBotConfig]) -> Result<()> {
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
        if let Some(raw) = bot.skill_profile.as_deref() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(CoreError::Invalid(format!(
                    "bot '{}' skill_profile must not be empty",
                    bot.id
                )));
            }
            if trimmed.chars().any(char::is_control) {
                return Err(CoreError::Invalid(format!(
                    "bot '{}' skill_profile contains unsupported control characters",
                    bot.id
                )));
            }
            if trimmed != crate::tools::skills::DEFAULT_PROFILE && store.profile(trimmed)?.is_none()
            {
                return Err(CoreError::Invalid(format!(
                    "bot '{}' references unknown skill_profile '{}'",
                    bot.id, trimmed
                )));
            }
            bot.skill_profile = Some(trimmed.to_owned());
        }
    }
    Ok(())
}

fn validate_global_settings(store: &Store, settings: &mut CrewGlobalSettings) -> Result<()> {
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

fn unavailable_reason(reason: &Unavailable) -> String {
    match reason {
        Unavailable::NotInstalled => "not installed".to_owned(),
        Unavailable::SignedOut => "signed out".to_owned(),
        Unavailable::SignInUnconfirmed => "sign-in unconfirmed".to_owned(),
        Unavailable::Broken(note) => format!("incompatible version: {note}"),
        Unavailable::StartFailed(note) => format!("launch failed: {note}"),
        Unavailable::Problem(note) => format!("provider problem: {note}"),
    }
}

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

/// Pure repository & provider prober for `ProjectCrewProfile`.
pub struct SetupProber;

impl SetupProber {
    /// Inspects `repo_root` with pure filesystem reads (cross-platform) to detect stack & checks.
    pub fn detect_repo_stack_and_checks(repo_root: &Path) -> (Vec<String>, Vec<String>) {
        let mut stack = Vec::new();
        let mut checks = Vec::new();

        if repo_root.join("Cargo.toml").is_file() {
            stack.push("rust".to_owned());
            checks.push("cargo test".to_owned());
        }

        let package_json_path = repo_root.join("package.json");
        if package_json_path.is_file() {
            if repo_root.join("tsconfig.json").is_file() {
                stack.push("typescript".to_owned());
            } else {
                stack.push("node".to_owned());
            }
            if let Ok(raw) = std::fs::read_to_string(&package_json_path)
                && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(scripts) = parsed.get("scripts").and_then(Value::as_object)
            {
                if scripts.contains_key("test") {
                    checks.push("npm test".to_owned());
                }
                if scripts.contains_key("typecheck") {
                    checks.push("npm run typecheck".to_owned());
                } else if scripts.contains_key("check") {
                    checks.push("npm run check".to_owned());
                }
                if scripts.contains_key("lint") {
                    checks.push("npm run lint".to_owned());
                }
            } else {
                checks.push("npm test".to_owned());
            }
        }

        if repo_root.join("pyproject.toml").is_file() || repo_root.join("pytest.ini").is_file() {
            stack.push("python".to_owned());
            checks.push("pytest".to_owned());
        }

        if repo_root.join("go.mod").is_file() {
            stack.push("go".to_owned());
            checks.push("go test ./...".to_owned());
        }

        (stack, checks)
    }

    /// Probes available/signed-in providers and repo stack to propose a `Proposed` profile.
    /// Uses ONLY available providers (`ProviderFacts::of(&status).unavailable().is_none()`).
    pub fn probe_with_statuses(
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        defaults: &CrewGlobalSettings,
    ) -> SetupProbeProposal {
        Self::probe_with_models(
            project_id,
            repo_root,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
            defaults,
        )
    }

    /// Probes available/signed-in providers, engine model catalogs, and repo stack to propose a
    /// `Proposed` profile with real default model IDs.
    pub fn probe_with_models(
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
        defaults: &CrewGlobalSettings,
    ) -> SetupProbeProposal {
        let mut available: Vec<&EngineStatus> = statuses
            .iter()
            .filter(|s| ProviderFacts::of(s).unavailable().is_none())
            .collect();
        // Deterministic ordering by engine id.
        available.sort_by(|a, b| a.id.cmp(&b.id));

        let available_providers: Vec<String> = available.iter().map(|s| s.id.clone()).collect();
        let (detected_stack, detected_checks) = repo_root
            .filter(|path| path.is_dir())
            .map(Self::detect_repo_stack_and_checks)
            .unwrap_or_default();

        let mut warnings = Vec::new();
        let roster = if available.is_empty() {
            warnings.push(
                "No installed and signed-in providers were detected. Sign in to at least one provider before confirming Crew setup."
                    .to_owned(),
            );
            Vec::new()
        } else {
            let writer_provider = available
                .iter()
                .find(|s| ProviderFacts::of(s).write_block().is_none())
                .copied()
                .unwrap_or_else(|| {
                    warnings.push(
                        "No managed provider with approvals was detected; using the first available provider."
                            .to_owned(),
                    );
                    available[0]
                });

            // Prefer a distinct second available provider for independent review when available.
            let reviewer_provider = available
                .iter()
                .find(|s| s.id != writer_provider.id)
                .copied()
                .unwrap_or(writer_provider);

            if !defaults.default_roster.is_empty() {
                defaults
                    .default_roster
                    .iter()
                    .cloned()
                    .map(|mut bot| {
                        let keep = available_providers.iter().any(|p| p == &bot.provider);
                        if !keep {
                            bot.provider = if bot.role == CrewBotRole::Reviewer {
                                reviewer_provider.id.clone()
                            } else {
                                writer_provider.id.clone()
                            };
                            bot.model = default_model_id(models_by_engine.get(&bot.provider));
                        } else {
                            let custom = custom_models_by_engine
                                .get(&bot.provider)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            match resolve_bot_model(
                                &bot.model,
                                models_by_engine.get(&bot.provider),
                                custom,
                            ) {
                                ResolvedBotModel::Default => {
                                    bot.model =
                                        default_model_id(models_by_engine.get(&bot.provider));
                                }
                                ResolvedBotModel::ExactId(id)
                                | ResolvedBotModel::MatchedLabel { id, .. } => {
                                    bot.model = id;
                                }
                                ResolvedBotModel::Unrecognized { configured } => {
                                    let replacement =
                                        default_model_id(models_by_engine.get(&bot.provider));
                                    bot.model = replacement;
                                    warnings.push(format!(
                                        "bot '{}' model '{}' is not offered by provider '{}'; proposed '{}' instead.",
                                        bot.name, configured, bot.provider, bot.model
                                    ));
                                }
                            }
                        }
                        bot.effort = resolve_proposed_bot_effort(
                            bot.effort,
                            models_by_engine.get(&bot.provider),
                            &bot.model,
                        );
                        bot
                    })
                    .collect()
            } else {
                let writer_model = default_model_id(models_by_engine.get(&writer_provider.id));
                let reviewer_model = default_model_id(models_by_engine.get(&reviewer_provider.id));
                let writer_catalog = models_by_engine.get(&writer_provider.id);
                let reviewer_catalog = models_by_engine.get(&reviewer_provider.id);
                vec![
                    CrewBotConfig {
                        id: "builder".to_owned(),
                        name: "Builder".to_owned(),
                        role: CrewBotRole::Builder,
                        face_shape: BotFaceShape::Squircle,
                        face_color: "#4F8EF7".to_owned(),
                        provider: writer_provider.id.clone(),
                        model: writer_model.clone(),
                        effort: resolve_proposed_bot_effort(
                            BotEffort::High,
                            writer_catalog,
                            &writer_model,
                        ),
                        worktree_isolated: true,
                        enabled: true,
                        skill_profile: None,
                    },
                    CrewBotConfig {
                        id: "reviewer".to_owned(),
                        name: "Reviewer".to_owned(),
                        role: CrewBotRole::Reviewer,
                        face_shape: BotFaceShape::Hex,
                        face_color: "#22C55E".to_owned(),
                        provider: reviewer_provider.id.clone(),
                        model: reviewer_model.clone(),
                        effort: resolve_proposed_bot_effort(
                            BotEffort::High,
                            reviewer_catalog,
                            &reviewer_model,
                        ),
                        worktree_isolated: false,
                        enabled: true,
                        skill_profile: None,
                    },
                    CrewBotConfig {
                        id: "designer".to_owned(),
                        name: "Designer".to_owned(),
                        role: CrewBotRole::Designer,
                        face_shape: BotFaceShape::Circle,
                        face_color: "#A855F7".to_owned(),
                        provider: writer_provider.id.clone(),
                        model: writer_model.clone(),
                        effort: resolve_proposed_bot_effort(
                            BotEffort::Medium,
                            writer_catalog,
                            &writer_model,
                        ),
                        worktree_isolated: true,
                        enabled: true,
                        skill_profile: None,
                    },
                ]
            }
        };

        let profile = ProjectCrewProfile {
            project_id: project_id.to_owned(),
            state: ProjectCrewProfileState::Proposed,
            stale_reasons: Vec::new(),
            default_thread_mode: None,
            work_mode: CrewWorkMode::Isolated,
            roster,
            max_parallel_bots: defaults.max_parallel_bots.max(1),
            turn_budget: defaults.turn_budget.max(1),
            cleanup_worktrees: defaults.cleanup_worktrees,
            max_depth: CREW_MAX_DEPTH,
            checks: detected_checks.clone(),
            detected_stack: detected_stack.clone(),
            updated_at: rfc3339(unix_now()),
        };

        SetupProbeProposal {
            profile,
            available_providers,
            detected_stack,
            detected_checks,
            warnings,
        }
    }

    /// Evaluates whether any enabled bot's configured provider is unavailable/signed-out/removed.
    ///
    /// Enforces `NoSilentModelSwap`: never modifies any bot's `provider` or `model`. If any enabled
    /// bot's provider is unavailable and the profile is `Ready`, transitions `Ready -> Stale` and
    /// populates `stale_reasons`.
    pub fn evaluate_staleness(
        profile: &mut ProjectCrewProfile,
        statuses: &[EngineStatus],
    ) -> Vec<String> {
        Self::evaluate_staleness_with_models(profile, statuses, &HashMap::new(), &HashMap::new())
    }

    /// Evaluates whether any enabled bot's configured provider is unavailable/signed-out/removed or
    /// its configured explicit model is unrecognized by an authoritative engine catalog.
    ///
    /// Enforces `NoSilentModelSwap`: never modifies any bot's `provider` or `model`.
    pub fn evaluate_staleness_with_models(
        profile: &mut ProjectCrewProfile,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
    ) -> Vec<String> {
        let mut reasons = Vec::new();
        for bot in profile.roster.iter().filter(|b| b.enabled) {
            match statuses.iter().find(|s| s.id == bot.provider) {
                None => reasons.push(format!(
                    "bot '{}' provider '{}' is not installed or was removed",
                    bot.name, bot.provider
                )),
                Some(status) => {
                    if let Some(unavail) = ProviderFacts::of(status).unavailable() {
                        reasons.push(format!(
                            "bot '{}' provider '{}' is unavailable ({})",
                            bot.name,
                            bot.provider,
                            unavailable_reason(&unavail)
                        ));
                    } else if let Some(cat) = models_by_engine
                        .get(&bot.provider)
                        .filter(|c| is_authoritative_catalog(c))
                    {
                        let custom = custom_models_by_engine
                            .get(&bot.provider)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        if let ResolvedBotModel::Unrecognized { configured } =
                            resolve_bot_model(&bot.model, Some(cat), custom)
                        {
                            reasons.push(format!(
                                "bot '{}' model '{}' is not offered by provider '{}'",
                                bot.name, configured, bot.provider
                            ));
                        }
                    }
                }
            }
        }

        if !reasons.is_empty() {
            if profile.state == ProjectCrewProfileState::Ready {
                profile.state = ProjectCrewProfileState::Stale;
            }
            profile.stale_reasons = reasons.clone();
        } else if profile.state == ProjectCrewProfileState::Ready {
            profile.stale_reasons.clear();
        }
        reasons
    }
}

/// Owner of Region A (`ProjectCrewProfile` and global `CrewGlobalSettings`).
pub struct ProjectCrewStore {
    store: Arc<Store>,
}

impl ProjectCrewStore {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    pub fn global_settings(&self) -> Result<CrewGlobalSettings> {
        self.store.crew_global_settings()
    }

    pub fn save_global_settings(
        &self,
        settings: &CrewGlobalSettings,
        actor: &str,
    ) -> Result<CrewGlobalSettings> {
        let mut normalized = settings.clone();
        validate_global_settings(&self.store, &mut normalized)?;
        self.store.save_crew_global_settings(&normalized, actor)?;
        Ok(normalized)
    }

    /// Reads the stored profile or returns a fresh `Unconfigured` profile.
    pub fn profile(&self, project_id: &str) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        Ok(self
            .store
            .project_crew_profile(project_id)?
            .unwrap_or_else(|| ProjectCrewProfile::unconfigured(project_id)))
    }

    /// Reads the profile and evaluates staleness against live engine statuses atomically.
    /// If a `Ready` profile becomes `Stale`, persists the `Stale` state durably inside the same transaction.
    pub fn profile_with_staleness(
        &self,
        project_id: &str,
        statuses: &[EngineStatus],
    ) -> Result<ProjectCrewProfile> {
        self.profile_with_staleness_and_models(
            project_id,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
        )
    }

    /// Reads the profile and evaluates staleness against live engine statuses and authoritative
    /// model catalogs atomically. If a `Ready` profile becomes `Stale`, persists `Stale` durably.
    pub fn profile_with_staleness_and_models(
        &self,
        project_id: &str,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
    ) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        self.store
            .update_project_crew_profile(project_id, "system:staleness", |mut profile| {
                let prev_state = profile.state;
                let prev_reasons = profile.stale_reasons.clone();
                SetupProber::evaluate_staleness_with_models(
                    &mut profile,
                    statuses,
                    models_by_engine,
                    custom_models_by_engine,
                );
                let changed = profile.state != prev_state || profile.stale_reasons != prev_reasons;
                if changed {
                    profile.updated_at = rfc3339(unix_now());
                }
                Ok((profile, changed))
            })
    }

    /// Explicitly transitions a project's profile state atomically, rejecting invalid Region A transitions.
    pub fn transition_state(
        &self,
        project_id: &str,
        to: ProjectCrewProfileState,
        actor: &str,
    ) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        self.store
            .update_project_crew_profile(project_id, actor, |mut profile| {
                validate_profile_transition(profile.state, to)?;
                profile.state = to;
                if to != ProjectCrewProfileState::Stale {
                    profile.stale_reasons.clear();
                }
                profile.max_depth = CREW_MAX_DEPTH;
                profile.updated_at = rfc3339(unix_now());
                Ok((profile, true))
            })
    }

    /// Runs `SetupProber`, transitions atomically through `Probing -> Proposed`, and persists the proposal.
    pub fn probe_and_propose(
        &self,
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        actor: &str,
    ) -> Result<SetupProbeProposal> {
        self.probe_and_propose_with_models(
            project_id,
            repo_root,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
            actor,
        )
    }

    /// Runs `SetupProber` with live engine model catalogs, transitions atomically through
    /// `Probing -> Proposed`, and persists the proposal.
    pub fn probe_and_propose_with_models(
        &self,
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
        actor: &str,
    ) -> Result<SetupProbeProposal> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        let defaults = self.global_settings()?;
        let mut proposal_out = None;
        self.store
            .update_project_crew_profile(project_id, actor, |current| {
                if !matches!(
                    current.state,
                    ProjectCrewProfileState::Probing | ProjectCrewProfileState::Proposed
                ) {
                    validate_profile_transition(current.state, ProjectCrewProfileState::Probing)?;
                }
                validate_profile_transition(
                    ProjectCrewProfileState::Probing,
                    ProjectCrewProfileState::Proposed,
                )?;
                let mut proposal = SetupProber::probe_with_models(
                    project_id,
                    repo_root,
                    statuses,
                    models_by_engine,
                    custom_models_by_engine,
                    &defaults,
                );
                // Scanning refreshes the roster, stack and checks. Keep both mode choices,
                // including an explicit thread mode that happens to match today's default.
                proposal.profile.work_mode = current.work_mode;
                proposal.profile.default_thread_mode = current.default_thread_mode;
                let next = proposal.profile.clone();
                proposal_out = Some(proposal);
                Ok((next, true))
            })?;
        Ok(proposal_out.expect("closure always sets proposal"))
    }

    /// Saves/confirms a project's Crew profile atomically, enforcing `max_depth == 1`,
    /// non-empty enabled roster on `Ready`, matching `project_id`, and valid Region A transitions.
    pub fn save_profile(
        &self,
        project_id: &str,
        profile: ProjectCrewProfile,
        statuses: Option<&[EngineStatus]>,
        actor: &str,
    ) -> Result<ProjectCrewProfile> {
        self.save_profile_with_models(
            project_id,
            profile,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
            actor,
        )
    }

    /// Saves/confirms a project's Crew profile atomically, normalizing unique display labels to
    /// canonical model IDs and refusing `Ready` confirmation when an enabled bot's provider is
    /// unavailable or its explicit model is unrecognized by an authoritative catalog.
    pub fn save_profile_with_models(
        &self,
        project_id: &str,
        mut profile: ProjectCrewProfile,
        statuses: Option<&[EngineStatus]>,
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
        actor: &str,
    ) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        if !profile.project_id.trim().is_empty() && profile.project_id != project_id {
            return Err(CoreError::Invalid(format!(
                "profile project_id '{}' does not match path project_id '{project_id}'",
                profile.project_id
            )));
        }
        profile.project_id = project_id.to_owned();
        if profile.max_parallel_bots == 0 {
            return Err(CoreError::Invalid(
                "max_parallel_bots must be at least 1".into(),
            ));
        }
        if profile.turn_budget == 0 {
            return Err(CoreError::Invalid("turn_budget must be at least 1".into()));
        }
        // Enforce StrictDepthOne.
        profile.max_depth = CREW_MAX_DEPTH;
        validate_bot_roster(&self.store, &mut profile.roster)?;

        if profile.state == ProjectCrewProfileState::Ready
            && !profile.roster.iter().any(|b| b.enabled)
        {
            return Err(CoreError::Invalid(
                "cannot confirm profile as ready with zero enabled bots".into(),
            ));
        }

        for bot in profile.roster.iter_mut().filter(|b| b.enabled) {
            if let Some(cat) = models_by_engine
                .get(&bot.provider)
                .filter(|c| is_authoritative_catalog(c))
            {
                let custom = custom_models_by_engine
                    .get(&bot.provider)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if let ResolvedBotModel::MatchedLabel { id, .. } =
                    resolve_bot_model(&bot.model, Some(cat), custom)
                {
                    bot.model = id;
                }
            }
        }

        self.store
            .update_project_crew_profile(project_id, actor, |current| {
                // Reject forbidden transitions like Unconfigured -> Stale or Proposed -> Stale.
                if profile.state != current.state
                    && !matches!(
                        (current.state, profile.state),
                        // Manual setup save directly to Ready from Unconfigured/Proposed/Stale.
                        (
                            ProjectCrewProfileState::Unconfigured
                                | ProjectCrewProfileState::Proposed
                                | ProjectCrewProfileState::Stale,
                            ProjectCrewProfileState::Ready
                        )
                    )
                {
                    validate_profile_transition(current.state, profile.state)?;
                }

                if let Some(live_statuses) = statuses
                    && profile.state == ProjectCrewProfileState::Ready
                {
                    let stale = SetupProber::evaluate_staleness_with_models(
                        &mut profile,
                        live_statuses,
                        models_by_engine,
                        custom_models_by_engine,
                    );
                    if !stale.is_empty() {
                        return Err(CoreError::Invalid(format!(
                            "cannot confirm profile as ready: {}",
                            stale.join("; ")
                        )));
                    }
                }

                if profile.state == ProjectCrewProfileState::Ready {
                    profile.stale_reasons.clear();
                }
                profile.updated_at = rfc3339(unix_now());
                Ok((profile, true))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{
        AuthState, CompatibilityStatus, EngineCapabilities, EngineCompatibility, EngineCrewRole,
        EngineTier, InstallerKind, ModelInfo, VersionSupport,
    };

    fn fake_engine(id: &str, installed: bool, auth: AuthState, managed: bool) -> EngineStatus {
        EngineStatus {
            id: id.to_owned(),
            name: id.to_owned(),
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: managed,
                resume: true,
                mcp: true,
                sandbox: true,
                managed,
                skill_delivery: Vec::new(),
                permission_modes: Vec::new(),
                ..Default::default()
            },
            installed,
            path: installed.then(|| format!("/usr/bin/{id}")),
            version: installed.then(|| "1.0.0".to_owned()),
            auth,
            installer: InstallerKind::Npm,
            latest: None,
            support: VersionSupport::Tested,
            compatibility: None,
            update_command: None,
            manual_hint: None,
            sign_in_command: None,
            updating: false,
            problem: None,
            inherited_credentials: Vec::new(),
            endpoint_origin: None,
            instance_of: None,
            accent: None,
            account: None,
            start_issue: None,
            crew_role: EngineCrewRole::Any,
            crew_role_reason: None,
        }
    }

    #[test]
    fn region_a_transitions_enforce_valid_edges_only() {
        use ProjectCrewProfileState::*;
        assert!(validate_profile_transition(Unconfigured, Probing).is_ok());
        assert!(validate_profile_transition(Probing, Proposed).is_ok());
        assert!(validate_profile_transition(Proposed, Ready).is_ok());
        assert!(validate_profile_transition(Ready, Stale).is_ok());
        assert!(validate_profile_transition(Stale, Probing).is_ok());
        assert!(validate_profile_transition(Ready, Probing).is_ok());

        // Forbidden transitions
        assert!(validate_profile_transition(Unconfigured, Ready).is_err());
        assert!(validate_profile_transition(Unconfigured, Stale).is_err());
        assert!(validate_profile_transition(Probing, Ready).is_err());
        assert!(validate_profile_transition(Proposed, Stale).is_err());
        assert!(validate_profile_transition(Stale, Ready).is_err());
    }

    #[test]
    fn setup_prober_uses_only_available_providers_and_detects_stack() {
        let dir = std::env::temp_dir().join(format!("orbyn-probe-test-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"scripts":{"test":"vitest","typecheck":"tsc --noEmit"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("tsconfig.json"), "{}").unwrap();

        let statuses = vec![
            fake_engine("codex", true, AuthState::LoggedIn, true),
            fake_engine("claude", true, AuthState::LoggedOut, true),
            fake_engine("gemini", false, AuthState::LoggedIn, true),
            fake_engine("opencode", true, AuthState::LoggedIn, true),
        ];

        let proposal = SetupProber::probe_with_statuses(
            "proj-1",
            Some(&dir),
            &statuses,
            &CrewGlobalSettings::default(),
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(proposal.profile.state, ProjectCrewProfileState::Proposed);
        assert_eq!(proposal.profile.max_depth, 1);
        assert_eq!(proposal.available_providers, vec!["codex", "opencode"]);
        assert!(proposal.detected_stack.contains(&"rust".to_owned()));
        assert!(proposal.detected_stack.contains(&"typescript".to_owned()));
        assert!(proposal.detected_checks.contains(&"cargo test".to_owned()));
        assert!(proposal.detected_checks.contains(&"npm test".to_owned()));
        assert!(
            proposal
                .detected_checks
                .contains(&"npm run typecheck".to_owned())
        );
        assert!(!proposal.profile.roster.is_empty());
        for bot in &proposal.profile.roster {
            assert!(
                proposal.available_providers.contains(&bot.provider),
                "bot {} used unavailable provider {}",
                bot.name,
                bot.provider
            );
        }
    }

    #[test]
    fn no_silent_model_swap_marks_ready_profile_stale_without_mutating_provider() {
        let statuses_initial = vec![
            fake_engine("claude", true, AuthState::LoggedIn, true),
            fake_engine("codex", true, AuthState::LoggedIn, true),
        ];
        let mut proposal = SetupProber::probe_with_statuses(
            "proj-2",
            None,
            &statuses_initial,
            &CrewGlobalSettings::default(),
        );
        proposal.profile.state = ProjectCrewProfileState::Ready;
        let original_providers: Vec<(String, String)> = proposal
            .profile
            .roster
            .iter()
            .map(|b| (b.id.clone(), b.provider.clone()))
            .collect();

        // Now `claude` signs out and `codex` is broken.
        let mut broken_codex = fake_engine("codex", true, AuthState::LoggedIn, true);
        broken_codex.compatibility = Some(EngineCompatibility {
            status: CompatibilityStatus::Broken,
            message: "0.0.1 is broken".to_owned(),
            recommended_version: None,
            recommended_command: None,
        });
        let statuses_after = vec![
            fake_engine("claude", true, AuthState::LoggedOut, true),
            broken_codex,
            fake_engine("opencode", true, AuthState::LoggedIn, true),
        ];

        let reasons = SetupProber::evaluate_staleness(&mut proposal.profile, &statuses_after);
        assert!(!reasons.is_empty());
        assert_eq!(proposal.profile.state, ProjectCrewProfileState::Stale);
        assert_eq!(proposal.profile.stale_reasons, reasons);

        // Invariant: NoSilentModelSwap — providers were NOT swapped to opencode.
        let after_providers: Vec<(String, String)> = proposal
            .profile
            .roster
            .iter()
            .map(|b| (b.id.clone(), b.provider.clone()))
            .collect();
        assert_eq!(original_providers, after_providers);
    }

    #[test]
    fn store_persists_global_settings_and_project_profile_with_audit() {
        let dir = std::env::temp_dir().join(format!("orbyn-profile-db-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Store::open(&dir.join("state.db"), "test-epoch").unwrap());
        let project = store
            .add_project(crate::store::NewProject {
                path: &dir.to_string_lossy(),
                name: "Demo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        let crew_store = ProjectCrewStore::new(store.clone());
        let mut settings = crew_store.global_settings().unwrap();
        assert_eq!(settings.max_parallel_bots, 4);
        assert_eq!(settings.turn_budget, 20);
        settings.max_parallel_bots = 6;
        settings.turn_budget = 25;
        crew_store
            .save_global_settings(&settings, "person")
            .unwrap();
        assert_eq!(crew_store.global_settings().unwrap().max_parallel_bots, 6);

        let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
        let proposal = crew_store
            .probe_and_propose(&project.id, Some(&dir), &statuses, "person")
            .unwrap();
        assert_eq!(proposal.profile.state, ProjectCrewProfileState::Proposed);

        let mut confirmed = proposal.profile;
        confirmed.state = ProjectCrewProfileState::Ready;
        confirmed.max_depth = 9; // Must be clamped/enforced to 1.
        let saved = crew_store
            .save_profile(&project.id, confirmed, Some(&statuses), "person")
            .unwrap();
        assert_eq!(saved.state, ProjectCrewProfileState::Ready);
        assert_eq!(saved.max_depth, 1);

        // Now mark codex signed out -> profile_with_staleness transitions Ready -> Stale durably.
        let signed_out = vec![fake_engine("codex", true, AuthState::LoggedOut, true)];
        let stale = crew_store
            .profile_with_staleness(&project.id, &signed_out)
            .unwrap();
        assert_eq!(stale.state, ProjectCrewProfileState::Stale);
        assert!(!stale.stale_reasons.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reprobe_keeps_saved_work_mode_and_explicit_thread_mode() {
        use orbyn_contracts::CrewThreadMode;

        let dir =
            std::env::temp_dir().join(format!("orbyn-profile-work-mode-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Store::open(&dir.join("state.db"), "test-epoch").unwrap());
        let project = store
            .add_project(crate::store::NewProject {
                path: &dir.to_string_lossy(),
                name: "Demo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        let crew_store = ProjectCrewStore::new(store.clone());
        let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];

        let proposal = crew_store
            .probe_and_propose(&project.id, Some(&dir), &statuses, "person")
            .unwrap();
        assert_eq!(proposal.profile.default_thread_mode, None);
        let mut defaults = crew_store.global_settings().unwrap();
        assert_eq!(defaults.default_thread_mode, CrewThreadMode::Team);
        let mut confirmed = proposal.profile;
        confirmed.state = ProjectCrewProfileState::Ready;
        confirmed.work_mode = CrewWorkMode::Parallel;
        confirmed.default_thread_mode = Some(CrewThreadMode::Team);
        let saved = crew_store
            .save_profile(&project.id, confirmed, Some(&statuses), "person")
            .unwrap();
        assert_eq!(saved.work_mode, CrewWorkMode::Parallel);

        defaults.default_thread_mode = CrewThreadMode::Solo;
        crew_store
            .save_global_settings(&defaults, "person")
            .unwrap();

        // The project still starts in Team after the global default changes.
        let reproposed = crew_store
            .probe_and_propose(&project.id, Some(&dir), &statuses, "person")
            .unwrap();
        assert_eq!(reproposed.profile.state, ProjectCrewProfileState::Proposed);
        assert_eq!(reproposed.profile.work_mode, CrewWorkMode::Parallel);
        assert_eq!(
            reproposed.profile.default_thread_mode,
            Some(CrewThreadMode::Team)
        );
        let stored = crew_store.profile(&project.id).unwrap();
        assert_eq!(stored.state, ProjectCrewProfileState::Proposed);
        assert_eq!(stored.work_mode, CrewWorkMode::Parallel);
        assert_eq!(stored.default_thread_mode, Some(CrewThreadMode::Team));

        // The next Save keeps the work mode too.
        let mut confirmed_again = reproposed.profile;
        confirmed_again.state = ProjectCrewProfileState::Ready;
        let saved_again = crew_store
            .save_profile(&project.id, confirmed_again, Some(&statuses), "person")
            .unwrap();
        assert_eq!(saved_again.work_mode, CrewWorkMode::Parallel);
        assert_eq!(saved_again.default_thread_mode, Some(CrewThreadMode::Team));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_reviewer_bot_returns_single_source_of_truth_and_refuses_stale_without_swapping() {
        let statuses_ok = vec![
            fake_engine("codex", true, AuthState::LoggedIn, true),
            fake_engine("claude", true, AuthState::LoggedIn, true),
        ];

        // Unconfigured -> ProfileNotReady with setup action
        let unconfigured = ProjectCrewProfile::unconfigured("proj-r");
        let err = resolve_reviewer_bot(&unconfigured, &statuses_ok).unwrap_err();
        assert!(matches!(
            err,
            ReviewerSetupError::ProfileNotReady {
                state: ProjectCrewProfileState::Unconfigured,
                ..
            }
        ));
        assert!(err.to_string().contains("Project Crew Setup"));

        // Ready with valid reviewer provider -> returns Reviewer bot config
        let mut profile = SetupProber::probe_with_statuses(
            "proj-r",
            None,
            &statuses_ok,
            &CrewGlobalSettings::default(),
        )
        .profile;
        profile.state = ProjectCrewProfileState::Ready;
        let reviewer = resolve_reviewer_bot(&profile, &statuses_ok).unwrap();
        assert_eq!(reviewer.role, CrewBotRole::Reviewer);
        let configured_provider = reviewer.provider.clone();

        // Reviewer's provider signs out (while another provider stays logged in) -> Stale, NO silent swap!
        let statuses_signed_out = vec![
            fake_engine(&configured_provider, true, AuthState::LoggedOut, true),
            fake_engine("opencode", true, AuthState::LoggedIn, true),
        ];
        let err = resolve_reviewer_bot(&profile, &statuses_signed_out).unwrap_err();
        match err {
            ReviewerSetupError::Stale {
                stale_reasons,
                action,
            } => {
                assert!(
                    stale_reasons
                        .iter()
                        .any(|r| r.contains(&configured_provider) && r.contains("signed out"))
                );
                assert!(action.contains("Project Crew Setup"));
            }
            other => panic!("expected Stale error, got {other:?}"),
        }

        // Missing provider -> Stale, and converts to CoreError::Stale (409)
        let err = resolve_reviewer_bot(&profile, &[]).unwrap_err();
        assert!(matches!(err, ReviewerSetupError::Stale { .. }));
        let core_err: CoreError = err.into();
        assert!(matches!(core_err, CoreError::Stale(_)));
        assert_eq!(core_err.status(), 409);
    }

    #[test]
    fn save_profile_rejects_empty_ready_roster_mismatched_project_id_and_corrupted_json() {
        let dir =
            std::env::temp_dir().join(format!("orbyn-profile-hard-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Store::open(&dir.join("state.db"), "test-epoch").unwrap());
        let project = store
            .add_project(crate::store::NewProject {
                path: &dir.to_string_lossy(),
                name: "Hard",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let crew_store = ProjectCrewStore::new(store.clone());

        // 1. Empty enabled roster cannot be confirmed Ready.
        let mut empty_ready = ProjectCrewProfile::unconfigured(&project.id);
        empty_ready.state = ProjectCrewProfileState::Ready;
        assert!(
            crew_store
                .save_profile(&project.id, empty_ready, Some(&[]), "person")
                .is_err()
        );

        // 2. Mismatched body.project_id is rejected.
        let mut mismatched = ProjectCrewProfile::unconfigured("other-project");
        mismatched.state = ProjectCrewProfileState::Proposed;
        assert!(
            crew_store
                .save_profile(&project.id, mismatched, None, "person")
                .is_err()
        );

        // 3. Invalid Region A transition returns CoreError::InvalidTransition (409).
        let err = validate_profile_transition(
            ProjectCrewProfileState::Unconfigured,
            ProjectCrewProfileState::Ready,
        )
        .unwrap_err();
        assert!(matches!(err, CoreError::InvalidTransition { .. }));
        assert_eq!(err.status(), 409);

        // 4. Corrupted JSON in settings / project_preferences fails closed with StoredDataDamaged.
        store
            .set_setting("crew_global_settings", "{not valid json")
            .unwrap();
        assert!(matches!(
            crew_store.global_settings(),
            Err(CoreError::StoredDataDamaged(_))
        ));

        // 5. SetupProber respects defaults.default_roster.
        let defaults = CrewGlobalSettings {
            default_roster: vec![CrewBotConfig {
                id: "custom-builder".to_owned(),
                name: "CustomBuilder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Diamond,
                face_color: "#112233".to_owned(),
                provider: "missing-provider".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::Max,
                worktree_isolated: true,
                enabled: true,
                skill_profile: None,
            }],
            ..CrewGlobalSettings::default()
        };
        let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
        let proposal = SetupProber::probe_with_statuses(&project.id, None, &statuses, &defaults);
        assert_eq!(proposal.profile.roster.len(), 1);
        assert_eq!(proposal.profile.roster[0].id, "custom-builder");
        assert_eq!(proposal.profile.roster[0].provider, "codex");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn fake_catalog(engine: &str, models: Vec<ModelInfo>) -> EngineModels {
        EngineModels {
            engine: engine.to_owned(),
            source: "engine".to_owned(),
            models,
            error: None,
            checked_at: "2026-01-01T00:00:00Z".to_owned(),
            fallback: false,
            options: Vec::new(),
            agents: Vec::new(),
            output_styles: Vec::new(),
            output_style: None,
            remembered: None,
        }
    }

    fn fake_model(id: &str, label: &str, is_default: bool) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            label: label.to_owned(),
            description: None,
            is_default,
            custom: false,
            options: Vec::new(),
            input_modalities: Vec::new(),
            upgrade: None,
        }
    }

    #[test]
    fn probe_with_models_picks_real_default_model_ids_and_normalizes_display_labels() {
        let statuses = vec![
            fake_engine("claude", true, AuthState::LoggedIn, true),
            fake_engine("codex", true, AuthState::LoggedIn, true),
        ];
        let mut models_by_engine = HashMap::new();
        models_by_engine.insert(
            "codex".to_owned(),
            fake_catalog(
                "codex",
                vec![
                    fake_model("fake-big", "Fake Big", true),
                    fake_model("fake-small", "Fake Small", false),
                ],
            ),
        );
        // `claude` omitted -> falls back to "default".

        let empty_proposal = SetupProber::probe_with_models(
            "proj-m1",
            None,
            &statuses,
            &models_by_engine,
            &HashMap::new(),
            &CrewGlobalSettings::default(),
        );
        let builder = empty_proposal
            .profile
            .roster
            .iter()
            .find(|b| b.id == "builder")
            .unwrap();
        assert_eq!(builder.provider, "claude");
        assert_eq!(builder.model, "default");
        let reviewer = empty_proposal
            .profile
            .roster
            .iter()
            .find(|b| b.id == "reviewer")
            .unwrap();
        assert_eq!(reviewer.provider, "codex");
        assert_eq!(reviewer.model, "fake-big");

        let mut custom_by_engine = HashMap::new();
        custom_by_engine.insert("codex".to_owned(), vec!["my-custom".to_owned()]);
        let defaults = CrewGlobalSettings {
            default_roster: vec![
                CrewBotConfig {
                    id: "default-sentinel".to_owned(),
                    name: "Sentinel".to_owned(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#4F8EF7".to_owned(),
                    provider: "codex".to_owned(),
                    model: "default".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "label-bot".to_owned(),
                    name: "LabelBot".to_owned(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Hex,
                    face_color: "#22C55E".to_owned(),
                    provider: "codex".to_owned(),
                    model: "Fake Small".to_owned(),
                    effort: BotEffort::Low,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "custom-bot".to_owned(),
                    name: "CustomBot".to_owned(),
                    role: CrewBotRole::Designer,
                    face_shape: BotFaceShape::Circle,
                    face_color: "#A855F7".to_owned(),
                    provider: "codex".to_owned(),
                    model: "my-custom".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "stale-model-bot".to_owned(),
                    name: "StaleModel".to_owned(),
                    role: CrewBotRole::Custom,
                    face_shape: BotFaceShape::Diamond,
                    face_color: "#F59E0B".to_owned(),
                    provider: "codex".to_owned(),
                    model: "DeepSeek V4".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "moved-provider-bot".to_owned(),
                    name: "Moved".to_owned(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Hex,
                    face_color: "#22C55E".to_owned(),
                    provider: "missing".to_owned(),
                    model: "old-provider-model".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
            ],
            ..CrewGlobalSettings::default()
        };

        let proposal = SetupProber::probe_with_models(
            "proj-m2",
            None,
            &statuses,
            &models_by_engine,
            &custom_by_engine,
            &defaults,
        );
        let by_id = |id: &str| proposal.profile.roster.iter().find(|b| b.id == id).unwrap();
        assert_eq!(by_id("default-sentinel").model, "fake-big");
        assert_eq!(by_id("label-bot").model, "fake-small");
        assert_eq!(by_id("custom-bot").model, "my-custom");
        assert_eq!(by_id("stale-model-bot").model, "fake-big");
        assert!(
            proposal
                .warnings
                .iter()
                .any(|w| w.contains("DeepSeek V4") && w.contains("fake-big")),
            "{:?}",
            proposal.warnings
        );
        assert_eq!(by_id("moved-provider-bot").provider, "codex");
        assert_eq!(by_id("moved-provider-bot").model, "fake-big");
    }

    #[test]
    fn evaluate_staleness_with_models_flags_unrecognized_model_without_silent_swap() {
        let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
        let mut models_by_engine = HashMap::new();
        models_by_engine.insert(
            "codex".to_owned(),
            fake_catalog(
                "codex",
                vec![
                    fake_model("fake-big", "Fake Big", true),
                    fake_model("fake-a", "Shared Label", false),
                    fake_model("fake-b", "Shared Label", false),
                ],
            ),
        );

        let mut profile = ProjectCrewProfile {
            project_id: "proj-stale".to_owned(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: None,
            work_mode: CrewWorkMode::Isolated,
            roster: vec![
                CrewBotConfig {
                    id: "builder".to_owned(),
                    name: "Builder".to_owned(),
                    role: CrewBotRole::Builder,
                    face_shape: BotFaceShape::Squircle,
                    face_color: "#4F8EF7".to_owned(),
                    provider: "codex".to_owned(),
                    model: "DeepSeek V4".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
                CrewBotConfig {
                    id: "ambig".to_owned(),
                    name: "Ambig".to_owned(),
                    role: CrewBotRole::Reviewer,
                    face_shape: BotFaceShape::Hex,
                    face_color: "#22C55E".to_owned(),
                    provider: "codex".to_owned(),
                    model: "Shared Label".to_owned(),
                    effort: BotEffort::Medium,
                    worktree_isolated: false,
                    enabled: true,
                    skill_profile: None,
                },
            ],
            max_parallel_bots: 4,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            updated_at: None,
        };

        let reasons = SetupProber::evaluate_staleness_with_models(
            &mut profile,
            &statuses,
            &models_by_engine,
            &HashMap::new(),
        );
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        assert!(reasons[0].contains("DeepSeek V4") && reasons[0].contains("not offered"));
        assert!(reasons[1].contains("Shared Label") && reasons[1].contains("not offered"));
        assert_eq!(profile.state, ProjectCrewProfileState::Stale);
        assert_eq!(profile.stale_reasons, reasons);
        // Invariant: NoSilentModelSwap — bot models were NOT mutated.
        assert_eq!(profile.roster[0].model, "DeepSeek V4");
        assert_eq!(profile.roster[1].model, "Shared Label");
    }

    #[test]
    fn save_profile_with_models_refuses_ready_with_unrecognized_model_and_normalizes_unique_label()
    {
        let dir =
            std::env::temp_dir().join(format!("orbyn-profile-models-{}", crate::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(Store::open(&dir.join("state.db"), "test-epoch").unwrap());
        let project = store
            .add_project(crate::store::NewProject {
                path: &dir.to_string_lossy(),
                name: "ModelCheck",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let crew_store = ProjectCrewStore::new(store.clone());

        let statuses = vec![fake_engine("codex", true, AuthState::LoggedIn, true)];
        let mut models_by_engine = HashMap::new();
        models_by_engine.insert(
            "codex".to_owned(),
            fake_catalog(
                "codex",
                vec![
                    fake_model("fake-big", "Fake Big", true),
                    fake_model("fake-small", "Fake Small", false),
                ],
            ),
        );

        let bot_with_model = |model: &str| CrewBotConfig {
            id: "builder".to_owned(),
            name: "Builder".to_owned(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".to_owned(),
            provider: "codex".to_owned(),
            model: model.to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        };
        let ready_profile = |model: &str| ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: None,
            work_mode: CrewWorkMode::Isolated,
            roster: vec![bot_with_model(model)],
            max_parallel_bots: 4,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            updated_at: None,
        };

        let err = crew_store
            .save_profile_with_models(
                &project.id,
                ready_profile("DeepSeek V4"),
                Some(&statuses),
                &models_by_engine,
                &HashMap::new(),
                "person",
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");
        assert!(err.to_string().contains("not offered by provider"), "{err}");

        let saved_label = crew_store
            .save_profile_with_models(
                &project.id,
                ready_profile("Fake Small"),
                Some(&statuses),
                &models_by_engine,
                &HashMap::new(),
                "person",
            )
            .unwrap();
        assert_eq!(saved_label.state, ProjectCrewProfileState::Ready);
        assert_eq!(saved_label.roster[0].model, "fake-small");

        let mut custom_by_engine = HashMap::new();
        custom_by_engine.insert("codex".to_owned(), vec!["gone".to_owned()]);
        let saved_custom = crew_store
            .save_profile_with_models(
                &project.id,
                ready_profile("gone"),
                Some(&statuses),
                &models_by_engine,
                &custom_by_engine,
                "person",
            )
            .unwrap();
        assert_eq!(saved_custom.state, ProjectCrewProfileState::Ready);
        assert_eq!(saved_custom.roster[0].model, "gone");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn fake_option(id: &str, values: &[(&str, bool)]) -> orbyn_contracts::ModelOption {
        orbyn_contracts::ModelOption {
            id: id.to_owned(),
            label: id.to_owned(),
            values: values
                .iter()
                .map(|(value_id, default)| orbyn_contracts::ModelOptionValue {
                    id: (*value_id).to_owned(),
                    label: (*value_id).to_owned(),
                    default: *default,
                    description: None,
                })
                .collect(),
        }
    }

    fn fake_model_with_options(
        id: &str,
        label: &str,
        is_default: bool,
        options: Vec<orbyn_contracts::ModelOption>,
    ) -> ModelInfo {
        ModelInfo {
            options,
            ..fake_model(id, label, is_default)
        }
    }

    #[test]
    fn bot_effort_serde_round_trip_supports_default_and_extra_high_aliases() {
        assert_eq!(BotEffort::default(), BotEffort::Default);
        let cases = [
            (BotEffort::Default, "\"default\""),
            (BotEffort::Low, "\"low\""),
            (BotEffort::Medium, "\"medium\""),
            (BotEffort::High, "\"high\""),
            (BotEffort::ExtraHigh, "\"xhigh\""),
            (BotEffort::Max, "\"max\""),
        ];
        for (variant, wire) in cases {
            let encoded = serde_json::to_string(&variant).unwrap();
            assert_eq!(encoded, wire);
            let decoded: BotEffort = serde_json::from_str(wire).unwrap();
            assert_eq!(decoded, variant);
        }
        let alias_decoded: BotEffort = serde_json::from_str("\"extra_high\"").unwrap();
        assert_eq!(alias_decoded, BotEffort::ExtraHigh);
        assert_eq!(serde_json::to_string(&alias_decoded).unwrap(), "\"xhigh\"");
    }

    #[test]
    fn bot_effort_from_wire_is_case_resilient() {
        assert_eq!(bot_effort_from_wire(" DEFAULT "), Some(BotEffort::Default));
        assert_eq!(bot_effort_from_wire("Low"), Some(BotEffort::Low));
        assert_eq!(bot_effort_from_wire("MEDIUM"), Some(BotEffort::Medium));
        assert_eq!(bot_effort_from_wire("High"), Some(BotEffort::High));
        assert_eq!(bot_effort_from_wire("XHIGH"), Some(BotEffort::ExtraHigh));
        assert_eq!(
            bot_effort_from_wire("Extra_High"),
            Some(BotEffort::ExtraHigh)
        );
        assert_eq!(bot_effort_from_wire("MAX"), Some(BotEffort::Max));
    }

    #[test]
    fn resolve_proposed_bot_effort_handles_catalogs_custom_models_and_non_authoritative() {
        // 1. OpenCode catalog (authoritative, no effort option on model or catalog) -> Default.
        let opencode = fake_catalog(
            "opencode",
            vec![fake_model("opencode/big-pickle", "Big Pickle", true)],
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::High, Some(&opencode), "opencode/big-pickle"),
            BotEffort::Default
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Medium, Some(&opencode), "default"),
            BotEffort::Default
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Default, Some(&opencode), "opencode/big-pickle"),
            BotEffort::Default
        );

        // 2. Claude catalog (low, medium [default], high, max).
        let claude = fake_catalog(
            "claude",
            vec![fake_model_with_options(
                "claude-sonnet",
                "Claude Sonnet",
                true,
                vec![fake_option(
                    "effort",
                    &[
                        ("low", false),
                        ("medium", true),
                        ("high", false),
                        ("max", false),
                    ],
                )],
            )],
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::High, Some(&claude), "claude-sonnet"),
            BotEffort::High
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Max, Some(&claude), "claude-sonnet"),
            BotEffort::Max
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&claude), "claude-sonnet"),
            BotEffort::Medium
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Default, Some(&claude), "claude-sonnet"),
            BotEffort::Default
        );

        // 3. Codex catalog (low, medium [default], high, xhigh).
        let codex = fake_catalog(
            "codex",
            vec![fake_model_with_options(
                "gpt-5-codex",
                "GPT-5 Codex",
                true,
                vec![fake_option(
                    "effort",
                    &[
                        ("low", false),
                        ("medium", true),
                        ("high", false),
                        ("xhigh", false),
                    ],
                )],
            )],
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&codex), "gpt-5-codex"),
            BotEffort::ExtraHigh
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Max, Some(&codex), "gpt-5-codex"),
            BotEffort::Medium
        );
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::Default, Some(&codex), "gpt-5-codex"),
            BotEffort::Default
        );

        // 4. Custom/unlisted model:
        //    a) catalog.options has no effort option -> keeps preferred.
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::ExtraHigh, Some(&codex), "my-custom"),
            BotEffort::ExtraHigh
        );
        //    b) catalog.options has an effort option -> keeps Default/supported, else Default.
        let mut codex_with_global_effort = codex.clone();
        codex_with_global_effort.options =
            vec![fake_option("effort", &[("low", false), ("high", true)])];
        assert_eq!(
            resolve_proposed_bot_effort(
                BotEffort::High,
                Some(&codex_with_global_effort),
                "my-custom"
            ),
            BotEffort::High
        );
        assert_eq!(
            resolve_proposed_bot_effort(
                BotEffort::Default,
                Some(&codex_with_global_effort),
                "my-custom"
            ),
            BotEffort::Default
        );
        assert_eq!(
            resolve_proposed_bot_effort(
                BotEffort::Max,
                Some(&codex_with_global_effort),
                "my-custom"
            ),
            BotEffort::Default
        );

        // 5. Non-authoritative catalog or None -> keeps preferred.
        assert_eq!(
            resolve_proposed_bot_effort(BotEffort::ExtraHigh, None, "gpt-5-codex"),
            BotEffort::ExtraHigh
        );
        let mut fallback_catalog = opencode.clone();
        fallback_catalog.fallback = true;
        assert_eq!(
            resolve_proposed_bot_effort(
                BotEffort::High,
                Some(&fallback_catalog),
                "opencode/big-pickle"
            ),
            BotEffort::High
        );
        let mut errored_catalog = opencode;
        errored_catalog.error = Some("probe failed".to_owned());
        assert_eq!(
            resolve_proposed_bot_effort(
                BotEffort::High,
                Some(&errored_catalog),
                "opencode/big-pickle"
            ),
            BotEffort::High
        );
    }

    #[test]
    fn probe_with_models_proposes_default_effort_for_opencode_without_effort_levels() {
        let statuses = vec![fake_engine("opencode", true, AuthState::LoggedIn, true)];
        let mut models_by_engine = HashMap::new();
        models_by_engine.insert(
            "opencode".to_owned(),
            fake_catalog(
                "opencode",
                vec![fake_model("opencode/big-pickle", "Big Pickle", true)],
            ),
        );

        let fallback_proposal = SetupProber::probe_with_models(
            "proj-oc-1",
            None,
            &statuses,
            &models_by_engine,
            &HashMap::new(),
            &CrewGlobalSettings::default(),
        );
        assert_eq!(fallback_proposal.profile.roster.len(), 3);
        for bot in &fallback_proposal.profile.roster {
            assert_eq!(bot.provider, "opencode");
            assert_eq!(bot.model, "opencode/big-pickle");
            assert_eq!(bot.effort, BotEffort::Default, "bot {} effort", bot.id);
        }

        let defaults = CrewGlobalSettings {
            default_roster: vec![CrewBotConfig {
                id: "custom-builder".to_owned(),
                name: "CustomBuilder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".to_owned(),
                provider: "opencode".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            }],
            ..CrewGlobalSettings::default()
        };
        let custom_proposal = SetupProber::probe_with_models(
            "proj-oc-2",
            None,
            &statuses,
            &models_by_engine,
            &HashMap::new(),
            &defaults,
        );
        assert_eq!(custom_proposal.profile.roster[0].effort, BotEffort::Default);
    }

    #[test]
    fn runtime_start_issue_and_problem_transition_ready_profile_to_stale_without_swapping() {
        use orbyn_contracts::{EngineStartIssue, EngineStartIssueKind};

        let make_ready = || ProjectCrewProfile {
            project_id: "proj-runtime".to_owned(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(orbyn_contracts::CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            roster: vec![CrewBotConfig {
                id: "reviewer".to_owned(),
                name: "Reviewer".to_owned(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_color: "#22C55E".to_owned(),
                provider: "claude".to_owned(),
                model: "claude-opus".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
                skill_profile: None,
            }],
            max_parallel_bots: 4,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: CREW_MAX_DEPTH,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            updated_at: None,
        };

        // 1. Runtime SignedOut start_issue (even when cached auth still says LoggedIn).
        let mut signed_out = fake_engine("claude", true, AuthState::LoggedIn, true);
        signed_out.start_issue = Some(EngineStartIssue {
            kind: EngineStartIssueKind::SignedOut,
            message: "Sign in to Claude again.".to_owned(),
            at: "2026-12-11T00:00:00Z".to_owned(),
        });
        let mut p1 = make_ready();
        let reasons1 = SetupProber::evaluate_staleness(&mut p1, std::slice::from_ref(&signed_out));
        assert_eq!(p1.state, ProjectCrewProfileState::Stale);
        assert_eq!(p1.roster[0].provider, "claude");
        assert_eq!(p1.roster[0].model, "claude-opus");
        assert!(
            reasons1.iter().any(|r| r.contains("signed out")),
            "{reasons1:?}"
        );
        assert!(matches!(
            resolve_reviewer_bot(&p1, std::slice::from_ref(&signed_out)),
            Err(ReviewerSetupError::Stale { .. })
        ));

        // 2. Runtime Failed start_issue.
        let mut failed_start = fake_engine("claude", true, AuthState::LoggedIn, true);
        failed_start.start_issue = Some(EngineStartIssue {
            kind: EngineStartIssueKind::Failed,
            message: "Claude binary exited immediately.".to_owned(),
            at: "2026-12-11T00:00:00Z".to_owned(),
        });
        let mut p2 = make_ready();
        let reasons2 =
            SetupProber::evaluate_staleness(&mut p2, std::slice::from_ref(&failed_start));
        assert_eq!(p2.state, ProjectCrewProfileState::Stale);
        assert!(
            reasons2
                .iter()
                .any(|r| r.contains("launch failed") && r.contains("exited immediately")),
            "{reasons2:?}"
        );
        assert!(matches!(
            resolve_reviewer_bot(&make_ready(), std::slice::from_ref(&failed_start)),
            Err(ReviewerSetupError::Stale { .. })
        ));

        // 3. Runtime status.problem without compatibility broken flag.
        let mut with_problem = fake_engine("claude", true, AuthState::LoggedIn, true);
        with_problem.problem = Some("The engine host stopped responding.".to_owned());
        let mut p3 = make_ready();
        let reasons3 =
            SetupProber::evaluate_staleness(&mut p3, std::slice::from_ref(&with_problem));
        assert_eq!(p3.state, ProjectCrewProfileState::Stale);
        assert!(
            reasons3
                .iter()
                .any(|r| r.contains("provider problem") && r.contains("stopped responding")),
            "{reasons3:?}"
        );
    }

    #[test]
    fn validate_bot_roster_validates_and_trims_skill_profile() {
        let dir = crate::testing::TempDir::new();
        let store = Store::open(&dir.path().join("db.sqlite3"), "test").unwrap();
        store
            .save_profile(&orbyn_contracts::SkillProfile {
                id: "frontend-specialist".into(),
                name: "Frontend Specialist".into(),
                skills: vec!["orbyn-ui-design".into()],
            })
            .unwrap();

        let make_bot = |skill_profile: Option<&str>| CrewBotConfig {
            id: "builder".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Circle,
            face_color: "#4F8EF7".into(),
            provider: "claude".into(),
            model: "default".into(),
            effort: BotEffort::Default,
            worktree_isolated: false,
            enabled: true,
            skill_profile: skill_profile.map(str::to_owned),
        };

        // Empty/whitespace, control chars, and unknown profiles are rejected.
        for bad in ["", "   ", "bad\nprofile", "does-not-exist"] {
            let mut roster = vec![make_bot(Some(bad))];
            assert!(
                matches!(
                    validate_bot_roster(&store, &mut roster),
                    Err(CoreError::Invalid(_))
                ),
                "expected invalid for {bad:?}"
            );
        }

        // Default and existing saved profiles succeed and are trimmed.
        let mut default_roster = vec![make_bot(Some(" default "))];
        validate_bot_roster(&store, &mut default_roster).unwrap();
        assert_eq!(default_roster[0].skill_profile.as_deref(), Some("default"));

        let mut custom_roster = vec![make_bot(Some("  frontend-specialist  "))];
        validate_bot_roster(&store, &mut custom_roster).unwrap();
        assert_eq!(
            custom_roster[0].skill_profile.as_deref(),
            Some("frontend-specialist")
        );
    }
}
