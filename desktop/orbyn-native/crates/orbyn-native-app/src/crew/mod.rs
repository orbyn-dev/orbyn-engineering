//! Phase 3 Living Collaborating Crew Hub, Team Setup, Auto Session Plan,
//! and Live Bot Session Peek views for Orbyn Native GPUI.

pub mod bot_peek;
mod bot_peek_render;
pub mod hub;
mod hub_render;
pub mod session_plan;
pub mod team_setup;
mod team_setup_render;
mod team_setup_sections;
mod text_input;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors};
use orbyn_native_ui::{
    BotExpression, BotRole, OrbynThemeContext, StatusTone, TextInputEvent, TextInputState,
    to_gpui_hsla,
};

pub use bot_peek::{BotPeekState, ToolTraceEntry, ToolTraceStatus, render_bot_peek};
pub use hub::{CrewCardModel, CrewHubState, HandoffNode, render_crew_hub};
pub use session_plan::{PlanProgress, SessionPlanViewState, render_session_plan, step_owner_role};
pub use team_setup::{
    BotSetupConfig, EffortLevel, MAX_PARALLEL_BOTS, MIN_PARALLEL_BOTS, ProviderCatalog,
    ProviderKind, ProviderModelOption, TeamSetupError, TeamSetupState, render_team_setup,
};

/// Canonical four-role Orbyn Crew roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewRole {
    Chief,
    Builder,
    Reviewer,
    Researcher,
}

impl CrewRole {
    /// All canonical Crew roles in display order.
    pub const ALL: [Self; 4] = [Self::Chief, Self::Builder, Self::Reviewer, Self::Researcher];

    /// Stable machine identifier matching `SessionPlanStep::owner_bot` and contract payloads.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Chief => "chief",
            Self::Builder => "builder",
            Self::Reviewer => "reviewer",
            Self::Researcher => "researcher",
        }
    }

    /// Zero-based index into fixed 4-role arrays.
    pub const fn index(self) -> usize {
        match self {
            Self::Chief => 0,
            Self::Builder => 1,
            Self::Reviewer => 2,
            Self::Researcher => 3,
        }
    }

    /// Full human-readable display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chief => "Chief of Staff",
            Self::Builder => "Builder",
            Self::Reviewer => "Reviewer",
            Self::Researcher => "Researcher",
        }
    }

    /// Compact role name for strips, badges, and pills.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Chief => "Chief",
            Self::Builder => "Builder",
            Self::Reviewer => "Reviewer",
            Self::Researcher => "Researcher",
        }
    }

    /// Role subtitle shown beneath the bot name on Crew cards.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Chief => "Coordinator · Auto-plan",
            Self::Builder => "Implementation · Worktree",
            Self::Reviewer => "Verification · Diffs",
            Self::Researcher => "Context · Docs & Web",
        }
    }

    /// Semantic role accent color from `orbyn-native-theme`.
    pub const fn color(self, colors: &ThemeColors) -> RgbaColor {
        match self {
            Self::Chief => colors.roles.chief,
            Self::Builder => colors.roles.builder,
            Self::Reviewer => colors.roles.reviewer,
            Self::Researcher => colors.roles.researcher,
        }
    }

    /// Maps this [`CrewRole`] to the canonical [`BotRole`] for [`orbyn_native_ui::BotFace`].
    pub const fn bot_role(self) -> BotRole {
        match self {
            Self::Chief => BotRole::Chief,
            Self::Builder => BotRole::Builder,
            Self::Reviewer => BotRole::Reviewer,
            Self::Researcher => BotRole::Researcher,
        }
    }

    /// Maps a contract bot identifier (case-insensitive) to a canonical [`CrewRole`].
    pub fn from_bot_id(id: &str) -> Option<Self> {
        let normalized = id.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "chief" | "chief_of_staff" | "chief-of-staff" | "coordinator" => Some(Self::Chief),
            "builder" | "build" | "coder" => Some(Self::Builder),
            "reviewer" | "review" | "auditor" => Some(Self::Reviewer),
            "researcher" | "research" | "docs" => Some(Self::Researcher),
            _ => None,
        }
    }
}

/// Live operational state of a Crew bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewBotStatus {
    Ready,
    Thinking,
    Coding,
    Reviewing,
    Waiting,
    Done,
    Failed,
    Paused,
}

impl CrewBotStatus {
    /// Human-readable status pill label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Thinking => "Thinking",
            Self::Coding => "Coding",
            Self::Reviewing => "Reviewing",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Paused => "Paused",
        }
    }

    /// Maps this operational status to an expressive [`BotExpression`] for [`orbyn_native_ui::BotFace`].
    pub const fn bot_expression(self) -> BotExpression {
        match self {
            Self::Ready => BotExpression::Idle,
            Self::Thinking => BotExpression::Thinking,
            Self::Coding => BotExpression::Coding,
            Self::Reviewing => BotExpression::Reviewing,
            Self::Waiting | Self::Paused => BotExpression::Waiting,
            Self::Done => BotExpression::Done,
            Self::Failed => BotExpression::Failed,
        }
    }

    /// Maps this operational status to a borderless [`StatusTone`] for [`orbyn_native_ui::StatusPill`].
    pub const fn status_tone(self) -> StatusTone {
        match self {
            Self::Ready | Self::Done | Self::Reviewing => StatusTone::Done,
            Self::Coding => StatusTone::Working,
            Self::Thinking => StatusTone::Preview,
            Self::Waiting | Self::Paused => StatusTone::Waiting,
            Self::Failed => StatusTone::Failed,
        }
    }

    /// Semantic `(foreground, background, border)` colors for status badges.
    pub const fn badge_colors(self, colors: &ThemeColors) -> (RgbaColor, RgbaColor, RgbaColor) {
        match self {
            Self::Ready | Self::Done | Self::Reviewing => (
                colors.semantic.green,
                colors.semantic.green_bg,
                colors.semantic.green_border,
            ),
            Self::Coding => (
                colors.semantic.accent,
                colors.semantic.accent_bg,
                colors.semantic.accent_border,
            ),
            Self::Thinking => (
                colors.semantic.purple,
                colors.semantic.purple_bg,
                colors.borders.line2,
            ),
            Self::Waiting | Self::Paused => (
                colors.semantic.amber,
                colors.semantic.amber_bg,
                colors.semantic.amber_border,
            ),
            Self::Failed => (
                colors.semantic.red,
                colors.semantic.red_bg,
                colors.semantic.red_border,
            ),
        }
    }
}

/// User actions emitted by the Living Crew Hub, Team Setup, Session Plan, and Bot Peek surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrewHubAction {
    NewThread(CrewRole),
    EditBot(CrewRole),
    PeekBot(CrewRole),
    ClosePeek,
    PauseBot(CrewRole),
    ResumeBot(CrewRole),
    SteerBot { role: CrewRole, instruction: String },
    SetCheckpoint,
    ApplyTeamSetup(TeamSetupState),
    CancelTeamSetup,
}

type RoleCallback = Arc<dyn Fn(CrewRole) + Send + Sync>;
type TeamSetupCallback = Arc<dyn Fn(&TeamSetupState) + Send + Sync>;
type SteerCallback = Arc<dyn Fn(CrewRole, &str) + Send + Sync>;

/// Cohesive pure-GPUI workspace composing the 4-role Living Crew Hub, Collaboration Strip,
/// expandable Team Setup drawer, Auto Session Plan, and Live Bot Session Peek.
pub struct LivingCrewWorkspace {
    pub hub: CrewHubState,
    pub team_setup: TeamSetupState,
    pub team_setup_snapshot: Option<TeamSetupState>,
    pub session_plan: SessionPlanViewState,
    pub bot_peek: BotPeekState,
    pub editing_role: Option<CrewRole>,
    pub thread_id: String,
    pub custom_model_draft: String,
    pub check_draft: String,
    scroll_handle: ScrollHandle,
    steer_input: Option<Entity<TextInputState>>,
    steer_input_role: Option<CrewRole>,
    _steer_subscription: Option<Subscription>,
    custom_model_focus: Option<FocusHandle>,
    check_focus: Option<FocusHandle>,
    on_new_thread: Option<RoleCallback>,
    on_apply_team_setup: Option<TeamSetupCallback>,
    on_peek_bot: Option<RoleCallback>,
    on_steer_bot: Option<SteerCallback>,
}

impl Default for LivingCrewWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl LivingCrewWorkspace {
    /// Creates a [`LivingCrewWorkspace`] populated with canonical Phase 3 Crew state.
    pub fn new() -> Self {
        let team_setup = TeamSetupState::new();
        let mut hub = CrewHubState::new();
        hub.sync_from_team_setup(&team_setup);
        hub.selected_peek_role = Some(CrewRole::Builder);

        Self {
            hub,
            team_setup,
            team_setup_snapshot: None,
            session_plan: SessionPlanViewState::sample(),
            bot_peek: BotPeekState::default(),
            editing_role: None,
            thread_id: "thread-gpui-phase3".to_owned(),
            custom_model_draft: String::new(),
            check_draft: String::new(),
            scroll_handle: ScrollHandle::new(),
            steer_input: None,
            steer_input_role: None,
            _steer_subscription: None,
            custom_model_focus: None,
            check_focus: None,
            on_new_thread: None,
            on_apply_team_setup: None,
            on_peek_bot: None,
            on_steer_bot: None,
        }
    }

    /// Registers an optional callback invoked when `New thread` is triggered for a role.
    pub fn with_on_new_thread(
        mut self,
        callback: impl Fn(CrewRole) + Send + Sync + 'static,
    ) -> Self {
        self.on_new_thread = Some(Arc::new(callback));
        self
    }

    /// Registers an optional callback invoked when Team Setup changes are applied.
    pub fn with_on_apply_team_setup(
        mut self,
        callback: impl Fn(&TeamSetupState) + Send + Sync + 'static,
    ) -> Self {
        self.on_apply_team_setup = Some(Arc::new(callback));
        self
    }

    /// Registers an optional callback invoked when a bot session is peeked.
    pub fn with_on_peek_bot(mut self, callback: impl Fn(CrewRole) + Send + Sync + 'static) -> Self {
        self.on_peek_bot = Some(Arc::new(callback));
        self
    }

    /// Registers an optional callback invoked when a non-empty steer instruction is submitted.
    pub fn with_on_steer_bot(
        mut self,
        callback: impl Fn(CrewRole, &str) + Send + Sync + 'static,
    ) -> Self {
        self.on_steer_bot = Some(Arc::new(callback));
        self
    }

    pub(crate) fn ensure_steer_input(&mut self, cx: &mut Context<Self>) -> Entity<TextInputState> {
        let role = self.bot_peek.role;
        let placeholder = format!(
            "Steer {} directly without leaving Chief thread...",
            role.short_label()
        );
        if let Some(input) = &self.steer_input {
            let input = input.clone();
            if self.steer_input_role != Some(role) {
                let clear_existing = self.bot_peek.steer_draft.is_empty();
                input.update(cx, |state, cx| {
                    state.set_placeholder(placeholder, cx);
                    if clear_existing {
                        state.clear(cx);
                    }
                });
                self.steer_input_role = Some(role);
            }
            return input;
        }

        let input = cx.new(|cx| TextInputState::single_line(cx, placeholder));
        let sub = cx.subscribe(
            &input,
            |this, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Change(text) => {
                    this.bot_peek.set_steer_draft(text.clone());
                    cx.notify();
                }
                TextInputEvent::Submit(text) => {
                    let role = this.bot_peek.role;
                    if !text.trim().is_empty() {
                        this.dispatch_action(CrewHubAction::SteerBot {
                            role,
                            instruction: text.clone(),
                        });
                        input.update(cx, |state, cx| state.clear(cx));
                        cx.notify();
                    }
                }
            },
        );
        self.steer_input = Some(input.clone());
        self.steer_input_role = Some(role);
        self._steer_subscription = Some(sub);
        input
    }

    pub(crate) fn ensure_custom_model_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.custom_model_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    pub(crate) fn ensure_check_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.check_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Restores the pre-edit [`TeamSetupState`] snapshot (if any) and closes the Team Setup drawer.
    pub fn cancel_team_setup(&mut self) {
        if let Some(snapshot) = self.team_setup_snapshot.take() {
            self.team_setup = snapshot;
            self.hub.sync_from_team_setup(&self.team_setup);
            self.sync_peek_provider_label();
        }
        self.editing_role = None;
        self.custom_model_draft.clear();
        self.check_draft.clear();
    }

    /// Dispatches a [`CrewHubAction`] across the composed workspace models.
    pub fn dispatch_action(&mut self, action: CrewHubAction) {
        match action {
            CrewHubAction::NewThread(role) => {
                self.hub.trigger_new_thread(role);
                if let Some(cb) = self.on_new_thread.as_ref().map(Arc::clone) {
                    cb(role);
                }
            }
            CrewHubAction::EditBot(role) => {
                self.hub.trigger_edit(role);
                if self.editing_role == Some(role) {
                    self.cancel_team_setup();
                } else {
                    if self.editing_role.is_none() {
                        self.team_setup_snapshot = Some(self.team_setup.clone());
                    }
                    self.editing_role = Some(role);
                }
            }
            CrewHubAction::PeekBot(role) => {
                self.hub.trigger_peek(role);
                let card = self.hub.card(role).clone();
                let provider = format!("{} · {}", card.provider_label, card.model_label);
                let elapsed = self.hub.handoff_nodes[role.index()].timer_label.clone();
                self.bot_peek
                    .open_for(role, provider, card.status, elapsed, card.activity_summary);
                if let Some(cb) = self.on_peek_bot.as_ref().map(Arc::clone) {
                    cb(role);
                }
            }
            CrewHubAction::ClosePeek => {
                self.bot_peek.close();
                self.hub.selected_peek_role = None;
                self.hub.recent_actions.push(CrewHubAction::ClosePeek);
            }
            CrewHubAction::PauseBot(role) => {
                self.hub.set_status(role, CrewBotStatus::Paused);
                self.hub.recent_actions.push(CrewHubAction::PauseBot(role));
                if self.bot_peek.role == role {
                    self.bot_peek.pause();
                }
            }
            CrewHubAction::ResumeBot(role) => {
                if self.bot_peek.role == role {
                    self.bot_peek.resume();
                    self.hub.set_status(role, self.bot_peek.status);
                } else {
                    self.hub.set_status(role, CrewBotStatus::Ready);
                }
                self.hub.recent_actions.push(CrewHubAction::ResumeBot(role));
            }
            CrewHubAction::SteerBot { role, instruction } => {
                let submitted = if self.bot_peek.role == role {
                    self.bot_peek.set_steer_draft(instruction);
                    self.bot_peek.submit_steer().inspect(|_| {
                        self.hub.set_status(role, self.bot_peek.status);
                    })
                } else {
                    let trimmed = instruction.trim().to_owned();
                    if trimmed.is_empty() {
                        None
                    } else {
                        if self.hub.card(role).status == CrewBotStatus::Paused {
                            self.hub.set_status(role, CrewBotStatus::Ready);
                        }
                        Some(trimmed)
                    }
                };
                if let Some(text) = submitted {
                    self.hub.recent_actions.push(CrewHubAction::SteerBot {
                        role,
                        instruction: text.clone(),
                    });
                    if let Some(cb) = self.on_steer_bot.as_ref().map(Arc::clone) {
                        cb(role, &text);
                    }
                }
            }
            CrewHubAction::SetCheckpoint => {
                self.session_plan.set_checkpoint("just now");
                self.hub.recent_actions.push(CrewHubAction::SetCheckpoint);
            }
            CrewHubAction::ApplyTeamSetup(next_setup) => {
                self.team_setup = next_setup.clone();
                self.hub.sync_from_team_setup(&self.team_setup);
                self.sync_peek_provider_label();
                self.editing_role = None;
                self.team_setup_snapshot = None;
                self.custom_model_draft.clear();
                self.check_draft.clear();
                self.hub
                    .recent_actions
                    .push(CrewHubAction::ApplyTeamSetup(next_setup));
                if let Some(cb) = self.on_apply_team_setup.as_ref().map(Arc::clone) {
                    cb(&self.team_setup);
                }
            }
            CrewHubAction::CancelTeamSetup => {
                self.cancel_team_setup();
                self.hub.recent_actions.push(CrewHubAction::CancelTeamSetup);
            }
        }
    }

    /// Refreshes `bot_peek.provider_label` from the currently synced Crew Hub card.
    pub fn sync_peek_provider_label(&mut self) {
        let card = self.hub.card(self.bot_peek.role);
        self.bot_peek.provider_label = format!("{} · {}", card.provider_label, card.model_label);
    }
}

impl Render for LivingCrewWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = OrbynThemeContext::read(cx).tokens;
        let c = tokens.colors;
        let progress = self.session_plan.progress();
        let revision = self.session_plan.state.revision;

        let steer_input = self.ensure_steer_input(cx);
        let custom_model_focus = self.ensure_custom_model_focus(cx);
        let check_focus = self.ensure_check_focus(cx);
        let custom_model_focused = custom_model_focus.is_focused(window);
        let check_focused = check_focus.is_focused(window);

        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing.lg))
            .px(px(tokens.spacing.lg))
            .pt(px(tokens.spacing.lg))
            .pb(px(32.0))
            .child(hub_render::render_crew_hub_with_state(
                &self.hub,
                self.editing_role,
                self.bot_peek.open,
                revision,
                progress,
                &tokens,
                cx,
            ));

        if let Some(role) = self.editing_role {
            content = content.child(team_setup_render::render_team_setup_panel(
                &self.team_setup,
                Some(role),
                &self.custom_model_draft,
                &self.check_draft,
                Some(&custom_model_focus),
                custom_model_focused,
                Some(&check_focus),
                check_focused,
                &tokens,
                cx,
            ));
        }

        let mut bottom_split = div()
            .w_full()
            .flex()
            .items_stretch()
            .gap(px(tokens.spacing.lg))
            .child(div().flex_1().min_w_0().child(render_session_plan(
                &self.session_plan,
                &tokens,
                cx,
            )));

        if self.bot_peek.open {
            bottom_split = bottom_split.child(div().flex_1().min_w_0().child(
                bot_peek_render::render_bot_peek_panel(
                    &self.bot_peek,
                    Some(steer_input),
                    &tokens,
                    cx,
                ),
            ));
        }

        div()
            .id("crew-workspace-scroll")
            .flex_1()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .bg(to_gpui_hsla(c.surfaces.bg))
            .text_color(to_gpui_hsla(c.text.t1))
            .child(content.child(bottom_split))
    }
}
