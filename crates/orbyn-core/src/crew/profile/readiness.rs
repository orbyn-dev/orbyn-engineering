use orbyn_contracts::{CrewBotConfig, CrewBotRole, ProjectCrewProfile};

use crate::crew::channel_runner::{is_chief_bot, is_writer_bot_config};

/// Configured goal roles, independent of the scheduler's live occupancy and leases.
#[derive(Default)]
pub(in crate::crew) struct GoalRosterReadiness<'a> {
    pub workers: usize,
    pub writers: Vec<&'a CrewBotConfig>,
    pub has_codex_tester: bool,
    pub has_codex_reviewer: bool,
}

impl GoalRosterReadiness<'_> {
    /// Parallel coding requires separate checkouts. A single writer can still work serially.
    pub fn writer_capacity(&self, project_limit: u32, worktrees_enabled: bool) -> usize {
        let isolated = self
            .writers
            .iter()
            .filter(|bot| worktrees_enabled && bot.worktree_isolated)
            .count();
        let serial = usize::from(!self.writers.is_empty());
        isolated.max(serial).min(project_limit as usize)
    }
}

pub(in crate::crew) fn goal_roster_readiness(
    profile: &ProjectCrewProfile,
) -> GoalRosterReadiness<'_> {
    let mut ready = GoalRosterReadiness::default();
    for bot in profile
        .roster
        .iter()
        .filter(|b| b.enabled && !is_chief_bot(b))
    {
        match bot.role {
            CrewBotRole::Tester => ready.has_codex_tester |= bot.provider == "codex",
            CrewBotRole::Reviewer => ready.has_codex_reviewer |= bot.provider == "codex",
            _ => {
                ready.workers += 1;
                if is_writer_bot_config(bot) {
                    ready.writers.push(bot);
                }
            }
        }
    }
    ready
}
