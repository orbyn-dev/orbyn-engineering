//! Phase 5A native GPUI secondary views: PRs & Issues, Usage & Budgets,
//! Skills & Memory, Calm Settings & Onboarding, and the 336px Tray Popover.

pub mod onboarding;
pub mod prs_issues;
pub mod prs_issues_model;
pub mod settings;
pub mod settings_model;
pub mod settings_sections;
pub mod settings_workspaces;
pub mod skills_memory;
pub mod tray_popover;
pub mod usage;

#[cfg(test)]
mod tests;

use gpui::{IntoElement, ParentElement, SharedString, Styled, div, px};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

pub use prs_issues::{
    CiStatus, ItemKind, ItemStatus, OpenThreadCallback, PrIssueItem, PrsIssuesFilter, PrsIssuesView,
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
    RAM_BUDGET_MIB, UsageView, budget_status, desktop_budgets_pass, format_tokens, format_usd,
    usage_percent,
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

/// Shared semantic status pill used across secondary views.
pub(crate) fn status_pill(
    label: &str,
    fg: RgbaColor,
    bg: RgbaColor,
    border: RgbaColor,
    theme: &OrbynThemeContext,
) -> impl IntoElement + use<> {
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(theme.tokens.radii.pill))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
        .child(
            div()
                .size(px(6.0))
                .rounded(px(theme.tokens.radii.pill))
                .bg(to_gpui_hsla(fg)),
        )
        .child(
            div()
                .text_size(px(theme.tokens.typography.caption))
                .text_color(to_gpui_hsla(fg))
                .child(label.to_owned()),
        )
}

/// Shared neutral metadata badge used across secondary views.
pub(crate) fn meta_badge(label: &str, theme: &OrbynThemeContext) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    div()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .text_size(px(theme.tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t2))
        .child(label.to_owned())
}

/// Shared single-line styled text node.
pub(crate) fn text_line(text: impl Into<SharedString>, size: f32, color: RgbaColor) -> gpui::Div {
    div()
        .text_size(px(size))
        .text_color(to_gpui_hsla(color))
        .child(text.into())
}

/// Shared 6px horizontal progress meter matching `#ng-tray-popover` and `#ng-secondary-mobile`.
pub(crate) fn progress_meter(
    percent: f32,
    fill_color: RgbaColor,
    theme: &OrbynThemeContext,
) -> impl IntoElement + use<> {
    let clamped = if percent.is_finite() {
        percent.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let c = theme.tokens.colors;
    div()
        .h(px(6.0))
        .w_full()
        .rounded(px(theme.tokens.radii.pill))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(clamped / 100.0))
                .rounded(px(theme.tokens.radii.pill))
                .bg(to_gpui_hsla(fill_color)),
        )
}
