use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    CrewThreadMode, ProjectCrewProfileState, ThreadBotsResponse, ThreadChannelState,
    ThreadPostDecision, ThreadPostRequest, ThreadRouteTarget,
};

use super::require_non_empty_id;
use crate::app::Core;
use crate::crew::bot_drain::HelperModelOverride;
use crate::crew::channel_router::{bot_matches_identifier, is_continue_command};
use crate::crew::goal::CrewGoalStore;
use crate::error::{CoreError, Result};

impl Core {
    /// Only the person transport can pause, resume or stop a goal. A pause holds the
    /// next wave, allowing already claimed workers to finish and retain their evidence.
    pub async fn crew_control_goal(
        self: &Arc<Self>,
        thread_id: &str,
        goal_id: &str,
        action: &str,
    ) -> Result<orbyn_contracts::CrewGoal> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("goal_id", goal_id)?;
        if !matches!(action, "pause" | "resume" | "stop") {
            return Err(CoreError::Invalid("Choose pause, resume or stop.".into()));
        }
        let thread = self.store.thread(thread_id)?;
        if action == "resume"
            && (!self.goal_lead_allowed(&thread)
                || !self.store.project(&thread.project_id)?.trusted)
        {
            return Err(CoreError::Invalid(
                "Resume requires a trusted Team project with Full Autopilot.".into(),
            ));
        }
        let goal = self
            .store
            .control_crew_goal(thread_id, goal_id, action, None)?;
        self.notify_goal_and_sync_plan(thread_id);
        match action {
            "stop" => {
                let channel_stop = self.stop_goal_workers(&thread, &goal);
                self.cancel_goal_verification(thread_id, &goal).await?;
                channel_stop?;
            }
            "resume" => {
                self.runs.ensure_crew_bound(self);
                self.note_crew_human_message(thread_id);
                self.kick_channel_drain(thread.project_id);
                if let Err(err) = self.enqueue_for_lead(
                    thread_id, &format!("<crew-goal-wake id=\"{goal_id}\"/>\nThe person resumed this Crew goal. Read crew_delegate(action=\"status\") and continue from its current evidence without repeating completed or active work.")
                ) {
                    self.store.control_crew_goal(thread_id, goal_id, "pause", None)?;
                    self.notify_goal_and_sync_plan(thread_id);
                    return Err(err);
                }
            }
            _ => {}
        }
        Ok(goal)
    }

    pub fn crew_stop_thread_bot(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        self.stop_channel_bot(thread_id, bot_id)?;
        self.crew_thread_bots(thread_id)
    }

    pub fn crew_stop_all_thread_bots(
        self: &Arc<Self>,
        thread_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        self.stop_all_channel_bots(thread_id)?;
        self.crew_thread_bots(thread_id)
    }

    /// Retries or reassigns the most recently failed task on `(thread_id, failed_bot_id)`
    /// (`Failed -> Running`) and kicks the project's channel drain.
    pub async fn crew_retry_failed_bot_task(
        self: &Arc<Self>,
        thread_id: &str,
        project_id: &str,
        failed_bot_id: &str,
        target_bot_id: Option<&str>,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("project_id", project_id)?;
        require_non_empty_id("failed_bot_id", failed_bot_id)?;
        if let Some(task_id) = self.crew.bot_drain.failed_task_id(thread_id, failed_bot_id)
            && self
                .store
                .crew_goal(thread_id)?
                .is_some_and(|g| g.attempts.iter().any(|a| a.task_id == task_id))
        {
            return Err(CoreError::Invalid("Retry this goal step through the lead to keep its dependencies and attempt budget.".into()));
        }
        self.store.project(project_id)?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = crew_store
            .profile_with_staleness_and_models(project_id, &statuses, &models, &custom)?;
        if profile.state != ProjectCrewProfileState::Ready {
            return Err(CoreError::Invalid(format!(
                "Project Crew profile is {:?}; cannot retry failed task until Ready",
                profile.state
            )));
        }
        let target_needle = target_bot_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(failed_bot_id);
        let target_bot = profile
            .roster
            .iter()
            .find(|b| b.enabled && bot_matches_identifier(b, target_needle))
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "bot '{target_needle}' is not enabled or not found in project crew profile"
                ))
            })?;
        self.runs.ensure_crew_bound(self);
        self.crew.channels.retry_or_reassign_failed_task(
            thread_id,
            failed_bot_id,
            target_bot,
            &profile,
            override_cfg,
        )?;
        self.kick_channel_drain(project_id.to_owned());
        Ok(self.crew.channels.thread_bots(thread_id))
    }

    pub async fn crew_post_thread_channel(
        self: &Arc<Self>,
        thread_id: &str,
        request: &ThreadPostRequest,
    ) -> Result<ThreadPostDecision> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("project_id", &request.project_id)?;
        let project = self.store.project(&request.project_id)?;
        self.runs.ensure_crew_bound(self);
        let persisted = self.persisted_channel_bots(thread_id);
        self.crew
            .channels
            .merge_persisted_bots(thread_id, persisted);
        let global = self.project_crew_store().global_settings()?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(&request.project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let mut profile = crew_store.profile_with_staleness_and_models(
            &request.project_id,
            &statuses,
            &models,
            &custom,
        )?;
        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);

        // Wire `CrewGlobalSettings.auto_setup_new_projects`: automatically run SetupProber on an
        // unconfigured project in Team mode so a Proposed profile is ready for human confirmation,
        // while keeping SetupGate closed until the person confirms Ready.
        if effective_mode == CrewThreadMode::Team
            && !request.run_solo_once
            && profile.state == ProjectCrewProfileState::Unconfigured
            && global.auto_setup_new_projects
        {
            let repo_root = PathBuf::from(&project.path);
            let (avail_models, avail_custom) = self.crew_models_for_available(&statuses).await;
            if let Ok(proposal) = crew_store.probe_and_propose_with_models(
                &request.project_id,
                Some(repo_root.as_path()),
                &statuses,
                &avail_models,
                &avail_custom,
                "system:auto_setup",
            ) {
                profile = proposal.profile;
            }
        }

        if let Some(target) = request
            .target_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !request.text.trim().is_empty()
            && !request.run_solo_once
            && effective_mode == CrewThreadMode::Team
            && profile.state == ProjectCrewProfileState::Ready
            && !is_continue_command(&request.text)
            && profile.roster.iter().any(|b| {
                b.enabled
                    && !b.id.eq_ignore_ascii_case("chief")
                    && bot_matches_identifier(b, target)
            })
            && let Some(bot_id) = self.try_steer_channel_bot(thread_id, target, &request.text)?
        {
            let current = self.crew.channels.thread_bots(thread_id);
            let route_target = match request
                .reply_to_task_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(task_id) => ThreadRouteTarget::ReplyToTask {
                    task_id: task_id.to_owned(),
                    bot_id,
                },
                None => ThreadRouteTarget::DirectBot { bot_id },
            };
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: current.state,
                target: route_target,
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: current.bots,
            });
        }
        let decision = self
            .crew
            .channels
            .post(thread_id, request, &profile, &global)?;
        let recorded_mode = if request.run_solo_once {
            CrewThreadMode::Solo
        } else {
            effective_mode
        };
        if let Err(error) = self.store.set_crew_thread_mode(thread_id, recorded_mode) {
            tracing::warn!(%error, "could not persist the Crew thread mode");
        }
        if matches!(
            decision.state,
            ThreadChannelState::Dispatched
                | ThreadChannelState::Reviewing
                | ThreadChannelState::Verifying
        ) && !matches!(
            decision.target,
            ThreadRouteTarget::CoSDirect | ThreadRouteTarget::SetupGate
        ) {
            self.kick_channel_drain(request.project_id.clone());
        }
        Ok(decision)
    }
}
