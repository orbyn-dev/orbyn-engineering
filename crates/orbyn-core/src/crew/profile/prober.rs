use std::collections::HashMap;
use std::path::Path;

use orbyn_contracts::{
    BotEffort, BotFaceShape, CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewExecutionPolicy,
    CrewGlobalSettings, CrewWorkMode, DEFAULT_CHIEF_WAKE_CEILING, EngineModels, EngineStatus,
    ProjectCrewProfile, ProjectCrewProfileState, SetupProbeProposal,
};
use serde_json::Value;

use super::models::{
    ResolvedBotModel, default_model_id, is_authoritative_catalog, resolve_bot_model,
    resolve_proposed_bot_effort,
};
use super::validation::unavailable_reason;
use crate::agents::provider_facts::ProviderFacts;
use crate::conversation::automations::rfc3339;
use crate::util::unix_now;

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
                        // Disabled entries stay exactly as configured; only enabled defaults
                        // are reconciled with the available providers and model catalogs.
                        if !bot.enabled {
                            return bot;
                        }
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
                                | ResolvedBotModel::MatchedLabel(id) => {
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
                        id: "chief".to_owned(),
                        name: "Chief of Staff".to_owned(),
                        role: CrewBotRole::Architect,
                        face_shape: BotFaceShape::Diamond,
                        face_style: defaults.default_face_style,
                        face_color: "#F59E0B".to_owned(),
                        provider: writer_provider.id.clone(),
                        model: writer_model.clone(),
                        effort: resolve_proposed_bot_effort(
                            BotEffort::Medium,
                            writer_catalog,
                            &writer_model,
                        ),
                        worktree_isolated: false,
                        enabled: true,
                        skill_profile: None,
                    },
                    CrewBotConfig {
                        id: "builder".to_owned(),
                        name: "Builder".to_owned(),
                        role: CrewBotRole::Builder,
                        face_shape: BotFaceShape::Squircle,
                        face_style: defaults.default_face_style,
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
                        face_style: defaults.default_face_style,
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
                        face_style: defaults.default_face_style,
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
            chief_wake_ceiling: Some(DEFAULT_CHIEF_WAKE_CEILING),
            // New profiles pin continuous version 1; re-probe keeps the current effective
            // policy in store::probe_and_propose, so legacy/explicit-finite stay finite.
            execution_policy: Some(CrewExecutionPolicy::continuous()),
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
