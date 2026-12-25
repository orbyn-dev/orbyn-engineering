use super::{MAX_ID_CHARS, validate_safe_text};
use crate::app::Core;
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;
use orbyn_contracts::{CheckpointStatus, CrewWorkerCheckpoint};
use std::sync::{Arc, Mutex};
static RESUME_SERIAL: Mutex<()> = Mutex::new(());
const RESUME_DISPATCHED_ACTION: &str = "crew.continuity.checkpoint_resume_dispatched";
fn resume_prompt(checkpoint: &CrewWorkerCheckpoint) -> String {
    let mut prompt = format!(
        "Resume interrupted Crew work from checkpoint {}.\nObjective: {}",
        checkpoint.id, checkpoint.objective
    );
    if let Some(task) = checkpoint.checkpoint_ref.as_deref() {
        prompt.push_str(&format!("\nTask: {task}"));
    }
    if !checkpoint.remaining_tasks.is_empty() {
        prompt.push_str("\nRemaining work:");
        for item in checkpoint.remaining_tasks.iter().take(8) {
            let item = item.chars().take(200).collect::<String>();
            prompt.push_str("\n- ");
            prompt.push_str(&item);
        }
    }
    if !checkpoint.changed_files.is_empty() {
        prompt.push_str("\nFiles already changed by the interrupted run:");
        for file in checkpoint.changed_files.iter().take(12) {
            prompt.push_str("\n- ");
            prompt.push_str(file);
        }
    }
    let suffix = "\nRe-read the current repository state, verify what already landed before repeating actions, finish the remaining work, and call crew_report when done.";
    let room = 4_000usize.saturating_sub(suffix.chars().count());
    if prompt.chars().count() > room {
        prompt = prompt.chars().take(room).collect();
    }
    prompt.push_str(suffix);
    prompt
}

impl Core {
    fn enqueue_checkpoint_resume(
        &self,
        project_id: &str,
        checkpoint: &CrewWorkerCheckpoint,
    ) -> Result<bool> {
        let Some(thread_id) = checkpoint.thread_id.as_deref() else {
            return Ok(false);
        };
        let thread = match self.store.thread(thread_id) {
            Ok(thread) => thread,
            Err(CoreError::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        if thread.project_id != project_id {
            return Err(CoreError::Invalid(
                "Checkpoint thread belongs to another project.".into(),
            ));
        }
        let prompt = resume_prompt(checkpoint);
        if self.is_channel_bot_thread(&thread.id) {
            let Some(parent) = thread
                .lifecycle
                .as_ref()
                .and_then(|lifecycle| lifecycle.parent_thread_id.clone())
            else {
                return Err(CoreError::Invalid(
                    "Interrupted Crew worker has no parent conversation.".into(),
                ));
            };
            let crew_store = ProjectCrewStore::new(self.store.clone());
            let profile = crew_store.profile(project_id)?;
            let global = crew_store.global_settings()?;
            let Some((task_id, bot_id, _)) = self.crew.channels.resume_checkpoint_task(
                &parent,
                &profile,
                &global,
                &checkpoint.bot_id,
                checkpoint.checkpoint_ref.as_deref(),
                &prompt,
            )?
            else {
                return Err(CoreError::Invalid(format!(
                    "bot '{}' for checkpoint '{}' is not configured in this project",
                    checkpoint.bot_id, checkpoint.id
                )));
            };
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child
                .insert((parent, bot_id), thread.id.clone());
            drop(reg);
            tracing::info!(
                checkpoint = %checkpoint.id,
                task = %task_id,
                "resumed interrupted Crew worker checkpoint"
            );
            return Ok(true);
        }
        self.runs.enqueue(&thread.id, &prompt, &[])?;
        Ok(false)
    }

    fn record_resume_dispatched(
        &self,
        project_id: &str,
        checkpoint: &CrewWorkerCheckpoint,
    ) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: "core".into(),
            action: RESUME_DISPATCHED_ACTION.into(),
            target: project_id.into(),
            decision: None,
            source: "crew".into(),
            thread_id: checkpoint.thread_id.clone(),
            run_id: Some(checkpoint.run_id.clone()),
            detail: serde_json::json!({
                "checkpointId": checkpoint.id,
                "botId": checkpoint.bot_id,
            }),
        })?;
        Ok(())
    }

    fn resume_dispatched(
        &self,
        project_id: &str,
        checkpoint: &CrewWorkerCheckpoint,
    ) -> Result<bool> {
        Ok(self
            .store
            .list_audit_by_action(
                RESUME_DISPATCHED_ACTION,
                checkpoint.thread_id.as_deref(),
                1000,
            )?
            .iter()
            .any(|event| {
                event.target == project_id
                    && event
                        .detail
                        .get("checkpointId")
                        .and_then(serde_json::Value::as_str)
                        == Some(checkpoint.id.as_str())
            }))
    }

    pub(super) fn crew_resume_worker_checkpoint_inner(
        &self,
        project_id: &str,
        checkpoint_id: &str,
    ) -> Result<(CrewWorkerCheckpoint, bool)> {
        let _serial = RESUME_SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.continuity_access(project_id)?;
        let checkpoint_id = validate_safe_text(checkpoint_id, MAX_ID_CHARS, false, "checkpointId")?;
        let before = self
            .store
            .get_crew_worker_checkpoint(project_id, &checkpoint_id)?;
        if before.status == CheckpointStatus::Resumed {
            if self.resume_dispatched(project_id, &before)? {
                return Ok((before, false));
            }
            // Repair a legacy status-only resume that never enqueued its interrupted work.
            let channel = self.enqueue_checkpoint_resume(project_id, &before)?;
            self.record_resume_dispatched(project_id, &before)?;
            return Ok((before, channel));
        }
        let resumed = self.store.transition_crew_worker_checkpoint(
            project_id,
            &checkpoint_id,
            CheckpointStatus::Resumed,
            "checkpoint_resumed",
            "person",
        )?;
        match self.enqueue_checkpoint_resume(project_id, &resumed) {
            Ok(channel) => {
                self.record_resume_dispatched(project_id, &resumed)?;
                Ok((resumed, channel))
            }
            Err(error) => {
                if let Err(rollback) = self.store.transition_crew_worker_checkpoint(
                    project_id,
                    &checkpoint_id,
                    before.status,
                    "checkpoint_resume_failed",
                    "core",
                ) {
                    tracing::warn!(%rollback, "could not restore a checkpoint after its resume failed");
                }
                Err(error)
            }
        }
    }

    /// Resumes the checkpoint and starts its queued channel drain.
    pub fn crew_resume_worker_checkpoint_and_kick(
        self: &Arc<Self>,
        project_id: &str,
        checkpoint_id: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        let (checkpoint, channel) =
            self.crew_resume_worker_checkpoint_inner(project_id, checkpoint_id)?;
        if channel {
            self.kick_channel_drain(project_id.to_owned());
        }
        Ok(checkpoint)
    }
}
