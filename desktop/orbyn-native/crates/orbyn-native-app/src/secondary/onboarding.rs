//! Calm 3-step first-run onboarding state machine and GPUI renderer.

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::meta_badge;
use super::settings::SettingsView;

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
}

impl OnboardingState {
    pub fn new(initial_theme: ThemeMode) -> Self {
        Self {
            step: OnboardingStep::WelcomeAppearance,
            selected_theme: initial_theme,
            connected_provider: None,
            project_path: None,
            completed: false,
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
            true
        } else {
            false
        }
    }
}

/// Renders the calm 3-step onboarding card inside `SettingsView`.
pub(crate) fn render_onboarding_card(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let onboarding = view.onboarding();
    let step = onboarding.step();

    let body = match step {
        OnboardingStep::WelcomeAppearance => {
            let mut btns = div().flex().items_center().gap(px(8.0));
            for mode in ThemeMode::ALL {
                let active = view.theme() == mode;
                btns = btns.child(
                    div()
                        .id(SharedString::from(format!("onboard-theme-{}", mode.id())))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(theme.tokens.radii.md))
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
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.body))
                        .text_color(to_gpui_hsla(c.text.t2))
                        .child("Choose your calm workspace appearance."),
                )
                .child(btns)
        }
        OnboardingStep::ConnectProvider => div()
            .text_size(px(theme.tokens.typography.body))
            .text_color(to_gpui_hsla(c.text.t2))
            .child(format!(
                "Connected provider: {}",
                onboarding.connected_provider().unwrap_or("None selected")
            )),
        OnboardingStep::PickProject => div()
            .text_size(px(theme.tokens.typography.body))
            .text_color(to_gpui_hsla(c.text.t2))
            .child(format!(
                "Workspace folder: {}",
                onboarding.project_path().unwrap_or("Not chosen yet")
            )),
    };

    div()
        .p(px(18.0))
        .rounded(px(theme.tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.title))
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child(step.title()),
                )
                .child(meta_badge(&format!("Step {} of 3", step.number()), theme)),
        )
        .child(body)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("onboarding-back-btn")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(theme.tokens.radii.md))
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .text_size(px(theme.tokens.typography.meta))
                        .text_color(to_gpui_hsla(c.text.t2))
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _event, _window, cx| {
                            view.onboarding_mut().back();
                            cx.notify();
                        }))
                        .child("Back"),
                )
                .child(
                    div()
                        .id("onboarding-next-btn")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(theme.tokens.radii.md))
                        .bg(to_gpui_hsla(c.button.btn))
                        .text_size(px(theme.tokens.typography.meta))
                        .text_color(to_gpui_hsla(c.button.btnt))
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _event, _window, cx| {
                            if view.onboarding_mut().advance() && view.onboarding().is_completed() {
                                view.set_show_onboarding(false);
                            }
                            cx.notify();
                        }))
                        .child(if step == OnboardingStep::PickProject {
                            "Start Orbyn"
                        } else {
                            "Continue"
                        }),
                ),
        )
}
