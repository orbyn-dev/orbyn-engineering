//! Data models, onboarding state machine, provider/shortcut catalogs, and callbacks.

use std::sync::Arc;

use gpui::{App, Window};
use orbyn_native_theme::{RgbaColor, ThemeMode};
use orbyn_native_ui::{OrbynThemeContext, ProviderKind, StatusTone};

/// Supported auto-cleanup intervals (days) for isolated git worktrees.
pub const AUTO_CLEANUP_OPTIONS: [u16; 3] = [7, 14, 30];

/// Ordered provider catalog shown in Onboarding Step 2.
pub const ONBOARDING_PROVIDERS: [ProviderKind; 7] = [
    ProviderKind::Claude,
    ProviderKind::Codex,
    ProviderKind::Gemini,
    ProviderKind::DeepSeek,
    ProviderKind::Cursor,
    ProviderKind::OpenCode,
    ProviderKind::Ollama,
];

/// Callback invoked when the active theme changes via Settings or Onboarding.
pub type ThemeChangeCallback = Arc<dyn Fn(ThemeMode, &mut Window, &mut App)>;

/// Callback invoked when Reduce Motion toggles via Settings or Onboarding.
pub type ReduceMotionCallback = Arc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when Onboarding completes Step 3 or is skipped.
pub type OnboardingCompleteCallback = Arc<dyn Fn(&OnboardingState, &mut Window, &mut App)>;

/// Callback invoked when a provider status or default provider changes.
pub type ProviderChangeCallback = Arc<dyn Fn(&ProviderAccount, &mut Window, &mut App)>;

/// Steps in the calm 3-step first-run onboarding flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OnboardingStep {
    #[default]
    WelcomeAppearance,
    ConnectProvider,
    PickProject,
}

impl OnboardingStep {
    pub const fn number(self) -> u8 {
        match self {
            Self::WelcomeAppearance => 1,
            Self::ConnectProvider => 2,
            Self::PickProject => 3,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::WelcomeAppearance => "Welcome & Appearance",
            Self::ConnectProvider => "Connect Engine / Provider",
            Self::PickProject => "Pick Project & Start",
        }
    }
}

/// Deterministic state machine for the calm 3-step onboarding flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingState {
    step: OnboardingStep,
    selected_theme: ThemeMode,
    connected_provider: Option<String>,
    project_path: Option<String>,
    completed: bool,
    skipped: bool,
}

impl OnboardingState {
    pub fn new(initial_theme: ThemeMode) -> Self {
        Self {
            step: OnboardingStep::WelcomeAppearance,
            selected_theme: initial_theme,
            connected_provider: None,
            project_path: None,
            completed: false,
            skipped: false,
        }
    }

    pub const fn step(&self) -> OnboardingStep {
        self.step
    }

    pub const fn step_number(&self) -> u8 {
        self.step.number()
    }

    pub const fn is_completed(&self) -> bool {
        self.completed
    }

    pub const fn is_skipped(&self) -> bool {
        self.skipped
    }

    pub const fn selected_theme(&self) -> ThemeMode {
        self.selected_theme
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.selected_theme = theme;
    }

    pub fn connected_provider(&self) -> Option<&str> {
        self.connected_provider.as_deref()
    }

    pub fn set_connected_provider(&mut self, provider: Option<String>) {
        self.connected_provider = provider.filter(|p| !p.trim().is_empty());
    }

    pub fn project_path(&self) -> Option<&str> {
        self.project_path.as_deref()
    }

    pub fn set_project_path(&mut self, path: Option<String>) {
        self.project_path = path.filter(|p| !p.trim().is_empty());
    }

    /// Returns `true` when the current onboarding step has satisfied its prerequisites.
    pub fn can_advance(&self) -> bool {
        match self.step {
            OnboardingStep::WelcomeAppearance => true,
            OnboardingStep::ConnectProvider => self.connected_provider.is_some(),
            OnboardingStep::PickProject => self.project_path.is_some(),
        }
    }

    /// Advances to the next step (or completes onboarding from step 3) when `can_advance()` is true.
    pub fn advance(&mut self) -> bool {
        if !self.can_advance() {
            return false;
        }
        match self.step {
            OnboardingStep::WelcomeAppearance => {
                self.step = OnboardingStep::ConnectProvider;
                true
            }
            OnboardingStep::ConnectProvider => {
                self.step = OnboardingStep::PickProject;
                true
            }
            OnboardingStep::PickProject => self.complete(),
        }
    }

    /// Navigates back one step. Returns `false` if already on step 1.
    pub fn back(&mut self) -> bool {
        match self.step {
            OnboardingStep::WelcomeAppearance => false,
            OnboardingStep::ConnectProvider => {
                self.step = OnboardingStep::WelcomeAppearance;
                true
            }
            OnboardingStep::PickProject => {
                self.step = OnboardingStep::ConnectProvider;
                true
            }
        }
    }

    /// Marks onboarding complete when on step 3 with a valid project selection.
    pub fn complete(&mut self) -> bool {
        if self.step == OnboardingStep::PickProject && self.can_advance() {
            self.completed = true;
            self.skipped = false;
            true
        } else {
            false
        }
    }

    /// Marks onboarding skipped and completed from any step.
    pub fn skip(&mut self) {
        self.skipped = true;
        self.completed = true;
    }
}

/// Top-level section tabs in `SettingsView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    Appearance,
    Providers,
    Workspaces,
    Shortcuts,
    About,
}

impl SettingsSection {
    /// All settings sections in canonical display order.
    pub const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Providers,
        Self::Workspaces,
        Self::Shortcuts,
        Self::About,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Providers => "Providers",
            Self::Workspaces => "Workspaces",
            Self::Shortcuts => "Shortcuts",
            Self::About => "About",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Providers => "providers",
            Self::Workspaces => "workspaces",
            Self::Shortcuts => "shortcuts",
            Self::About => "about",
        }
    }

    /// Bundled 16×16 SVG icon name for the Settings left category rail.
    pub const fn icon_name(self) -> &'static str {
        match self {
            Self::Appearance => "sparkles",
            Self::Providers => "cpu",
            Self::Workspaces => "folder",
            Self::Shortcuts => "terminal",
            Self::About => "book-open",
        }
    }
}

/// Connection status for an AI provider or CLI engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderConnectionStatus {
    Connected,
    NeedsSignIn,
    NotInstalled,
}

impl ProviderConnectionStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::NeedsSignIn => "Needs sign-in",
            Self::NotInstalled => "Not installed",
        }
    }

    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Connected => StatusTone::Done,
            Self::NeedsSignIn => StatusTone::Waiting,
            Self::NotInstalled => StatusTone::Idle,
        }
    }

    pub fn colors(self, theme: &OrbynThemeContext) -> (RgbaColor, RgbaColor, RgbaColor) {
        let s = theme.tokens.colors.semantic;
        let c = theme.tokens.colors;
        match self {
            Self::Connected => (s.green, s.green_bg, s.green_border),
            Self::NeedsSignIn => (s.amber, s.amber_bg, s.amber_border),
            Self::NotInstalled => (c.text.t3, c.surfaces.raise, c.borders.line2),
        }
    }
}

/// Account connection record for an engine or AI provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAccount {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub status: ProviderConnectionStatus,
}

/// Approval policy for agent tool execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ApprovalMode {
    #[default]
    Supervised,
    Auto,
}

impl ApprovalMode {
    pub const ALL: [Self; 2] = [Self::Supervised, Self::Auto];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Supervised => "Supervised",
            Self::Auto => "Auto",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Supervised => "supervised",
            Self::Auto => "auto",
        }
    }
}

/// Isolation and safety guardrail settings for git worktrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreeGuardrails {
    pub isolated_worktrees: bool,
    pub auto_cleanup_days: u16,
    pub approval_mode: ApprovalMode,
}

impl Default for WorktreeGuardrails {
    fn default() -> Self {
        Self {
            isolated_worktrees: true,
            auto_cleanup_days: 7,
            approval_mode: ApprovalMode::Supervised,
        }
    }
}

/// Saved workspace entry managed in Settings and Onboarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWorkspace {
    pub id: String,
    pub name: String,
    pub path: String,
    pub active: bool,
}

/// Declarative keyboard shortcut entry rendered in the Shortcuts section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub key: &'static str,
}

/// Maps a provider identifier (case-insensitive) to its [`ProviderKind`] vector mark.
pub fn provider_kind_from_id(id: &str) -> ProviderKind {
    match id.trim().to_ascii_lowercase().as_str() {
        "claude" => ProviderKind::Claude,
        "codex" => ProviderKind::Codex,
        "gemini" | "gemini-cli" => ProviderKind::Gemini,
        "deepseek" => ProviderKind::DeepSeek,
        "cursor" => ProviderKind::Cursor,
        "opencode" => ProviderKind::OpenCode,
        "ollama" => ProviderKind::Ollama,
        "lmstudio" | "lm-studio" => ProviderKind::LmStudio,
        "openrouter" => ProviderKind::OpenRouter,
        _ => ProviderKind::Custom,
    }
}

/// Returns the canonical keyboard shortcuts displayed in Settings -> Shortcuts.
pub fn default_shortcut_bindings() -> [ShortcutBinding; 6] {
    [
        ShortcutBinding {
            id: "command-palette",
            label: "Command Palette",
            description: "Jump to routes, threads, and actions",
            key: "K",
        },
        ShortcutBinding {
            id: "open-orbyn",
            label: "Open Orbyn",
            description: "Focus main desktop window from tray",
            key: "O",
        },
        ShortcutBinding {
            id: "new-thread",
            label: "New Thread",
            description: "Start a fresh agent thread",
            key: "N",
        },
        ShortcutBinding {
            id: "toggle-terminal",
            label: "Toggle Terminal",
            description: "Show or hide the integrated terminal dock",
            key: "J",
        },
        ShortcutBinding {
            id: "open-settings",
            label: "Open Settings",
            description: "Switch directly to Calm Settings",
            key: ",",
        },
        ShortcutBinding {
            id: "quit-orbyn",
            label: "Quit Orbyn",
            description: "Exit Orbyn Native cleanly",
            key: "Q",
        },
    ]
}

pub(crate) fn workspace_display_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace")
        .to_owned()
}

pub(crate) fn default_saved_workspaces() -> Vec<SavedWorkspace> {
    vec![
        SavedWorkspace {
            id: "ws-repo".into(),
            name: "orbyn-engineering".into(),
            path: "~/Documents/Github/orbyn-engineering".into(),
            active: true,
        },
        SavedWorkspace {
            id: "ws-demo".into(),
            name: "orbyn-demo".into(),
            path: "~/Workspaces/orbyn-demo".into(),
            active: false,
        },
    ]
}

pub(crate) fn default_provider_accounts() -> Vec<ProviderAccount> {
    vec![
        ProviderAccount {
            id: "claude".into(),
            name: "Claude".into(),
            detail: "Anthropic · Opus 4.6".into(),
            status: ProviderConnectionStatus::Connected,
        },
        ProviderAccount {
            id: "codex".into(),
            name: "Codex".into(),
            detail: "OpenAI · GPT-5.2".into(),
            status: ProviderConnectionStatus::Connected,
        },
        ProviderAccount {
            id: "opencode".into(),
            name: "OpenCode".into(),
            detail: "Local CLI".into(),
            status: ProviderConnectionStatus::Connected,
        },
        ProviderAccount {
            id: "cursor".into(),
            name: "Cursor".into(),
            detail: "Agent Bridge".into(),
            status: ProviderConnectionStatus::NeedsSignIn,
        },
        ProviderAccount {
            id: "gemini-cli".into(),
            name: "Gemini CLI".into(),
            detail: "Google AI".into(),
            status: ProviderConnectionStatus::NeedsSignIn,
        },
        ProviderAccount {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            detail: "dsh · ACP (Preview)".into(),
            status: ProviderConnectionStatus::NotInstalled,
        },
    ]
}
