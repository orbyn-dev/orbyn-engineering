//! Explicit Continuity checkpoint resume for one channel bot task.

use orbyn_contracts::{
    BotSessionState, CrewBotConfig, CrewGlobalSettings, DelegatedBotSummary, ProjectCrewProfile,
};

use super::ThreadChannelService;
use super::state::{TrackedTask, status_label_for, summary_from_config};
use crate::crew::channel_runner::is_writer_bot_config;
use crate::error::Result;
use crate::util::new_id;

impl ThreadChannelService {
    /// Resumes an explicit Continuity checkpoint for one channel bot: requeues the paused
    /// task when it exists, otherwise enqueues the interrupted work again for the same bot.
    /// Returns `None` when the bot is not enabled in the project or global roster.
    pub(crate) fn resume_checkpoint_task(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
        bot_id: &str,
        checkpoint_task: Option<&str>,
        prompt: &str,
    ) -> Result<Option<(String, String, Vec<DelegatedBotSummary>)>> {
        let find_bot = |roster: &[CrewBotConfig]| {
            roster
                .iter()
                .find(|bot| {
                    bot.enabled
                        && (bot.id.eq_ignore_ascii_case(bot_id)
                            || bot.name.eq_ignore_ascii_case(bot_id))
                })
                .cloned()
        };
        let Some(cfg) = find_bot(&profile.roster).or_else(|| find_bot(&global.default_roster))
        else {
            return Ok(None);
        };
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);
        let project_id = profile.project_id.clone();
        let paused = self
            .scheduler
            .snapshot(thread_id, &cfg.id)
            .filter(|snap| snap.state == BotSessionState::Paused);
        let (task_id, snap) = if let Some(snapshot) = paused {
            let resumed_task = snapshot
                .active_task_id
                .clone()
                .or_else(|| checkpoint_task.map(str::to_owned))
                .unwrap_or_else(|| format!("task-{}", new_id()));
            let snap =
                self.scheduler
                    .requeue_paused(thread_id, &cfg.id, Some(prompt.to_owned()))?;
            if let Some(task) = rec
                .tasks
                .iter_mut()
                .rev()
                .find(|task| task.task_id == resumed_task)
            {
                task.paused = false;
                task.turns_used = 0;
            } else {
                rec.tasks.push(TrackedTask {
                    task_id: resumed_task.clone(),
                    bot_id: cfg.id.clone(),
                    is_builder_root: is_writer_bot_config(&cfg),
                    paused: false,
                    reported: false,
                    failed: false,
                    turns_used: 0,
                });
            }
            (resumed_task, snap)
        } else {
            let task_id = checkpoint_task
                .map(str::trim)
                .filter(|task| !task.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("task-{}", new_id()));
            let snap =
                self.enqueue_for_bot(thread_id, &project_id, &cfg, task_id.clone(), prompt)?;
            let builder_root = is_writer_bot_config(&cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                is_builder_root: builder_root,
                paused: false,
                reported: false,
                failed: false,
                turns_used: 0,
            });
            if builder_root {
                rec.begin_builder_work();
            }
            (task_id, snap)
        };
        // A checkpoint opens a fresh window. Clear the persisted fallback too, so drain
        // checks the first-launch budgets against the unchanged cumulative spend.
        self.clear_task_turn(thread_id, &task_id);
        if let Some(summary) = rec.bots.get_mut(&cfg.id) {
            summary.state = snap.state;
            summary.status_label = status_label_for(snap.state);
            summary.active_task_id = snap.active_task_id.clone().or(Some(task_id.clone()));
            summary.queue_depth = snap.queue_depth;
            summary.active_tool_calls.clear();
            summary.last_error = None;
        } else {
            let summary = summary_from_config(
                thread_id,
                &cfg,
                snap.state,
                snap.active_task_id.clone().or(Some(task_id.clone())),
                snap.queue_depth,
                None,
            );
            rec.bots.insert(cfg.id.clone(), summary);
        }
        rec.state = Self::next_state_for_dispatch(rec, &[&cfg]);
        let state = rec.state;
        let bots = rec.sorted_bots();
        drop(threads);
        self.emit(thread_id, state, bots.clone());
        Ok(Some((task_id, cfg.id.clone(), bots)))
    }
}
