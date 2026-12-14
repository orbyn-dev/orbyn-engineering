use orbyn_contracts::{
    ActionKind, Approval, ApprovalState, BotSessionState, CrewBotRole, DelegatedBotSummary,
    FileDiff, RunState, SessionPlanState, SessionPlanStep, Thread, ThreadBotsResponse,
    ThreadChannelHandoff, ThreadChannelState,
};

use crate::dto::{
    MobileApprovalCard, MobileBotBadge, MobileBotState, MobileDiffSummary, MobileFileDiffRow,
    MobileHandoffEdge, MobilePlanStepView, MobilePlanView, MobileTeamStrip, MobileThreadSummary,
};

/// Resolves a [`DelegatedBotSummary`] into a [`MobileBotState`] matching web precedence rules.
pub fn project_bot_state(bot: &DelegatedBotSummary) -> MobileBotState {
    if bot.state == BotSessionState::Paused {
        return MobileBotState::Waiting;
    }

    let label = bot.status_label.trim();
    if !matches!(
        bot.state,
        BotSessionState::Dormant | BotSessionState::Retired
    ) && is_waiting_label(label)
    {
        return MobileBotState::Waiting;
    }

    if matches!(
        bot.state,
        BotSessionState::Dormant | BotSessionState::Retired
    ) {
        if !label.is_empty() {
            if is_failed_label(label) {
                return MobileBotState::Failed;
            }
            if label.eq_ignore_ascii_case("done") {
                return MobileBotState::Done;
            }
        } else if bot
            .last_error
            .as_deref()
            .is_some_and(|err| !err.trim().is_empty())
        {
            return MobileBotState::Failed;
        }
    }

    match bot.state {
        BotSessionState::Executing => {
            if bot.role == CrewBotRole::Reviewer {
                MobileBotState::Reviewing
            } else {
                MobileBotState::Coding
            }
        }
        BotSessionState::Acquiring | BotSessionState::Compacting => MobileBotState::Thinking,
        BotSessionState::Queued | BotSessionState::Paused => MobileBotState::Waiting,
        BotSessionState::Dormant => MobileBotState::Idle,
        BotSessionState::Retired => MobileBotState::Done,
    }
}

/// Projects a [`ThreadBotsResponse`] into a [`MobileTeamStrip`].
pub fn project_team_strip(response: &ThreadBotsResponse) -> MobileTeamStrip {
    project_team_strip_with_handoff(response, None)
}

/// Projects a [`ThreadBotsResponse`] plus an optional live [`ThreadChannelHandoff`] into a [`MobileTeamStrip`].
pub fn project_team_strip_with_handoff(
    response: &ThreadBotsResponse,
    handoff: Option<&ThreadChannelHandoff>,
) -> MobileTeamStrip {
    let bots = response
        .bots
        .iter()
        .map(|bot| MobileBotBadge {
            bot_id: bot.bot_id.clone(),
            bot_name: bot.bot_name.clone(),
            role: bot.role.into(),
            face_color: bot.face_color.clone(),
            state: project_bot_state(bot),
            status_label: default_bot_status_label(bot),
            active_task_id: bot.active_task_id.clone(),
            queue_depth: bot.queue_depth,
            context_percent: bot.context_percent,
            last_error: bot.last_error.clone(),
            last_summary: bot.last_summary.clone(),
        })
        .collect();

    let mut handoffs: Vec<MobileHandoffEdge> = response
        .bots
        .iter()
        .flat_map(|bot| {
            bot.helpers.iter().map(|helper| MobileHandoffEdge {
                from_bot_id: bot.bot_id.clone(),
                to_bot_id: helper.title.clone(),
                task_id: bot.active_task_id.clone(),
                label: helper.engine.clone(),
            })
        })
        .collect();

    if let Some(edge) = handoff {
        handoffs.push(MobileHandoffEdge {
            from_bot_id: edge.sender_bot_id.clone(),
            to_bot_id: edge.recipient_bot_id.clone(),
            task_id: Some(edge.task_id.clone()),
            label: "handoff".to_owned(),
        });
    }

    MobileTeamStrip {
        thread_id: response.thread_id.clone(),
        channel_state: channel_state_label(response.state).to_owned(),
        bots,
        handoffs,
        goal_objective: response.goal.as_ref().map(|g| g.plan.objective.clone()),
        goal_status: response.goal.as_ref().map(|g| g.state.clone()),
    }
}

/// Projects a contract [`Approval`] into a [`MobileApprovalCard`].
pub fn project_approval(approval: &Approval) -> MobileApprovalCard {
    let detail_json = serde_json::to_string(&approval.detail).unwrap_or_else(|_| "null".to_owned());
    let _unused: (ActionKind, ApprovalState) = (approval.kind, approval.state);
    MobileApprovalCard {
        id: approval.id.clone(),
        thread_id: approval.thread_id.clone(),
        run_id: approval.run_id.clone(),
        kind: approval.kind.into(),
        summary: approval.summary.clone(),
        detail_json,
        state: approval.state.into(),
        decided_by: approval.decided_by.clone(),
        decided_at: approval.decided_at.clone(),
        created_at: approval.created_at.clone(),
    }
}

/// Projects a [`SessionPlanState`] into a [`MobilePlanView`] with computed step counts and progress.
pub fn project_session_plan(state: &SessionPlanState) -> MobilePlanView {
    let Some(plan) = &state.plan else {
        return MobilePlanView {
            has_plan: false,
            revision: state.revision,
            plan_id: None,
            title: None,
            constraints: None,
            completed_steps: 0,
            total_steps: 0,
            progress_percent: 0,
            steps: Vec::new(),
        };
    };

    let steps: Vec<MobilePlanStepView> = plan.steps.iter().map(project_plan_step).collect();
    let total_steps = u32::try_from(steps.len()).unwrap_or(u32::MAX);
    let completed_count = steps.iter().filter(|s| s.completed).count();
    let completed_steps = u32::try_from(completed_count).unwrap_or(u32::MAX);
    let progress_percent = if total_steps == 0 {
        0
    } else {
        let pct = (u64::from(completed_steps) * 100) / u64::from(total_steps);
        u8::try_from(pct.min(100)).unwrap_or(100)
    };

    MobilePlanView {
        has_plan: true,
        revision: state.revision,
        plan_id: Some(plan.id.clone()),
        title: Some(plan.title.clone()),
        constraints: Some(plan.constraints.clone()),
        completed_steps,
        total_steps,
        progress_percent,
        steps,
    }
}

/// Projects a slice of [`FileDiff`] entries into a [`MobileDiffSummary`].
pub fn project_diff_summary(diffs: &[FileDiff]) -> MobileDiffSummary {
    let mut total_additions = 0_u64;
    let mut total_deletions = 0_u64;
    let mut files = Vec::with_capacity(diffs.len());

    for diff in diffs {
        total_additions = total_additions.saturating_add(u64::from(diff.additions));
        total_deletions = total_deletions.saturating_add(u64::from(diff.deletions));
        files.push(MobileFileDiffRow {
            path: diff.path.clone(),
            status: diff.status.clone(),
            additions: diff.additions,
            deletions: diff.deletions,
            repo_id: diff.repo_id.clone(),
        });
    }

    MobileDiffSummary {
        file_count: u32::try_from(files.len()).unwrap_or(u32::MAX),
        total_additions,
        total_deletions,
        files,
    }
}

/// Projects a contract [`Thread`] into a [`MobileThreadSummary`].
pub fn project_thread_summary(thread: &Thread) -> MobileThreadSummary {
    let is_running = thread
        .active_run
        .as_ref()
        .is_some_and(|run| !run.state.is_terminal());
    let active_run_state = thread
        .active_run
        .as_ref()
        .map(|run| run_state_label(run.state).to_owned())
        .or_else(|| {
            thread
                .last_run_state
                .map(|state| run_state_label(state).to_owned())
        });
    let lifecycle = thread.lifecycle.as_ref();

    MobileThreadSummary {
        id: thread.id.clone(),
        project_id: thread.project_id.clone(),
        title: thread.title.clone(),
        engine: thread.engine.clone(),
        model: thread.model.clone(),
        is_running,
        active_run_state,
        unread: lifecycle.is_some_and(|lc| lc.unread),
        archived: lifecycle.is_some_and(|lc| lc.archived_at.is_some()),
        pinned: lifecycle.is_some_and(|lc| lc.pinned_at.is_some()),
        goal_objective: thread.goal.as_ref().map(|g| g.objective.clone()),
        goal_status: thread.goal.as_ref().map(|g| g.status.clone()),
        updated_at: thread.updated_at.clone(),
        created_at: thread.created_at.clone(),
    }
}

fn project_plan_step(step: &SessionPlanStep) -> MobilePlanStepView {
    let completed = step.completed || step.status.as_deref() == Some("completed");
    let status = step
        .status
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if completed {
                "completed".to_owned()
            } else {
                "pending".to_owned()
            }
        });
    MobilePlanStepView {
        id: step.id.clone(),
        title: step.title.clone(),
        completed,
        status,
        owner_bot: step.owner_bot.clone(),
        depends_on: step.depends_on.clone().unwrap_or_default(),
        acceptance: step.acceptance.clone(),
    }
}

fn default_bot_status_label(bot: &DelegatedBotSummary) -> String {
    let trimmed = bot.status_label.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    if bot
        .last_error
        .as_deref()
        .is_some_and(|e| !e.trim().is_empty())
        && matches!(
            bot.state,
            BotSessionState::Dormant | BotSessionState::Retired
        )
    {
        return "Failed".to_owned();
    }
    match bot.state {
        BotSessionState::Dormant => "Idle".to_owned(),
        BotSessionState::Queued => "Queued".to_owned(),
        BotSessionState::Acquiring => "Thinking".to_owned(),
        BotSessionState::Executing => {
            if bot.role == CrewBotRole::Reviewer {
                "Reviewing".to_owned()
            } else {
                "Building".to_owned()
            }
        }
        BotSessionState::Compacting => "Compacting".to_owned(),
        BotSessionState::Paused => "Waiting on you".to_owned(),
        BotSessionState::Retired => "Done".to_owned(),
    }
}

fn is_waiting_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("waiting")
        && (lower.contains("approval")
            || lower.contains("you")
            || lower.contains("input")
            || lower.contains("permission"))
}

fn is_failed_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower == "failed"
        || lower.starts_with("failed ")
        || lower.starts_with("failed:")
        || lower == "error"
        || lower.starts_with("error ")
        || lower.starts_with("error:")
}

fn channel_state_label(state: ThreadChannelState) -> &'static str {
    match state {
        ThreadChannelState::Idle => "idle",
        ThreadChannelState::SetupGate => "setup_gate",
        ThreadChannelState::Routing => "routing",
        ThreadChannelState::CoSDirect => "cos_direct",
        ThreadChannelState::CoSPlan => "cos_plan",
        ThreadChannelState::Dispatched => "dispatched",
        ThreadChannelState::Reviewing => "reviewing",
        ThreadChannelState::Verifying => "verifying",
    }
}

fn run_state_label(state: RunState) -> &'static str {
    match state {
        RunState::Admitted => "admitted",
        RunState::Starting => "starting",
        RunState::Running => "running",
        RunState::AwaitingApproval => "awaiting_approval",
        RunState::Completed => "completed",
        RunState::Failed => "failed",
        RunState::Cancelled => "cancelled",
        RunState::Interrupted => "interrupted",
    }
}
