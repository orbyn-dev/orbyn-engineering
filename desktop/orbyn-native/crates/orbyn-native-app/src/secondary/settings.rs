//! Calm Settings secondary view (Appearance, Providers, Workspaces & Guardrails,
//! Shortcuts) paired with the 3-step first-run onboarding flow.

use std::sync::Arc;

use gpui::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, ProviderKind, to_gpui_hsla};

use super::onboarding::render_onboarding_card;
pub use super::onboarding::{OnboardingState, OnboardingStep};
pub use super::settings_model::{
    AUTO_CLEANUP_OPTIONS, ApprovalMode, OnboardingCompleteCallback, ProviderAccount,
    ProviderChangeCallback, ProviderConnectionStatus, ReduceMotionCallback, SavedWorkspace,
    SettingsSection, ShortcutBinding, ThemeChangeCallback, WorktreeGuardrails,
    default_shortcut_bindings, provider_kind_from_id,
};
use super::settings_model::{
    default_provider_accounts, default_saved_workspaces, workspace_display_name,
};
use super::settings_sections::render_settings_page;
use super::tray_popover::ShortcutPlatform;

/// Native GPUI Settings & First-Run Onboarding view.
pub struct SettingsView {
    theme: ThemeMode,
    reduce_motion: bool,
    active_section: SettingsSection,
    providers: Vec<ProviderAccount>,
    default_provider_id: Option<String>,
    guardrails: WorktreeGuardrails,
    auto_cleanup_enabled: bool,
    saved_workspaces: Vec<SavedWorkspace>,
    next_workspace_seq: u64,
    workspace_input: String,
    workspace_input_focus: Option<FocusHandle>,
    shortcut_platform: ShortcutPlatform,
    tested_shortcut_id: Option<&'static str>,
    onboarding: OnboardingState,
    show_onboarding: bool,
    on_theme_change: Option<ThemeChangeCallback>,
    on_reduce_motion_change: Option<ReduceMotionCallback>,
    on_onboarding_complete: Option<OnboardingCompleteCallback>,
    on_provider_change: Option<ProviderChangeCallback>,
}

impl SettingsView {
    pub fn new(theme: ThemeMode, reduce_motion: bool) -> Self {
        Self {
            theme,
            reduce_motion,
            active_section: SettingsSection::Appearance,
            providers: default_provider_accounts(),
            default_provider_id: Some("claude".into()),
            guardrails: WorktreeGuardrails::default(),
            auto_cleanup_enabled: true,
            saved_workspaces: default_saved_workspaces(),
            next_workspace_seq: 1,
            workspace_input: String::new(),
            workspace_input_focus: None,
            shortcut_platform: ShortcutPlatform::current(),
            tested_shortcut_id: None,
            onboarding: OnboardingState::new(theme),
            show_onboarding: false,
            on_theme_change: None,
            on_reduce_motion_change: None,
            on_onboarding_complete: None,
            on_provider_change: None,
        }
    }

    pub fn with_on_theme_change(
        mut self,
        callback: impl Fn(ThemeMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_theme_change = Some(Arc::new(callback));
        self
    }

    pub fn with_on_reduce_motion_change(
        mut self,
        callback: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reduce_motion_change = Some(Arc::new(callback));
        self
    }

    pub fn with_on_onboarding_complete(
        mut self,
        callback: impl Fn(&OnboardingState, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_onboarding_complete = Some(Arc::new(callback));
        self
    }

    pub fn with_on_provider_change(
        mut self,
        callback: impl Fn(&ProviderAccount, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_provider_change = Some(Arc::new(callback));
        self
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

    pub const fn active_section(&self) -> SettingsSection {
        self.active_section
    }

    pub fn set_active_section(&mut self, section: SettingsSection) {
        self.active_section = section;
    }

    pub fn providers(&self) -> &[ProviderAccount] {
        &self.providers
    }

    pub fn default_provider_id(&self) -> Option<&str> {
        self.default_provider_id.as_deref()
    }

    pub fn set_default_provider(&mut self, id: &str) -> bool {
        if let Some(account) = self.providers.iter().find(|p| p.id == id) {
            self.default_provider_id = Some(account.id.clone());
            true
        } else {
            false
        }
    }

    pub fn set_provider_status(&mut self, id: &str, status: ProviderConnectionStatus) -> bool {
        if let Some(account) = self.providers.iter_mut().find(|p| p.id == id) {
            account.status = status;
            true
        } else {
            false
        }
    }

    pub fn cycle_provider_status(&mut self, id: &str) -> Option<ProviderConnectionStatus> {
        let account = self.providers.iter_mut().find(|p| p.id == id)?;
        account.status = match account.status {
            ProviderConnectionStatus::NotInstalled => ProviderConnectionStatus::NeedsSignIn,
            ProviderConnectionStatus::NeedsSignIn => ProviderConnectionStatus::Connected,
            ProviderConnectionStatus::Connected => ProviderConnectionStatus::NeedsSignIn,
        };
        Some(account.status)
    }

    /// Selects and connects a provider during Onboarding Step 2 (upserting catalog providers like Ollama).
    pub fn select_onboarding_provider(&mut self, id: &str) -> Option<String> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return None;
        }
        let target_kind = provider_kind_from_id(trimmed);
        let canonical_id = if let Some(account) = self.providers.iter_mut().find(|p| {
            p.id == trimmed
                || (target_kind != ProviderKind::Custom
                    && provider_kind_from_id(&p.id) == target_kind)
        }) {
            account.status = ProviderConnectionStatus::Connected;
            account.id.clone()
        } else {
            let new_id = target_kind.id().to_owned();
            let detail = match target_kind {
                ProviderKind::Ollama => "Local models",
                _ => "Configured",
            };
            self.providers.push(ProviderAccount {
                id: new_id.clone(),
                name: target_kind.label().to_owned(),
                detail: detail.into(),
                status: ProviderConnectionStatus::Connected,
            });
            new_id
        };
        self.default_provider_id = Some(canonical_id.clone());
        self.onboarding
            .set_connected_provider(Some(canonical_id.clone()));
        Some(canonical_id)
    }

    pub const fn guardrails(&self) -> &WorktreeGuardrails {
        &self.guardrails
    }

    pub fn toggle_isolated_worktrees(&mut self) -> bool {
        self.guardrails.isolated_worktrees = !self.guardrails.isolated_worktrees;
        self.guardrails.isolated_worktrees
    }

    pub const fn auto_cleanup_enabled(&self) -> bool {
        self.auto_cleanup_enabled
    }

    pub fn toggle_auto_cleanup(&mut self) -> bool {
        self.auto_cleanup_enabled = !self.auto_cleanup_enabled;
        self.auto_cleanup_enabled
    }

    pub fn set_auto_cleanup_days(&mut self, days: u16) {
        self.guardrails.auto_cleanup_days = days;
    }

    pub fn set_approval_mode(&mut self, mode: ApprovalMode) {
        self.guardrails.approval_mode = mode;
    }

    pub fn saved_workspaces(&self) -> &[SavedWorkspace] {
        &self.saved_workspaces
    }

    pub fn active_workspace(&self) -> Option<&SavedWorkspace> {
        self.saved_workspaces.iter().find(|w| w.active)
    }

    pub fn activate_workspace(&mut self, id_or_path: &str) -> bool {
        if !self
            .saved_workspaces
            .iter()
            .any(|w| w.id == id_or_path || w.path == id_or_path)
        {
            return false;
        }
        for ws in &mut self.saved_workspaces {
            ws.active = ws.id == id_or_path || ws.path == id_or_path;
        }
        true
    }

    pub fn add_workspace(&mut self, path: impl Into<String>) -> bool {
        let raw = path.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.saved_workspaces.iter().any(|w| w.path == trimmed) {
            return self.activate_workspace(trimmed);
        }
        for ws in &mut self.saved_workspaces {
            ws.active = false;
        }
        let name = workspace_display_name(trimmed);
        let id = loop {
            let seq = self.next_workspace_seq;
            self.next_workspace_seq += 1;
            let candidate = format!("ws-custom-{seq}");
            if !self.saved_workspaces.iter().any(|w| w.id == candidate) {
                break candidate;
            }
        };
        self.saved_workspaces.push(SavedWorkspace {
            id,
            name,
            path: trimmed.to_owned(),
            active: true,
        });
        true
    }

    pub fn remove_workspace(&mut self, id: &str) -> bool {
        let Some(pos) = self.saved_workspaces.iter().position(|w| w.id == id) else {
            return false;
        };
        let was_active = self.saved_workspaces[pos].active;
        self.saved_workspaces.remove(pos);
        if was_active && let Some(first) = self.saved_workspaces.first_mut() {
            first.active = true;
        }
        true
    }

    pub fn workspace_input(&self) -> &str {
        &self.workspace_input
    }

    pub fn set_workspace_input(&mut self, value: impl Into<String>) {
        self.workspace_input = value.into();
    }

    pub fn select_onboarding_workspace(&mut self, path: impl Into<String>) -> bool {
        let raw = path.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.onboarding.set_project_path(Some(trimmed.to_owned()));
        self.add_workspace(trimmed)
    }

    pub(crate) fn handle_workspace_input_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        has_modifiers: bool,
        for_onboarding: bool,
    ) -> bool {
        match key {
            "backspace" => self.workspace_input.pop().is_some(),
            "escape" if !self.workspace_input.is_empty() => {
                self.workspace_input.clear();
                true
            }
            "enter" => {
                let typed = self.workspace_input.trim().to_owned();
                if typed.is_empty() {
                    return false;
                }
                let ok = if for_onboarding {
                    self.select_onboarding_workspace(typed)
                } else {
                    self.add_workspace(typed)
                };
                if ok {
                    self.workspace_input.clear();
                }
                ok
            }
            _ if !has_modifiers => {
                if let Some(ch) = key_char
                    && !ch.is_empty()
                    && !ch.chars().any(char::is_control)
                {
                    self.workspace_input.push_str(ch);
                    true
                } else if key == "space" {
                    self.workspace_input.push(' ');
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub const fn shortcut_platform(&self) -> ShortcutPlatform {
        self.shortcut_platform
    }

    pub fn set_shortcut_platform(&mut self, platform: ShortcutPlatform) {
        self.shortcut_platform = platform;
    }

    pub fn tested_shortcut(&self) -> Option<&str> {
        self.tested_shortcut_id
    }

    pub fn test_shortcut(&mut self, id: &str) -> bool {
        if let Some(binding) = default_shortcut_bindings().into_iter().find(|b| b.id == id) {
            self.tested_shortcut_id = Some(binding.id);
            true
        } else {
            false
        }
    }

    pub const fn onboarding(&self) -> &OnboardingState {
        &self.onboarding
    }

    pub fn onboarding_mut(&mut self) -> &mut OnboardingState {
        &mut self.onboarding
    }

    pub fn set_show_onboarding(&mut self, show: bool) {
        if show && self.onboarding.is_completed() {
            let mut fresh = OnboardingState::new(self.theme);
            fresh.set_connected_provider(self.default_provider_id.clone());
            fresh.set_project_path(self.active_workspace().map(|w| w.path.clone()));
            self.onboarding = fresh;
        }
        self.show_onboarding = show;
    }

    pub const fn show_onboarding(&self) -> bool {
        self.show_onboarding
    }

    pub fn skip_onboarding(&mut self) {
        self.onboarding.skip();
        self.show_onboarding = false;
    }

    pub fn complete_onboarding(&mut self) -> bool {
        if self.onboarding.advance() && self.onboarding.is_completed() {
            if let Some(path) = self.onboarding.project_path().map(str::to_owned) {
                self.add_workspace(path);
            }
            self.show_onboarding = false;
            true
        } else {
            false
        }
    }

    pub(crate) fn notify_theme_change(&self, mode: ThemeMode, window: &mut Window, cx: &mut App) {
        if let Some(cb) = &self.on_theme_change {
            cb(mode, window, cx);
        }
    }

    pub(crate) fn notify_reduce_motion_change(
        &self,
        enabled: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(cb) = &self.on_reduce_motion_change {
            cb(enabled, window, cx);
        }
    }

    pub(crate) fn notify_onboarding_complete(&self, window: &mut Window, cx: &mut App) {
        if let Some(cb) = &self.on_onboarding_complete {
            cb(&self.onboarding, window, cx);
        }
    }

    pub(crate) fn notify_provider_change(&self, id: &str, window: &mut Window, cx: &mut App) {
        if let Some(cb) = &self.on_provider_change
            && let Some(account) = self.providers.iter().find(|p| p.id == id)
        {
            cb(account, window, cx);
        }
    }

    pub fn sample() -> Self {
        Self::new(ThemeMode::Dark, false)
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let focus = self
            .workspace_input_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();

        if self.show_onboarding && !self.onboarding.is_completed() {
            return div()
                .id("onboarding-scroll-root")
                .size_full()
                .overflow_y_scroll()
                .bg(to_gpui_hsla(c.surfaces.main))
                .child(render_onboarding_card(self, &focus, &theme, cx));
        }

        render_settings_page(self, &focus, &theme, cx)
    }
}
