//! 4-role Living Crew Hub state and Collaboration Strip models.

use crate::crew::team_setup::TeamSetupState;
use crate::crew::{CrewBotStatus, CrewHubAction, CrewRole};

pub use crate::crew::hub_render::render_crew_hub;

/// View model for one of the four canonical Crew cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewCardModel {
    pub role: CrewRole,
    pub provider_label: String,
    pub model_label: String,
    pub description: String,
    pub activity_summary: String,
    pub status: CrewBotStatus,
    pub worktree_enabled: bool,
    pub active_threads: usize,
    pub tools_summary: String,
    pub details_expanded: bool,
}

/// One node in the Living Team Collaboration Strip (`Chief -> Builder -> Reviewer + Researcher`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffNode {
    pub role: CrewRole,
    pub timer_label: String,
    pub activity_label: String,
    pub handoff_edge_label: Option<&'static str>,
}

/// State for the Living Crew Hub cards and collaboration handoff strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewHubState {
    pub cards: [CrewCardModel; 4],
    pub handoff_nodes: [HandoffNode; 4],
    pub selected_peek_role: Option<CrewRole>,
    pub recent_actions: Vec<CrewHubAction>,
}

impl Default for CrewHubState {
    fn default() -> Self {
        Self::new()
    }
}

impl CrewHubState {
    /// Initializes all 4 canonical Crew cards and the collaboration handoff rail.
    pub fn new() -> Self {
        Self {
            cards: [
                CrewCardModel {
                    role: CrewRole::Chief,
                    provider_label: "Claude".to_owned(),
                    model_label: "Opus 4.6".to_owned(),
                    description: "Orchestrates Crew tasks, syncs SessionPlan Rev 3, and routes waiting approvals.".to_owned(),
                    activity_summary: "2 active threads".to_owned(),
                    status: CrewBotStatus::Ready,
                    worktree_enabled: false,
                    active_threads: 2,
                    tools_summary: "plan, delegate, approve".to_owned(),
                    details_expanded: false,
                },
                CrewCardModel {
                    role: CrewRole::Builder,
                    provider_label: "Codex".to_owned(),
                    model_label: "GPT-5.2".to_owned(),
                    description: "Writes scoped Rust/GPUI code inside isolated worktrees and runs targeted checks.".to_owned(),
                    activity_summary: "Editing 4 files".to_owned(),
                    status: CrewBotStatus::Coding,
                    worktree_enabled: true,
                    active_threads: 1,
                    tools_summary: "read, patch, cargo".to_owned(),
                    details_expanded: false,
                },
                CrewCardModel {
                    role: CrewRole::Reviewer,
                    provider_label: "DeepSeek".to_owned(),
                    model_label: "Reasoner".to_owned(),
                    description: "Audits diffs for regressions, missing tests, and contract drift before merge.".to_owned(),
                    activity_summary: "Checking 3 hunks".to_owned(),
                    status: CrewBotStatus::Reviewing,
                    worktree_enabled: true,
                    active_threads: 1,
                    tools_summary: "diff, clippy, audit".to_owned(),
                    details_expanded: false,
                },
                CrewCardModel {
                    role: CrewRole::Researcher,
                    provider_label: "Gemini".to_owned(),
                    model_label: "2.5 Pro".to_owned(),
                    description: "Maps platform APIs, AppKit/Win32 hooks, and dependency invariants on demand.".to_owned(),
                    activity_summary: "Reading GPUI docs".to_owned(),
                    status: CrewBotStatus::Thinking,
                    worktree_enabled: false,
                    active_threads: 1,
                    tools_summary: "search, docs, specs".to_owned(),
                    details_expanded: false,
                },
            ],
            handoff_nodes: [
                HandoffNode {
                    role: CrewRole::Chief,
                    timer_label: "0:12".to_owned(),
                    activity_label: "Delegated".to_owned(),
                    handoff_edge_label: Some("handoff"),
                },
                HandoffNode {
                    role: CrewRole::Builder,
                    timer_label: "2:08".to_owned(),
                    activity_label: "4 files".to_owned(),
                    handoff_edge_label: Some("diff"),
                },
                HandoffNode {
                    role: CrewRole::Reviewer,
                    timer_label: "0:34".to_owned(),
                    activity_label: "Auditing".to_owned(),
                    handoff_edge_label: Some("+ async"),
                },
                HandoffNode {
                    role: CrewRole::Researcher,
                    timer_label: "0:49".to_owned(),
                    activity_label: "Docs".to_owned(),
                    handoff_edge_label: None,
                },
            ],
            selected_peek_role: None,
            recent_actions: Vec::new(),
        }
    }

    /// Returns an immutable reference to the card for `role`.
    pub fn card(&self, role: CrewRole) -> &CrewCardModel {
        &self.cards[role.index()]
    }

    /// Returns a mutable reference to the card for `role`.
    pub fn card_mut(&mut self, role: CrewRole) -> &mut CrewCardModel {
        &mut self.cards[role.index()]
    }

    /// Toggles the expandable `Bot details` disclosure for `role` independently of other cards.
    pub fn toggle_details(&mut self, role: CrewRole) -> bool {
        let card = self.card_mut(role);
        card.details_expanded = !card.details_expanded;
        card.details_expanded
    }

    /// Updates the live operational status of `role`.
    pub fn set_status(&mut self, role: CrewRole, status: CrewBotStatus) {
        self.card_mut(role).status = status;
    }

    /// Synchronizes provider/model labels and worktree toggles from [`TeamSetupState`].
    pub fn sync_from_team_setup(&mut self, setup: &TeamSetupState) {
        for role in CrewRole::ALL {
            let cfg = setup.bot(role);
            let display_model = setup
                .catalog
                .find_model(cfg.provider, &cfg.model_id)
                .map(|opt| opt.display_name.clone())
                .unwrap_or_else(|| cfg.model_id.clone());

            let card = self.card_mut(role);
            card.provider_label = cfg.provider.label().to_owned();
            card.model_label = display_model;
            card.worktree_enabled = cfg.isolated_worktree;
        }
    }

    /// Records a `New thread` action for `role` and increments its active thread count.
    pub fn trigger_new_thread(&mut self, role: CrewRole) {
        let card = self.card_mut(role);
        card.active_threads = card.active_threads.saturating_add(1);
        self.recent_actions.push(CrewHubAction::NewThread(role));
    }

    /// Records an `Edit` action for `role`.
    pub fn trigger_edit(&mut self, role: CrewRole) {
        self.recent_actions.push(CrewHubAction::EditBot(role));
    }

    /// Selects `role` for Live Bot Session Peek and records a `Peek` action.
    pub fn trigger_peek(&mut self, role: CrewRole) {
        self.selected_peek_role = Some(role);
        self.recent_actions.push(CrewHubAction::PeekBot(role));
    }
}
