//! Restart reconciliation (Order 3 Slice 2): interrupted channel-bot children get a durable
//! PausedForOwner checkpoint and never auto-continue; solo/lead threads keep the existing
//! bounded continuation but record a closed recovery code for every outcome.

use orbyn_contracts::{
    CheckpointStatus, ReplaySafetyClass, RunState, SaveCheckpointRequest, Thread,
};

use crate::agents::context_recovery::{
    CompactionRoute, RESTART_INTERRUPTED_REASON, RecoveryCode, RecoveryExtras, latest_episode,
    latest_injection_task, record_worker_checkpoint_saved, write_recovery,
};
use crate::app::Core;
use crate::conversation::threads::{LIMIT_CONTINUATION, MAX_RESUME_TRIES};
use crate::crew::channel_runner::context_restore;
use crate::crew::ops::channel_api::parse_crew_subagent_bot_id;
use crate::error::CoreError;

impl Core {
    fn note_recovery(
        &self,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        code: RecoveryCode,
        extras: &RecoveryExtras<'_>,
    ) {
        if let Err(error) =
            write_recovery(&self.store, thread, None, route, generation, code, extras)
        {
            tracing::warn!(%error, thread = %thread.id, "could not record restart recovery");
        }
    }

    /// Startup reconciliation for every thread a restart interrupted. Channel-bot children are
    /// paused with a durable checkpoint; solo/lead threads keep the existing bounded continuation.
    pub(crate) fn reconcile_restart(&self) {
        for id in &self.recovery.interrupted_threads {
            if self.reconcile_channel_restart(id) {
                continue;
            }
            self.reconcile_solo_restart(id);
        }
    }

    /// Returns true when `id` is a persisted channel-bot child thread (handled here).
    pub(super) fn reconcile_channel_restart(&self, id: &str) -> bool {
        let Ok(thread) = self.store.thread(id) else {
            return false;
        };
        if !self.is_channel_bot_thread(id) {
            return false;
        }
        let route = self.recovery_route_for(&thread.engine);
        let run_id = self
            .store
            .latest_run(id)
            .ok()
            .flatten()
            .filter(|run| run.state == RunState::Interrupted)
            .map(|run| run.id)
            .or_else(|| thread.active_run.as_ref().map(|run| run.id.clone()));
        let generation = match crate::agents::context_recovery::current_generation(
            &self.store,
            id,
            run_id.as_deref(),
        ) {
            Ok(generation) => generation,
            Err(error) => {
                tracing::warn!(%error, thread = %id, "could not compute recovery generation for channel restart");
                return true;
            }
        };
        let episode = latest_episode(&self.store, id);
        // Closed trust / revoked authority blocks recovery; never replay under old authority.
        // No checkpoint or PausedForOwner row is written under closed trust (the checkpoint API
        // refuses it); record the closed outcome explicitly and leave the child/queue untouched for
        // a later trusted restart. This is the documented (f) exception to (c)'s durable checkpoint.
        if !self
            .store
            .project(&thread.project_id)
            .is_ok_and(|project| project.trusted)
        {
            let extras = RecoveryExtras {
                episode: episode.as_deref(),
                ..Default::default()
            };
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::RestartInterrupted,
                &extras,
            );
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::CheckpointUnavailable,
                &extras,
            );
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::GrantRevoked,
                &extras,
            );
            return true;
        }
        let pending_restore = context_restore::read_state_from_store(&self.store, id)
            .filter(|state| state.state == "requested")
            .map(|state| state.episode);
        let bot_id = parse_crew_subagent_bot_id(&thread.title).unwrap_or_else(|| "unknown".into());
        let task = latest_injection_task(&self.store, id);
        let checkpoint_run = run_id.clone().unwrap_or_else(|| thread.id.clone());
        let objective = match &task {
            Some(task) => format!("Reconcile interrupted Crew task {task}"),
            None => format!("Reconcile interrupted Crew bot @{bot_id} after restart"),
        };
        let progress =
            self.checkpoint_progress(Some(&thread.id), run_id.as_deref(), task.as_deref());
        let request = SaveCheckpointRequest {
            run_id: checkpoint_run,
            bot_id: bot_id.clone(),
            thread_id: Some(thread.id.clone()),
            objective,
            completed_steps: progress.completed_steps,
            changed_files: progress.changed_files,
            assumptions: vec![],
            remaining_tasks: vec!["Check prior effects before resuming this task.".into()],
            verified_evidence: progress.verified_evidence,
            checkpoint_ref: Some(task.clone().unwrap_or_else(|| thread.id.clone())),
            replay_safety: ReplaySafetyClass::Unknown,
            interruption_reason: Some(RESTART_INTERRUPTED_REASON.into()),
            status: Some(CheckpointStatus::PausedForOwner),
        };
        match self.crew_save_worker_checkpoint(&thread.project_id, request) {
            Ok(checkpoint) => {
                self.note_recovery(
                    &thread,
                    &route,
                    &generation,
                    RecoveryCode::RestartInterrupted,
                    &RecoveryExtras {
                        episode: episode.as_deref(),
                        checkpoint_id: Some(&checkpoint.id),
                        ..Default::default()
                    },
                );
                if let Err(error) = record_worker_checkpoint_saved(
                    &self.store,
                    &thread,
                    run_id.as_deref(),
                    &route,
                    &checkpoint.id,
                ) {
                    tracing::warn!(%error, thread = %id, "could not record the restart checkpoint");
                }
            }
            Err(error) => {
                self.note_recovery(
                    &thread,
                    &route,
                    &generation,
                    RecoveryCode::RestartInterrupted,
                    &RecoveryExtras {
                        episode: episode.as_deref(),
                        ..Default::default()
                    },
                );
                self.note_recovery(
                    &thread,
                    &route,
                    &generation,
                    if matches!(error, CoreError::FolderUntrusted) {
                        RecoveryCode::GrantRevoked
                    } else {
                        RecoveryCode::CheckpointUnavailable
                    },
                    &RecoveryExtras {
                        episode: episode.as_deref(),
                        ..Default::default()
                    },
                );
            }
        }
        // A person/Chief selection is never applied automatically after a restart; it stays
        // pending for explicit action (the existing context_restore paths own the apply).
        if let Some(pending) = pending_restore {
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::PrivateHistoryNotRestored,
                &RecoveryExtras {
                    episode: Some(&pending),
                    skip_owner_selected: true,
                    ..Default::default()
                },
            );
        }
        // `continue_interrupted` must not admit any run for a channel-bot child; queued items
        // and the interrupted run stay untouched for explicit Continue.
        true
    }

    fn reconcile_solo_restart(&self, id: &str) {
        let Ok(thread) = self.store.thread(id) else {
            return;
        };
        let route = self.recovery_route_for(&thread.engine);
        let generation = match crate::agents::context_recovery::current_generation(
            &self.store,
            id,
            None,
        ) {
            Ok(generation) => generation,
            Err(error) => {
                tracing::warn!(%error, thread = %id, "could not compute recovery generation for solo restart");
                return;
            }
        };
        let episode = latest_episode(&self.store, id);
        let extras = || RecoveryExtras {
            episode: episode.as_deref(),
            ..Default::default()
        };
        if self.recovery.uncertain_threads.contains(id) {
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::WriteOutcomeUnknown,
                &extras(),
            );
            tracing::info!(
                thread = %id,
                "skipping automatic restart continuation for thread with uncertain in-flight tool effects"
            );
            return;
        }
        let enabled = self
            .preference("continue_threads_after_update", Some(&thread.project_id))
            .is_ok_and(|on| on == serde_json::json!(true));
        if !enabled {
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::Stopped,
                &extras(),
            );
            return;
        }
        if !self
            .store
            .take_resume_try(id, MAX_RESUME_TRIES)
            .unwrap_or(false)
        {
            self.note_recovery(
                &thread,
                &route,
                &generation,
                RecoveryCode::Stopped,
                &extras(),
            );
            return;
        }
        self.note_recovery(
            &thread,
            &route,
            &generation,
            RecoveryCode::RestartInterrupted,
            &extras(),
        );
        match self.runs.admit(id, LIMIT_CONTINUATION, "system:restart") {
            Ok(_) => {
                self.note_recovery(
                    &thread,
                    &route,
                    &generation,
                    RecoveryCode::RestartReconciled,
                    &extras(),
                );
            }
            Err(error) => {
                self.note_recovery(
                    &thread,
                    &route,
                    &generation,
                    RecoveryCode::Stopped,
                    &extras(),
                );
                tracing::debug!(%error, "a thread did not continue after the restart");
            }
        }
    }
}
