//! Phase 3 Living Collaborating Crew Hub, Team Setup, Auto Session Plan,
//! and Live Bot Session Peek views for Orbyn Native GPUI.

pub mod bot_peek;
pub mod hub;
mod hub_render;
pub mod session_plan;
pub mod team_setup;
mod team_setup_render;

#[cfg(test)]
mod tests;

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};
use orbyn_native_theme::{RgbaColor, ThemeColors};
use orbyn_native_ui::{BotExpression, BotRole, OrbynThemeContext, to_gpui_hsla};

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
    PauseBot(CrewRole),
    ResumeBot(CrewRole),
    SteerBot { role: CrewRole, instruction: String },
    SetCheckpoint,
    ApplyTeamSetup(TeamSetupState),
}

/// Cohesive pure-GPUI workspace composing the 4-role Living Crew Hub, Collaboration Strip,
/// expandable Team Setup drawer, Auto Session Plan, and Live Bot Session Peek.
pub struct LivingCrewWorkspace {
    pub hub: CrewHubState,
    pub team_setup: TeamSetupState,
    pub session_plan: SessionPlanViewState,
    pub bot_peek: BotPeekState,
    pub editing_role: Option<CrewRole>,
    pub thread_id: String,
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
            session_plan: SessionPlanViewState::sample(),
            bot_peek: BotPeekState::default(),
            editing_role: None,
            thread_id: "thread-gpui-phase3".to_owned(),
        }
    }

    /// Dispatches a [`CrewHubAction`] across the composed workspace models.
    pub fn dispatch_action(&mut self, action: CrewHubAction) {
        match action {
            CrewHubAction::NewThread(role) => {
                self.hub.trigger_new_thread(role);
            }
            CrewHubAction::EditBot(role) => {
                self.hub.trigger_edit(role);
                self.editing_role = if self.editing_role == Some(role) {
                    None
                } else {
                    Some(role)
                };
            }
            CrewHubAction::PeekBot(role) => {
                self.hub.trigger_peek(role);
                let card = self.hub.card(role).clone();
                let provider = format!("{} · {}", card.provider_label, card.model_label);
                let elapsed = self.hub.handoff_nodes[role.index()].timer_label.clone();
                self.bot_peek
                    .open_for(role, provider, card.status, elapsed, card.activity_summary);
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
                if self.bot_peek.role == role {
                    self.bot_peek.set_steer_draft(instruction);
                    if let Some(submitted) = self.bot_peek.submit_steer() {
                        self.hub.set_status(role, self.bot_peek.status);
                        self.hub.recent_actions.push(CrewHubAction::SteerBot {
                            role,
                            instruction: submitted,
                        });
                    }
                } else {
                    let trimmed = instruction.trim().to_owned();
                    if !trimmed.is_empty() {
                        if self.hub.card(role).status == CrewBotStatus::Paused {
                            self.hub.set_status(role, CrewBotStatus::Ready);
                        }
                        self.hub.recent_actions.push(CrewHubAction::SteerBot {
                            role,
                            instruction: trimmed,
                        });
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
                self.hub
                    .recent_actions
                    .push(CrewHubAction::ApplyTeamSetup(next_setup));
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = OrbynThemeContext::read(cx).tokens;
        let c = tokens.colors;
        let progress = self.session_plan.progress();
        let revision = self.session_plan.state.revision;

        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(tokens.spacing.md))
            .p(px(tokens.spacing.lg))
            .bg(to_gpui_hsla(c.surfaces.bg))
            .text_color(to_gpui_hsla(c.text.t1))
            .child(render_crew_hub(&self.hub, revision, progress, &tokens, cx));

        if let Some(role) = self.editing_role {
            root = root.child(render_team_setup(&self.team_setup, Some(role), &tokens, cx));
        }

        let mut bottom_split = div()
            .w_full()
            .flex()
            .items_stretch()
            .gap(px(tokens.spacing.md))
            .child(div().flex_1().min_w_0().child(render_session_plan(
                &self.session_plan,
                &tokens,
                cx,
            )));

        if self.bot_peek.open {
            bottom_split = bottom_split.child(div().flex_1().min_w_0().child(render_bot_peek(
                &self.bot_peek,
                &tokens,
                cx,
            )));
        }

        root.child(bottom_split)
    }
}
