//! Starts a scheduled task's firing thread with the task's engine, saved model and permission mode.
//! Evaluates read-only local prerequisites after trust & checkout verification and before
//! creating a thread or launching a provider.

use std::path::PathBuf;

use orbyn_contracts::{CreateThread, ScheduledTask, Thread, UpdateThread};
use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::error::{CoreError, Result};

use super::prerequisites::{PrerequisiteOutcome, evaluate_prerequisite};

mod checkout;

/// Result of attempting to fire a scheduled task after acquiring its in-flight guard.
pub(super) enum FireOutcome {
    Started {
        thread_id: String,
        queued_id: String,
    },
    SkippedPrerequisite {
        reason: String,
    },
    PrerequisiteError {
        reason: String,
    },
    Cancelled {
        reason: String,
    },
}

/// Outcome of a recorded firing attempt, including in-flight deduplication.
pub(super) enum RecordedFire {
    Started(String),
    SkippedPrerequisite(String),
    PrerequisiteError(String),
    Cancelled(String),
    DuplicateInFlight,
}

impl Core {
    /// Clock and follow-up claims have already been persisted before this first await.
    pub(super) async fn fire_scheduled(&self, task: &ScheduledTask, source: &str) -> Result<()> {
        if self.near_limit(task).await {
            self.store
                .record_task_status(&task.id, "skipped: near the usage limit", None)?;
            return self.store.record_task_run_with_next(
                &task.id,
                source,
                None,
                "skipped",
                None,
                task.next_run_at.as_deref(),
            );
        }
        self.fire_recorded_outcome(task, &task.prompt, source)
            .await
            .map(|_| ())
    }

    /// Fires a task with in-flight deduplication and persists its run history row,
    /// readable reason, and next eligible run timestamp.
    pub(super) async fn fire_recorded_outcome(
        &self,
        task: &ScheduledTask,
        prompt: &str,
        source: &str,
    ) -> Result<RecordedFire> {
        let Some(guard) = self.automations.enter(&task.id) else {
            return Ok(RecordedFire::DuplicateInFlight);
        };
        let cancel = guard.cancel_token();
        // Noted first: the run `fire` queues must not be older than its history row.
        let began = self.store.begin_task_run(&task.id, source);
        let fired = self.fire(task, prompt, source, &cancel).await;
        let next_run_at = self
            .store
            .task(&task.id)
            .ok()
            .and_then(|current| current.next_run_at)
            .or_else(|| task.next_run_at.clone());
        let (status, thread, queued, error_msg, task_status, ran_at) = match &fired {
            Ok(FireOutcome::Started {
                thread_id,
                queued_id,
            }) => (
                "started",
                Some(thread_id.as_str()),
                Some(queued_id.as_str()),
                None,
                "started".to_owned(),
                Some(crate::util::now()),
            ),
            Ok(FireOutcome::SkippedPrerequisite { reason }) => (
                "skipped_prerequisite",
                None,
                None,
                Some(reason.clone()),
                format!("skipped_prerequisite: {reason}"),
                None,
            ),
            Ok(FireOutcome::PrerequisiteError { reason }) => (
                "prerequisite_error",
                None,
                None,
                Some(reason.clone()),
                format!("prerequisite_error: {reason}"),
                None,
            ),
            Ok(FireOutcome::Cancelled { reason }) => (
                "cancelled",
                None,
                None,
                Some(reason.clone()),
                format!("cancelled: {reason}"),
                None,
            ),
            Err(error) => {
                let message = error.public_message();
                (
                    "refused",
                    None,
                    None,
                    Some(message.clone()),
                    message,
                    Some(crate::util::now()),
                )
            }
        };
        let settled = began.and_then(|id| {
            self.store.finish_task_run_with_next(
                &id,
                thread,
                queued,
                status,
                error_msg.as_deref(),
                next_run_at.as_deref(),
            )
        });
        if let Err(error) = settled {
            tracing::warn!(%error, "could not record a task run");
        }
        self.store
            .record_task_status(&task.id, &task_status, ran_at.as_deref())?;
        match fired {
            Ok(FireOutcome::Started { thread_id, .. }) => Ok(RecordedFire::Started(thread_id)),
            Ok(FireOutcome::SkippedPrerequisite { reason }) => {
                Ok(RecordedFire::SkippedPrerequisite(reason))
            }
            Ok(FireOutcome::PrerequisiteError { reason }) => {
                Ok(RecordedFire::PrerequisiteError(reason))
            }
            Ok(FireOutcome::Cancelled { reason }) => Ok(RecordedFire::Cancelled(reason)),
            Err(error) => Err(error),
        }
    }

    pub(super) fn task_thread(&self, id: &str, project: &str) -> Result<Thread> {
        let thread = self.store.thread(id)?;
        if thread.project_id != project {
            return Err(CoreError::NotFound("thread".into()));
        }
        Ok(thread)
    }

    fn check_task_still_eligible(
        &self,
        task: &ScheduledTask,
        source: &str,
    ) -> Result<Option<String>> {
        match self.store.task(&task.id) {
            Ok(current) if source != "manual" && !current.enabled => {
                Ok(Some("Task was paused before starting.".into()))
            }
            Ok(current)
                if current.prerequisite != task.prerequisite
                    || current.thread_id != task.thread_id
                    || current.crew_workflow != task.crew_workflow =>
            {
                Ok(Some(
                    "Task configuration changed while checking prerequisites.".into(),
                ))
            }
            Err(CoreError::NotFound(_)) => Ok(Some("Task was deleted before starting.".into())),
            Err(error) => Err(error),
            Ok(_) => Ok(None),
        }
    }

    /// Starts a task: in its thread, or in a new thread with its own engine, saved model and
    /// permission mode. Trust and target checkout checks run first, followed by any configured
    /// read-only local prerequisite, before creating a thread or enqueueing a run.
    pub(super) async fn fire(
        &self,
        task: &ScheduledTask,
        prompt: &str,
        source: &str,
        cancel: &CancellationToken,
    ) -> Result<FireOutcome> {
        let project = self.store.project(&task.project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }

        // Re-verify any pinned Crew workflow binding before creating threads or running prerequisites.
        if let Some(binding) = task.crew_workflow.as_ref() {
            self.verify_crew_workflow_binding(&task.project_id, binding)?;
        }

        // Verify bound target checkout BEFORE evaluating prerequisites or creating threads.
        let bound = match &task.thread_id {
            Some(thread) => {
                let bound = self.task_thread(thread, &task.project_id)?;
                self.store.check_task_checkout(task, &bound)?;
                self.verify_scheduled_checkout(&bound).await?;
                Some(bound)
            }
            None => None,
        };

        // Evaluate read-only local prerequisite AFTER trust & target checks, BEFORE thread/provider creation.
        let next_prereq_state = if let Some(prerequisite) = &task.prerequisite {
            let checkout = bound
                .as_ref()
                .map_or_else(|| PathBuf::from(&project.path), |t| PathBuf::from(&t.cwd));
            let default_branch = bound
                .as_ref()
                .and_then(|t| t.worktree.as_ref())
                .map(|w| w.branch.as_str());
            let last_state = self.store.task_prerequisite_state(&task.id)?;
            match evaluate_prerequisite(
                &self.automations,
                cancel,
                prerequisite,
                &checkout,
                default_branch,
                last_state.as_deref(),
            )
            .await
            {
                PrerequisiteOutcome::Met { next_state } => {
                    if let Some(reason) = self.check_task_still_eligible(task, source)? {
                        return Ok(FireOutcome::Cancelled { reason });
                    }
                    if let Some(binding) = task.crew_workflow.as_ref() {
                        self.verify_crew_workflow_binding(&task.project_id, binding)?;
                    }
                    next_state
                }
                PrerequisiteOutcome::Unmet { reason } => {
                    if let Some(cancel_reason) = self.check_task_still_eligible(task, source)? {
                        return Ok(FireOutcome::Cancelled {
                            reason: cancel_reason,
                        });
                    }
                    return Ok(FireOutcome::SkippedPrerequisite { reason });
                }
                PrerequisiteOutcome::Error { reason } => {
                    if let Some(cancel_reason) = self.check_task_still_eligible(task, source)? {
                        return Ok(FireOutcome::Cancelled {
                            reason: cancel_reason,
                        });
                    }
                    return Ok(FireOutcome::PrerequisiteError { reason });
                }
                PrerequisiteOutcome::Cancelled { reason } => {
                    return Ok(FireOutcome::Cancelled { reason });
                }
            }
        } else {
            None
        };

        let thread = match bound {
            Some(bound) => bound,
            None => {
                let created = self
                    .create_job_thread(CreateThread {
                        project_id: Some(task.project_id.clone()),
                        engine: task.engine.clone(),
                        model: task.model.clone(),
                        title: Some(task.name.clone()),
                        worktree: None,
                        skill_profile: None,
                        base_branch: None,
                        effort: None,
                        options: std::collections::BTreeMap::new(),
                        branch_name_seed: None,
                    })
                    .await?;
                if let Some(mode) = task.permission_mode {
                    let patch = UpdateThread {
                        permission_mode: Some(mode),
                        ..UpdateThread::default()
                    };
                    self.update_thread(&created.id, &patch, "system")?;
                }
                created
            }
        };
        let queued =
            self.runs
                .enqueue_scheduled(task, &thread, prompt, next_prereq_state.as_deref())?;
        Ok(FireOutcome::Started {
            thread_id: thread.id,
            queued_id: queued.id,
        })
    }
}
