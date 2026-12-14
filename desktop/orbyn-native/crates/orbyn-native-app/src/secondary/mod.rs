//! Phase 5A native GPUI secondary views: PRs & Issues, Usage & Budgets,
//! Skills & Memory, Calm Settings & Onboarding, and the 336px Tray Popover.

pub mod onboarding;
pub mod prs_issues;
mod prs_issues_detail;
pub mod prs_issues_model;
pub mod settings;
mod settings_appearance;
pub mod settings_model;
pub mod settings_sections;
pub mod settings_workspaces;
pub mod skills_memory;
mod skills_memory_model;
pub mod tray_popover;
pub mod usage;

#[cfg(test)]
mod tests;

use gpui::{IntoElement, ParentElement, SharedString, Styled, div, px, svg};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

pub use prs_issues::{
    CiStatus, ItemKind, ItemStatus, OpenThreadCallback, PrDetailTab, PrIssueItem, PrsIssuesFilter,
    PrsIssuesView,
};
pub use settings::{
    AUTO_CLEANUP_OPTIONS, ApprovalMode, OnboardingCompleteCallback, OnboardingState,
    OnboardingStep, ProviderAccount, ProviderChangeCallback, ProviderConnectionStatus,
    ReduceMotionCallback, SavedWorkspace, SettingsSection, SettingsView, ShortcutBinding,
    ThemeChangeCallback, WorktreeGuardrails, default_shortcut_bindings, provider_kind_from_id,
};
pub use skills_memory::{
    MemoryEntry, ScopeTag, SkillEntry, SkillsMemorySelection, SkillsMemoryView,
};
pub use tray_popover::{
    ShortcutPlatform, TRAY_POPOVER_WIDTH_PX, TrayAction, TrayActionCallback, TrayPopoverView,
    TrayThreadItem, TrayThreadStatus,
};
pub use usage::{
    BudgetLevel, COLD_LAUNCH_BUDGET_MS, DesktopBudgetReadout, PlanMeter, ProviderUsageRow,
    RAM_BUDGET_MIB, UsagePeriod, UsageView, budget_status, desktop_budgets_pass, format_tokens,
    format_usd, usage_percent,
};

/// Top-level navigation tabs for native secondary views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SecondaryTab {
    #[default]
    PrsIssues,
    Usage,
    SkillsMemory,
    Settings,
    TrayPopover,
}

impl SecondaryTab {
    /// All secondary tabs in canonical navigation order.
    pub const ALL: [Self; 5] = [
        Self::PrsIssues,
        Self::Usage,
        Self::SkillsMemory,
        Self::Settings,
        Self::TrayPopover,
    ];

    /// Human-readable tab title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PrsIssues => "PRs & Issues",
            Self::Usage => "Usage",
            Self::SkillsMemory => "Skills & Memory",
            Self::Settings => "Settings",
            Self::TrayPopover => "Tray Popover",
        }
    }

    /// Stable identifier for GPUI element IDs and persistence.
    pub const fn id(self) -> &'static str {
        match self {
            Self::PrsIssues => "prs-issues",
            Self::Usage => "usage",
            Self::SkillsMemory => "skills-memory",
            Self::Settings => "settings",
            Self::TrayPopover => "tray-popover",
        }
    }
}

/// Maps a provider ID or display name (case-insensitive) to its embedded SVG mark name.
pub(crate) fn provider_asset_name(id: &str) -> &'static str {
    match id.trim().to_ascii_lowercase().as_str() {
        "claude" => "claude",
        "codex" => "codex",
        "gemini" | "gemini-cli" | "gemini cli" => "gemini",
        "deepseek" => "deepseek",
        "cursor" => "cursor",
        "opencode" => "opencode",
        "ollama" => "ollama",
        "lmstudio" | "lm-studio" | "lm studio" => "lmstudio",
        "openrouter" => "openrouter",
        _ => "custom",
    }
}

/// Renders an embedded 16×16 hairline SVG UI icon from `crate::assets::icon_path`.
pub(crate) fn svg_icon(name: &str, size_px: f32, color: RgbaColor) -> impl IntoElement + use<> {
    svg()
        .path(crate::assets::icon_path(name))
        .size(px(size_px))
        .text_color(to_gpui_hsla(color))
        .flex_shrink_0()
}

/// Renders an embedded 16×16 provider SVG logo from `crate::assets::provider_path`.
pub(crate) fn provider_svg(id: &str, size_px: f32, color: RgbaColor) -> impl IntoElement + use<> {
    svg()
        .path(crate::assets::provider_path(provider_asset_name(id)))
        .size(px(size_px))
        .text_color(to_gpui_hsla(color))
        .flex_shrink_0()
}

/// Shared borderless whisper-soft neutral metadata pill used across secondary views.
pub(crate) fn meta_badge(label: &str, theme: &OrbynThemeContext) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    div()
        .px(px(8.0))
        .py(px(2.0))
        .rounded_full()
        .bg(to_gpui_hsla(c.surfaces.raise))
        .text_size(px(theme.tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t2))
        .whitespace_nowrap()
        .child(label.to_owned())
}

/// Shared single-line styled text node.
pub(crate) fn text_line(text: impl Into<SharedString>, size: f32, color: RgbaColor) -> gpui::Div {
    div()
        .text_size(px(size))
        .text_color(to_gpui_hsla(color))
        .child(text.into())
}
