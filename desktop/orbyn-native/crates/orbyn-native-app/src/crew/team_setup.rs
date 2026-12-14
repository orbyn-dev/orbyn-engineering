//! Cross-provider Team Setup configuration models and validation for Orbyn Crew.

use std::fmt;

use crate::crew::CrewRole;

pub use crate::crew::team_setup_render::render_team_setup;

/// Minimum allowed parallel Crew bots.
pub const MIN_PARALLEL_BOTS: u8 = 1;

/// Maximum allowed parallel Crew bots.
pub const MAX_PARALLEL_BOTS: u8 = 8;

/// Supported model providers available to Crew bots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Claude,
    Codex,
    Gemini,
    DeepSeek,
    Cursor,
    OpenCode,
    Ollama,
    Custom,
}

impl ProviderKind {
    /// All canonical provider kinds in display order.
    pub const ALL: [Self; 8] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::DeepSeek,
        Self::Cursor,
        Self::OpenCode,
        Self::Ollama,
        Self::Custom,
    ];

    /// Human-readable provider display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::Ollama => "Ollama",
            Self::Custom => "Custom",
        }
    }

    /// Parses a provider label (case-insensitive), falling back to [`Self::Custom`].
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            "gemini" => Self::Gemini,
            "deepseek" => Self::DeepSeek,
            "cursor" => Self::Cursor,
            "opencode" => Self::OpenCode,
            "ollama" => Self::Ollama,
            _ => Self::Custom,
        }
    }

    /// Maps this provider to [`orbyn_native_ui::ProviderKind`] for rendering vector logos.
    pub const fn ui_provider(self) -> orbyn_native_ui::ProviderKind {
        match self {
            Self::Claude => orbyn_native_ui::ProviderKind::Claude,
            Self::Codex => orbyn_native_ui::ProviderKind::Codex,
            Self::Gemini => orbyn_native_ui::ProviderKind::Gemini,
            Self::DeepSeek => orbyn_native_ui::ProviderKind::DeepSeek,
            Self::Cursor => orbyn_native_ui::ProviderKind::Cursor,
            Self::OpenCode => orbyn_native_ui::ProviderKind::OpenCode,
            Self::Ollama => orbyn_native_ui::ProviderKind::Ollama,
            Self::Custom => orbyn_native_ui::ProviderKind::Custom,
        }
    }

    /// Embedded SVG asset path under `assets/providers/` for crisp provider marks.
    pub const fn svg_path(self) -> &'static str {
        match self {
            Self::Claude => "providers/claude.svg",
            Self::Codex => "providers/codex.svg",
            Self::Gemini => "providers/gemini.svg",
            Self::DeepSeek => "providers/deepseek.svg",
            Self::Cursor => "providers/cursor.svg",
            Self::OpenCode => "providers/opencode.svg",
            Self::Ollama => "providers/ollama.svg",
            Self::Custom => "providers/custom.svg",
        }
    }
}

/// One selectable model entry in [`ProviderCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderModelOption {
    pub provider: ProviderKind,
    pub model_id: String,
    pub display_name: String,
    pub enabled: bool,
}

/// Canonical cross-provider model catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCatalog {
    models: Vec<ProviderModelOption>,
}

impl Default for ProviderCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderCatalog {
    /// Creates a catalog pre-populated with canonical models across all supported providers.
    pub fn new() -> Self {
        let entries = [
            (ProviderKind::Claude, "claude-opus-4-6", "Opus 4.6"),
            (ProviderKind::Claude, "claude-sonnet-4-6", "Sonnet 4.6"),
            (ProviderKind::Codex, "gpt-5.2-codex", "GPT-5.2"),
            (ProviderKind::Codex, "o4-mini", "o4-mini"),
            (ProviderKind::Gemini, "gemini-2.5-pro", "2.5 Pro"),
            (ProviderKind::Gemini, "gemini-2.5-flash", "2.5 Flash"),
            (ProviderKind::DeepSeek, "deepseek-reasoner", "Reasoner"),
            (ProviderKind::DeepSeek, "deepseek-chat", "Chat V3"),
            (ProviderKind::Cursor, "cursor-composer", "Composer"),
            (ProviderKind::OpenCode, "opencode-zen", "Zen"),
            (ProviderKind::Ollama, "qwen2.5-coder:32b", "Qwen2.5 32B"),
            (ProviderKind::Ollama, "llama3.3:70b", "Llama 3.3 70B"),
        ];

        Self {
            models: entries
                .into_iter()
                .map(|(provider, model_id, display_name)| ProviderModelOption {
                    provider,
                    model_id: model_id.to_owned(),
                    display_name: display_name.to_owned(),
                    enabled: true,
                })
                .collect(),
        }
    }

    /// Returns all registered model options regardless of enabled state.
    pub fn all_models(&self) -> &[ProviderModelOption] {
        &self.models
    }

    /// Returns all currently enabled models across every enabled provider.
    pub fn enabled_models(&self) -> Vec<&ProviderModelOption> {
        self.models.iter().filter(|m| m.enabled).collect()
    }

    /// Returns `true` if at least one model is registered under `provider`.
    pub fn has_provider_models(&self, provider: ProviderKind) -> bool {
        self.models.iter().any(|m| m.provider == provider)
    }

    /// Returns `true` if at least one model under `provider` is enabled.
    pub fn is_provider_enabled(&self, provider: ProviderKind) -> bool {
        self.models
            .iter()
            .any(|m| m.provider == provider && m.enabled)
    }

    /// Toggles all models belonging to `provider` and returns the resulting enabled state.
    pub fn toggle_provider_enabled(&mut self, provider: ProviderKind) -> bool {
        let next = !self.is_provider_enabled(provider);
        self.set_provider_enabled(provider, next);
        next
    }

    /// Enables or disables all models belonging to `provider`.
    pub fn set_provider_enabled(&mut self, provider: ProviderKind, enabled: bool) {
        for model in &mut self.models {
            if model.provider == provider {
                model.enabled = enabled;
            }
        }
    }

    /// Returns `true` if `model_id` exists under `provider` and is currently enabled.
    pub fn is_model_enabled(&self, provider: ProviderKind, model_id: &str) -> bool {
        self.models
            .iter()
            .any(|m| m.provider == provider && m.model_id == model_id && m.enabled)
    }

    /// Looks up a model option by `(provider, model_id)`.
    pub fn find_model(
        &self,
        provider: ProviderKind,
        model_id: &str,
    ) -> Option<&ProviderModelOption> {
        self.models
            .iter()
            .find(|m| m.provider == provider && m.model_id == model_id)
    }

    /// Registers a custom model under [`ProviderKind::Custom`], ignoring blank or duplicate IDs.
    pub fn add_custom_model(
        &mut self,
        model_id: impl Into<String>,
        display_name: impl Into<String>,
    ) {
        let model_id = model_id.into().trim().to_owned();
        if model_id.is_empty() || self.find_model(ProviderKind::Custom, &model_id).is_some() {
            return;
        }
        let raw_name = display_name.into();
        let display_name = raw_name.trim();
        let display_name = if display_name.is_empty() {
            model_id.clone()
        } else {
            display_name.to_owned()
        };
        self.models.push(ProviderModelOption {
            provider: ProviderKind::Custom,
            model_id,
            display_name,
            enabled: true,
        });
    }
}

/// Reasoning/compute effort tier for a Crew bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffortLevel {
    Low,
    Medium,
    High,
    Max,
}

impl EffortLevel {
    /// All effort levels in ascending order.
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Max];

    /// Human-readable effort pill label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Max => "Max",
        }
    }
}

/// Per-role bot configuration editable in Team Setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotSetupConfig {
    pub role: CrewRole,
    pub enabled: bool,
    pub provider: ProviderKind,
    pub model_id: String,
    pub effort: EffortLevel,
    pub isolated_worktree: bool,
}

/// Errors returned when validating a model assignment in [`TeamSetupState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamSetupError {
    UnknownModel {
        provider: ProviderKind,
        model_id: String,
    },
    ModelDisabled {
        provider: ProviderKind,
        model_id: String,
    },
}

impl fmt::Display for TeamSetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownModel { provider, model_id } => write!(
                f,
                "unknown model `{model_id}` for provider {}",
                provider.label()
            ),
            Self::ModelDisabled { provider, model_id } => write!(
                f,
                "model `{model_id}` is disabled for provider {}",
                provider.label()
            ),
        }
    }
}

impl std::error::Error for TeamSetupError {}

/// Editable Crew team setup state covering all 4 roles, provider catalog, concurrency, and checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamSetupState {
    pub bots: [BotSetupConfig; 4],
    pub catalog: ProviderCatalog,
    pub max_parallel_bots: u8,
    pub checks_before_closing: Vec<String>,
}

impl Default for TeamSetupState {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamSetupState {
    /// Builds canonical Phase 3 Team Setup defaults.
    pub fn new() -> Self {
        Self {
            bots: [
                BotSetupConfig {
                    role: CrewRole::Chief,
                    enabled: true,
                    provider: ProviderKind::Claude,
                    model_id: "claude-opus-4-6".to_owned(),
                    effort: EffortLevel::High,
                    isolated_worktree: false,
                },
                BotSetupConfig {
                    role: CrewRole::Builder,
                    enabled: true,
                    provider: ProviderKind::Codex,
                    model_id: "gpt-5.2-codex".to_owned(),
                    effort: EffortLevel::High,
                    isolated_worktree: true,
                },
                BotSetupConfig {
                    role: CrewRole::Reviewer,
                    enabled: true,
                    provider: ProviderKind::DeepSeek,
                    model_id: "deepseek-reasoner".to_owned(),
                    effort: EffortLevel::Max,
                    isolated_worktree: true,
                },
                BotSetupConfig {
                    role: CrewRole::Researcher,
                    enabled: true,
                    provider: ProviderKind::Gemini,
                    model_id: "gemini-2.5-pro".to_owned(),
                    effort: EffortLevel::Medium,
                    isolated_worktree: false,
                },
            ],
            catalog: ProviderCatalog::new(),
            max_parallel_bots: 4,
            checks_before_closing: vec![
                "cargo fmt --check".to_owned(),
                "cargo clippy -- -D warnings".to_owned(),
                "cargo test".to_owned(),
            ],
        }
    }

    /// Returns the setup config for `role`.
    pub fn bot(&self, role: CrewRole) -> &BotSetupConfig {
        &self.bots[role.index()]
    }

    /// Returns a mutable setup config for `role`.
    pub fn bot_mut(&mut self, role: CrewRole) -> &mut BotSetupConfig {
        &mut self.bots[role.index()]
    }

    /// Increments `max_parallel_bots`, clamped to [`MAX_PARALLEL_BOTS`].
    pub fn increment_parallel(&mut self) -> u8 {
        self.max_parallel_bots = self
            .max_parallel_bots
            .saturating_add(1)
            .clamp(MIN_PARALLEL_BOTS, MAX_PARALLEL_BOTS);
        self.max_parallel_bots
    }

    /// Decrements `max_parallel_bots`, clamped to [`MIN_PARALLEL_BOTS`].
    pub fn decrement_parallel(&mut self) -> u8 {
        self.max_parallel_bots = self
            .max_parallel_bots
            .saturating_sub(1)
            .clamp(MIN_PARALLEL_BOTS, MAX_PARALLEL_BOTS);
        self.max_parallel_bots
    }

    /// Adds a trimmed check command to `checks_before_closing`, rejecting blank or duplicate entries.
    pub fn add_check(&mut self, check: &str) -> bool {
        let trimmed = check.trim();
        if trimmed.is_empty() || self.checks_before_closing.iter().any(|c| c == trimmed) {
            return false;
        }
        self.checks_before_closing.push(trimmed.to_owned());
        true
    }

    /// Removes `check` (trimmed) from `checks_before_closing`. Returns `true` if removed.
    pub fn remove_check(&mut self, check: &str) -> bool {
        let trimmed = check.trim();
        let before = self.checks_before_closing.len();
        self.checks_before_closing.retain(|c| c != trimmed);
        self.checks_before_closing.len() != before
    }

    /// Assigns `(provider, model_id)` to `role` across any enabled provider in [`ProviderCatalog`].
    pub fn select_bot_model(
        &mut self,
        role: CrewRole,
        provider: ProviderKind,
        model_id: &str,
    ) -> Result<(), TeamSetupError> {
        let Some(entry) = self.catalog.find_model(provider, model_id) else {
            return Err(TeamSetupError::UnknownModel {
                provider,
                model_id: model_id.to_owned(),
            });
        };
        if !entry.enabled {
            return Err(TeamSetupError::ModelDisabled {
                provider,
                model_id: model_id.to_owned(),
            });
        }
        let resolved_id = entry.model_id.clone();

        let bot = self.bot_mut(role);
        bot.provider = provider;
        bot.model_id = resolved_id;
        Ok(())
    }

    /// Sets the reasoning/compute [`EffortLevel`] for `role`.
    pub fn set_bot_effort(&mut self, role: CrewRole, effort: EffortLevel) {
        self.bot_mut(role).effort = effort;
    }

    /// Toggles whether `role` participates in Crew runs.
    pub fn toggle_bot_enabled(&mut self, role: CrewRole) -> bool {
        let bot = self.bot_mut(role);
        bot.enabled = !bot.enabled;
        bot.enabled
    }

    /// Toggles isolated Git worktree execution for `role`.
    pub fn toggle_bot_worktree(&mut self, role: CrewRole) -> bool {
        let bot = self.bot_mut(role);
        bot.isolated_worktree = !bot.isolated_worktree;
        bot.isolated_worktree
    }
}
