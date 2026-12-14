//! Calm Settings secondary view (Appearance, Provider & Engine Accounts,
//! Worktrees & Guardrails) paired with the 3-step first-run onboarding flow.

use gpui::{
    BorrowAppContext, Context, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::onboarding::render_onboarding_card;
pub use super::onboarding::{OnboardingState, OnboardingStep};
use super::{meta_badge, status_pill};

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

/// Native GPUI Settings & First-Run Onboarding view.
pub struct SettingsView {
    theme: ThemeMode,
    reduce_motion: bool,
    providers: Vec<ProviderAccount>,
    guardrails: WorktreeGuardrails,
    onboarding: OnboardingState,
    show_onboarding: bool,
}

impl SettingsView {
    pub fn new(theme: ThemeMode, reduce_motion: bool) -> Self {
        Self {
            theme,
            reduce_motion,
            providers: default_provider_accounts(),
            guardrails: WorktreeGuardrails::default(),
            onboarding: OnboardingState::new(theme),
            show_onboarding: false,
        }
    }

    pub const fn theme(&self) -> ThemeMode {
        self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
        self.onboarding.set_theme(theme);
    }

    pub const fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    pub fn toggle_reduce_motion(&mut self) -> bool {
        self.reduce_motion = !self.reduce_motion;
        self.reduce_motion
    }

    pub fn set_reduce_motion(&mut self, enabled: bool) {
        self.reduce_motion = enabled;
    }

    pub fn providers(&self) -> &[ProviderAccount] {
        &self.providers
    }

    pub fn set_provider_status(&mut self, id: &str, status: ProviderConnectionStatus) -> bool {
        if let Some(account) = self.providers.iter_mut().find(|p| p.id == id) {
            account.status = status;
            true
        } else {
            false
        }
    }

    pub const fn guardrails(&self) -> &WorktreeGuardrails {
        &self.guardrails
    }

    pub fn toggle_isolated_worktrees(&mut self) -> bool {
        self.guardrails.isolated_worktrees = !self.guardrails.isolated_worktrees;
        self.guardrails.isolated_worktrees
    }

    pub fn set_auto_cleanup_days(&mut self, days: u16) {
        self.guardrails.auto_cleanup_days = days;
    }

    pub fn set_approval_mode(&mut self, mode: ApprovalMode) {
        self.guardrails.approval_mode = mode;
    }

    pub const fn onboarding(&self) -> &OnboardingState {
        &self.onboarding
    }

    pub fn onboarding_mut(&mut self) -> &mut OnboardingState {
        &mut self.onboarding
    }

    pub fn set_show_onboarding(&mut self, show: bool) {
        self.show_onboarding = show;
    }

    pub fn sample() -> Self {
        Self::new(ThemeMode::Dark, false)
    }
}

fn default_provider_accounts() -> Vec<ProviderAccount> {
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
            detail: "API Key".into(),
            status: ProviderConnectionStatus::NotInstalled,
        },
    ]
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;

        if self.show_onboarding && !self.onboarding.is_completed() {
            return div()
                .size_full()
                .p(px(16.0))
                .bg(to_gpui_hsla(c.surfaces.bg))
                .child(render_onboarding_card(self, &theme, cx));
        }

        let mut theme_row = div().flex().items_center().gap(px(6.0));
        for mode in ThemeMode::ALL {
            let active = self.theme == mode;
            theme_row = theme_row.child(
                div()
                    .id(SharedString::from(format!("settings-theme-{}", mode.id())))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(if active {
                        c.button.btn
                    } else {
                        c.surfaces.raise
                    }))
                    .text_color(to_gpui_hsla(if active { c.button.btnt } else { c.text.t2 }))
                    .text_size(px(theme.tokens.typography.meta))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.set_theme(mode);
                        OrbynThemeContext::update_mode(cx, mode);
                        cx.notify();
                    }))
                    .child(mode.label()),
            );
        }

        let mut provider_card = section_card("Provider & Engine Accounts", &theme);
        for provider in &self.providers {
            let (fg, bg, bd) = provider.status.colors(&theme);
            provider_card = provider_card.child(
                div()
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(theme.tokens.typography.meta))
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(provider.name.clone()),
                            )
                            .child(meta_badge(&provider.detail, &theme)),
                    )
                    .child(status_pill(provider.status.label(), fg, bg, bd, &theme)),
            );
        }

        let mut approval_row = div().flex().items_center().gap(px(6.0));
        for mode in ApprovalMode::ALL {
            let active = self.guardrails.approval_mode == mode;
            approval_row = approval_row.child(
                div()
                    .id(SharedString::from(format!(
                        "settings-approval-{}",
                        mode.id()
                    )))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(if active {
                        c.surfaces.sel
                    } else {
                        c.surfaces.raise
                    }))
                    .text_color(to_gpui_hsla(if active { c.text.t1 } else { c.text.t3 }))
                    .text_size(px(theme.tokens.typography.meta))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        view.set_approval_mode(mode);
                        cx.notify();
                    }))
                    .child(mode.label()),
            );
        }

        let appearance_card = section_card("Appearance", &theme)
            .child(setting_row("Theme", &theme, theme_row))
            .child(setting_row(
                "Reduce motion",
                &theme,
                div()
                    .id("settings-reduce-motion-toggle")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .bg(to_gpui_hsla(c.surfaces.raise))
                    .text_size(px(theme.tokens.typography.meta))
                    .text_color(to_gpui_hsla(c.text.t1))
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _event, _window, cx| {
                        let enabled = view.toggle_reduce_motion();
                        cx.update_global::<OrbynThemeContext, _>(|theme, _| {
                            theme.reduce_motion = enabled;
                        });
                        cx.notify();
                    }))
                    .child(if self.reduce_motion { "On" } else { "Off" }),
            ));

        let guardrails_card = section_card("Worktrees & Guardrails", &theme)
            .child(setting_row(
                &format!(
                    "Isolated worktrees · Auto-cleanup {}d",
                    self.guardrails.auto_cleanup_days
                ),
                &theme,
                meta_badge(
                    if self.guardrails.isolated_worktrees {
                        "Enabled"
                    } else {
                        "Disabled"
                    },
                    &theme,
                ),
            ))
            .child(setting_row("Approval mode", &theme, approval_row));

        div()
            .size_full()
            .p(px(16.0))
            .bg(to_gpui_hsla(c.surfaces.bg))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(theme.tokens.typography.heading))
                    .text_color(to_gpui_hsla(c.text.t1))
                    .child("Settings"),
            )
            .child(appearance_card)
            .child(provider_card)
            .child(guardrails_card)
    }
}

fn section_card(title: &str, theme: &OrbynThemeContext) -> gpui::Div {
    let c = theme.tokens.colors;
    div()
        .p(px(14.0))
        .rounded(px(theme.tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t1))
                .child(title.to_owned()),
        )
}

fn setting_row(
    label: &str,
    theme: &OrbynThemeContext,
    control: impl IntoElement,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    div()
        .pt(px(6.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t2))
                .child(label.to_owned()),
        )
        .child(control)
}
