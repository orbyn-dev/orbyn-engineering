use std::collections::{BTreeMap, HashMap};

use orbyn_contracts::{
    BotSessionState, BotToolCallKind, BotToolCallSummary, CrewBotConfig, CrewBotRole,
    CrewThreadMode, DelegatedBotSummary, ProjectCrewProfile, SessionWorkspaceLease,
    SessionWorkspaceMode, ThreadChannelState,
};

use crate::crew::channel_runner::{BuilderStart, is_writer_bot_config};

pub(super) const CHANNEL_BROADCAST_CAPACITY: usize = 256;
pub(super) const MAX_ACTIVE_TOOL_CALLS: usize = 12;
/// Maximum bounded `Reviewer REQUEST_CHANGES -> Dispatched` fix rounds before human escalation.
pub const MAX_REVIEW_ROUNDS: u32 = 3;

/// Reviewer verdict for `IndependentReviewGate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewVerdict {
    Approve,
    RequestChanges,
}

#[derive(Clone, Debug)]
pub(super) struct TrackedTask {
    pub(super) task_id: String,
    pub(super) bot_id: String,
    pub(super) is_builder_root: bool,
    pub(super) paused: bool,
    pub(super) reported: bool,
    pub(super) failed: bool,
    pub(super) turns_used: u32,
}

#[derive(Clone, Debug)]
pub(super) struct BuilderReport {
    pub(super) child: String,
    pub(super) finished: Option<BuilderStart>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ThreadChannelRecord {
    pub(super) project_id: Option<String>,
    pub(super) state: ThreadChannelState,
    pub(super) seq: u64,
    pub(super) last_mode: Option<CrewThreadMode>,
    pub(super) bots: HashMap<String, DelegatedBotSummary>,
    pub(super) known_roles: HashMap<String, CrewBotRole>,
    pub(super) tasks: Vec<TrackedTask>,
    pub(super) has_substantial_builder_diff: bool,
    pub(super) reviewer_approved: bool,
    pub(super) checks_passed: bool,
    pub(super) review_rounds: u32,
    /// A new ID on every completed builder batch prevents replay of a prior approval.
    pub(super) review_id: Option<String>,
    /// Snapshot the child for each task at report time. A later turn may move a bot.
    pub(super) builder_reports: BTreeMap<String, BuilderReport>,
    pub(super) builder_starts: HashMap<String, BuilderStart>,
    /// High-water workspace lease generation per bot so non-isolated turns never reset generation.
    pub(super) workspace_generations: HashMap<String, u64>,
}

impl ThreadChannelRecord {
    pub(super) fn begin_builder_work(&mut self) {
        self.has_substantial_builder_diff = true;
        self.reviewer_approved = false;
        self.checks_passed = false;
        self.review_id = None;
    }

    pub(super) fn sorted_bots(&self) -> Vec<DelegatedBotSummary> {
        let mut list: Vec<DelegatedBotSummary> = self.bots.values().cloned().collect();
        list.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        list
    }

    pub(super) fn is_in_active_engineering_flow(&self) -> bool {
        matches!(
            self.state,
            ThreadChannelState::Dispatched
                | ThreadChannelState::Reviewing
                | ThreadChannelState::Verifying
        )
    }

    pub(super) fn any_live_bots(&self) -> bool {
        self.bots.values().any(|b| {
            matches!(
                b.state,
                BotSessionState::Queued
                    | BotSessionState::Acquiring
                    | BotSessionState::Executing
                    | BotSessionState::Compacting
                    | BotSessionState::Paused
            )
        })
    }

    pub(super) fn sync_roles_from(&mut self, profile: &ProjectCrewProfile) {
        self.project_id = Some(profile.project_id.clone());
        self.known_roles.clear();
        for bot in profile.roster.iter().filter(|bot| bot.enabled) {
            self.known_roles.insert(bot.id.clone(), bot.role);
        }
    }

    pub(super) fn record_workspace_generation(&mut self, bot_id: &str, generation: u64) {
        if generation > 0 {
            self.workspace_generations
                .entry(bot_id.to_owned())
                .and_modify(|g| *g = (*g).max(generation))
                .or_insert(generation);
        }
    }
}

pub(super) fn status_label_for(state: BotSessionState) -> String {
    match state {
        BotSessionState::Dormant => "Idle".to_owned(),
        BotSessionState::Queued => "Queued".to_owned(),
        BotSessionState::Acquiring => "Starting".to_owned(),
        BotSessionState::Executing => "Working".to_owned(),
        BotSessionState::Compacting => "Compacting".to_owned(),
        BotSessionState::Paused => "Waiting on you".to_owned(),
        BotSessionState::Retired => "Retired".to_owned(),
    }
}

pub(super) fn summary_from_config(
    thread_id: &str,
    bot: &CrewBotConfig,
    state: BotSessionState,
    active_task_id: Option<String>,
    queue_depth: u32,
    existing: Option<&DelegatedBotSummary>,
) -> DelegatedBotSummary {
    let same_task = existing.is_some_and(|e| {
        e.active_task_id.is_some() && e.active_task_id.as_deref() == active_task_id.as_deref()
    });
    let attempt_id = if same_task {
        existing
            .and_then(|e| e.attempt_id.clone())
            .or_else(|| active_task_id.clone())
    } else {
        active_task_id.clone()
    };
    DelegatedBotSummary {
        thread_id: thread_id.to_owned(),
        bot_id: bot.id.clone(),
        bot_name: bot.name.clone(),
        role: bot.role,
        face_shape: bot.face_shape,
        face_style: bot.face_style,
        face_color: bot.face_color.clone(),
        state,
        status_label: status_label_for(state),
        active_task_id,
        queue_depth,
        worker_thread_id: existing.and_then(|e| e.worker_thread_id.clone()),
        worktree: existing.and_then(|e| e.worktree.clone()),
        owned_paths: existing.map(|e| e.owned_paths.clone()).unwrap_or_default(),
        context_percent: existing.and_then(|e| e.context_percent),
        active_tool_calls: existing
            .map(|e| e.active_tool_calls.clone())
            .unwrap_or_default(),
        last_error: existing.and_then(|e| e.last_error.clone()),
        last_summary: existing.and_then(|e| e.last_summary.clone()),
        subagents: existing.and_then(|e| e.subagents),
        helpers: existing.map(|e| e.helpers.clone()).unwrap_or_default(),
        attempt_id,
        attempt_number: if same_task {
            existing.and_then(|e| e.attempt_number)
        } else {
            None
        },
        started_at: if same_task {
            existing.and_then(|e| e.started_at.clone())
        } else {
            None
        },
        ended_at: if same_task {
            existing.and_then(|e| e.ended_at.clone())
        } else {
            None
        },
        workspace: existing.and_then(|e| e.workspace.clone()),
    }
}

pub(super) fn code_workspace_lease(
    bot_id: &str,
    checkout: &str,
    parent_cwd: Option<&str>,
    generation: u64,
) -> Option<SessionWorkspaceLease> {
    let trimmed = checkout.trim();
    if trimmed.is_empty()
        || parent_cwd
            .map(str::trim)
            .is_some_and(|root| !root.is_empty() && trimmed == root)
    {
        return None;
    }
    Some(SessionWorkspaceLease {
        workspace_id: format!("ws:code:{}", bot_id.to_ascii_lowercase()),
        mode: SessionWorkspaceMode::Code,
        generation: generation.max(1),
        checkout: Some(trimmed.to_owned()),
        profile_id: None,
        preview_tab_id: None,
        expires_at: None,
        policy_revision: None,
    })
}

pub(super) fn classify_tool_kind(tool_name: &str) -> BotToolCallKind {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("notebook")
    {
        BotToolCallKind::Edit
    } else if lower.contains("read")
        || lower.contains("grep")
        || lower.contains("glob")
        || lower == "ls"
        || lower.starts_with("ls_")
        || lower.ends_with("_ls")
        || lower.contains("list")
        || lower.contains("search")
        || lower.contains("find")
        || lower.contains("fetch")
        || lower.contains("view")
    {
        BotToolCallKind::Read
    } else {
        BotToolCallKind::Run
    }
}

pub(super) fn running_tool_status_label(tool_calls: &[BotToolCallSummary]) -> String {
    tool_calls
        .iter()
        .rev()
        .find(|tc| tc.running)
        .map(|tc| format!("Working · {}", tc.label))
        .unwrap_or_else(|| "Working".to_owned())
}

pub(super) fn is_builder_writer(cfg: &CrewBotConfig) -> bool {
    is_writer_bot_config(cfg)
}
