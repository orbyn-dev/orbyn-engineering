//! Worker settlement only observes an ended run. It cannot prove non-acceptance.
use super::*;

impl Core {
    pub(crate) fn checkpoint_interrupted_bot(
        &self,
        project: &str,
        bot: &str,
        task: &str,
        thread: &str,
        run: &str,
    ) -> Result<()> {
        // The terminal callback runs after RunManager stored the limit. A new
        // turn clears it, so never borrow a reset from another active turn.
        let child = self.store.thread(thread)?;
        if child.project_id != project {
            return Err(CoreError::Invalid("Worker project changed.".into()));
        }
        let reset = child
            .lifecycle
            .and_then(|life| life.limit)
            .and_then(|limit| limit.resets_at)
            .filter(|time| parse_time(time).is_some_and(|at| at > unix_now()));
        if child.active_run.is_none()
            && let (Some(until), Some(model)) = (reset.as_deref(), child.model.as_deref())
            && let Err(error) = self.crew_record_provider_hold(
                project,
                &child.engine,
                model,
                ProviderHoldReason::RateLimit,
                until,
            )
        {
            tracing::warn!(%error, "could not persist worker cooldown");
        }
        self.save_interrupted_bot(project, bot, task, thread, run, reset)
    }

    pub(super) fn save_interrupted_bot(
        &self,
        project: &str,
        bot: &str,
        task: &str,
        thread: &str,
        run: &str,
        reset: Option<String>,
    ) -> Result<()> {
        let decision = self.evaluate_interruption(&InterruptionContext {
            project_id: project.into(),
            bot_id: bot.into(),
            run_id: Some(run.into()),
            thread_id: Some(thread.into()),
            replay_safety: ReplaySafetyClass::Unknown,
            turn_acted: false,
            interruption_reason: reset.as_ref().map(|_| ProviderHoldReason::RateLimit),
            hold_until: reset,
            required_capabilities: vec![],
            available_capabilities: vec![],
            now: None,
        })?;
        let ResumeDecision::PauseForOwner { reason } = decision else {
            return Err(CoreError::Invalid(
                "Worker replay safety is unknown.".into(),
            ));
        };
        self.crew_save_worker_checkpoint(
            project,
            SaveCheckpointRequest {
                run_id: run.into(),
                bot_id: bot.into(),
                thread_id: Some(thread.into()),
                objective: format!("Reconcile interrupted Crew task {task}"),
                completed_steps: vec![],
                changed_files: vec![],
                assumptions: vec![],
                remaining_tasks: vec!["Check prior effects before resuming this task.".into()],
                verified_evidence: vec![],
                checkpoint_ref: Some(task.into()),
                replay_safety: ReplaySafetyClass::Unknown,
                interruption_reason: Some(reason),
                status: Some(CheckpointStatus::PausedForOwner),
            },
        )?;
        Ok(())
    }
}
