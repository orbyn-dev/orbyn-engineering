use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    BotQueueItem, BotSessionState, CrewBotConfig, CrewBotRole, DelegateTask,
    DirectBotMessageStatus, FlowSubagents, ModelSelection, ProjectCrewProfile, RunState, Thread,
    ThreadChannelState, UpdateThread, Worktree,
};

use super::super::prompts::build_worker_prompt;
use super::super::{
    ActiveChannelBotRun, BuilderStart, inherited_bot_permission_mode, is_writer_bot_config,
    verification,
};
use crate::agents::driver::EngineDriver;
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::crew::flow::helpers::NativeSubagentTracker;
use crate::crew::flow::map::reports_subagents;
use crate::crew::guard::redact;
use crate::crew::ops::channel_api::direct::attachments::{
    stage_worker_attachments, unavailable_block,
};
use crate::error::Result as CoreResult;

pub(super) struct AcquiredBotLaunch<'a> {
    pub(super) project_id: &'a str,
    pub(super) thread_id: &'a str,
    pub(super) bot_id: &'a str,
    pub(super) profile: &'a ProjectCrewProfile,
    pub(super) item: &'a BotQueueItem,
    pub(super) bot_cfg: &'a CrewBotConfig,
    pub(super) provider: &'a str,
    pub(super) driver: &'a Arc<dyn EngineDriver>,
    pub(super) resolved_model: Option<String>,
    /// The saved selection's effort id; `None` is the engine default, not the lead's effort.
    pub(super) effort: Option<String>,
    /// The saved selection's other model-scoped options (for example a service tier), forwarded to
    /// the engine launch and merged over any options an inherited child thread or lead carried.
    pub(super) options: BTreeMap<String, String>,
    pub(super) parent_thread: &'a Thread,
    pub(super) caller_thread_id: Option<String>,
    pub(super) worktree_path: Option<String>,
    pub(super) bot_worktree: Option<Worktree>,
    pub(super) target_checkout: Option<String>,
    pub(super) effective_owned_paths: Vec<String>,
}

impl Core {
    pub(super) async fn launch_acquired_bot(self: &Arc<Self>, launch: AcquiredBotLaunch<'_>) {
        let AcquiredBotLaunch {
            project_id,
            thread_id,
            bot_id,
            profile,
            item,
            bot_cfg,
            provider,
            driver,
            resolved_model,
            effort,
            options,
            parent_thread,
            caller_thread_id,
            worktree_path,
            bot_worktree,
            target_checkout,
            effective_owned_paths,
        } = launch;

        let exec_snap = match self.crew.bot_drain.grant_execution(thread_id, bot_id) {
            Ok(snap) => snap,
            Err(_) => {
                if let Some(updated) = self.crew.bot_drain.snapshot(thread_id, bot_id) {
                    self.crew
                        .channels
                        .sync_bot_waiting_lease(thread_id, bot_id, &updated);
                }
                return;
            }
        };
        let account = self
            .store
            .record_channel_crew_run_turn(&item.task_id, thread_id, bot_id)
            .map_err(|error| error.public_message())
            .and_then(|()| {
                self.debit_channel_background_daily(thread_id, provider)
                    .map_err(|error| error.message)
            });
        if let Err(reason) = account {
            self.fail_acquiring(
                thread_id,
                project_id,
                bot_id,
                &item.task_id,
                Some(bot_cfg),
                &reason,
            );
            return;
        }
        // A direct human message reaches its bot session: the run slot is confirmed accepted.
        let _ = self.store.ack_direct_bot_messages_for_task(
            &item.task_id,
            DirectBotMessageStatus::Accepted,
            None,
            None,
        );
        let target_repo = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let target_repo = reg.task_target_repo.remove(&item.task_id);
            reg.helper_caller_by_task.remove(&item.task_id);
            target_repo
        };

        let turns_used = self
            .crew
            .channels
            .record_task_turn_started(thread_id, &item.task_id);

        let wanted = ModelSelection {
            model: resolved_model.clone(),
            effort: effort.clone(),
            options: options.clone(),
        };

        let mut worker_prompt =
            build_worker_prompt(bot_cfg, &item.task_id, item.depth, &item.prompt);
        if bot_cfg.role == CrewBotRole::Reviewer
            && self.crew.channels.thread_bots(thread_id).state == ThreadChannelState::Reviewing
            && let Some((id, _)) = self.crew.channels.review_scope(thread_id)
        {
            worker_prompt.push_str(&verification::instructions(&id));
        }
        // A direct human message's attachments ride with its worker launch: text becomes a masked
        // copy under this task's worker folder, binary/image paths stay as stored, and a bounded
        // escaped block tells the worker what it has. Native images are also handed to the run.
        let mut worker_native_files = Vec::new();
        let direct_attachments = self
            .store
            .direct_bot_message_for_task(&item.task_id)
            .ok()
            .flatten()
            .filter(|message| {
                message.thread_id == thread_id
                    && message.bot_id.eq_ignore_ascii_case(bot_id)
                    && message.status != DirectBotMessageStatus::Declined
                    && !message.attachments.is_empty()
            })
            .map(|message| message.attachments)
            .unwrap_or_default();
        if !direct_attachments.is_empty() {
            let images_supported = self
                .direct_target_takes_images(provider, resolved_model.as_deref())
                .await;
            match stage_worker_attachments(
                &self.store,
                &self.config.data_dir,
                project_id,
                thread_id,
                &item.task_id,
                &direct_attachments,
                images_supported,
            ) {
                Ok(staged) => {
                    worker_native_files = staged.native_files;
                    if let Some(block) = staged.block {
                        worker_prompt.push_str("\n\n");
                        worker_prompt.push_str(&block);
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not prepare direct-message attachments for the worker");
                    worker_prompt.push_str("\n\n");
                    worker_prompt.push_str(&unavailable_block(&direct_attachments));
                }
            }
        }
        let desired_mode = inherited_bot_permission_mode(
            parent_thread,
            &driver.descriptor().capabilities.permission_modes,
        );
        let expected_cwd = worktree_path
            .as_deref()
            .or(target_checkout.as_deref())
            .unwrap_or(&parent_thread.cwd)
            .to_owned();

        if is_writer_bot_config(bot_cfg)
            && let Some(start) = Box::pin(BuilderStart::capture(&expected_cwd)).await
        {
            self.crew
                .channels
                .record_builder_start(thread_id, &item.task_id, start);
        }
        let reports_subagents = self
            .engines
            .engine_tier_and_family(provider)
            .is_some_and(|(tier, family)| reports_subagents(tier, &family));
        let active_entry = ActiveChannelBotRun {
            parent_thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            bot_id: bot_id.to_owned(),
            bot_name: bot_cfg.name.clone(),
            role: bot_cfg.role,
            worktree_isolated: bot_cfg.worktree_isolated,
            task_id: item.task_id.clone(),
            depth: item.depth,
            origin: item.origin.clone(),
            batch_run_id: item.batch_run_id.clone(),
            caller_thread_id,
            worktree: worktree_path.clone(),
            owned_paths: effective_owned_paths.clone(),
            engine: provider.to_owned(),
            reports_subagents,
            native_subagents: NativeSubagentTracker::default(),
            waiting_approval: false,
            execution_policy: profile.effective_execution_policy(),
            turn_budget: profile.turn_budget,
            turns_used,
            step_count: 0,
            turn_budget_hit: false,
        };

        let reusable_child =
            self.find_reusable_bot_child(parent_thread, bot_cfg, provider, &expected_cwd);
        // Order 4 Slice D: build the bounded brief at launch from current records and append it
        // after the existing task, instructions and attachments. It never replaces them, and it
        // is rebuilt for every launch (new run, retry, continue).
        let brief = super::super::worker_brief::launch_brief(
            self,
            parent_thread,
            &active_entry,
            bot_cfg,
            reusable_child.as_ref(),
            target_repo.as_deref(),
        );
        worker_prompt.push_str("\n\n");
        worker_prompt.push_str(&brief);

        let start_result: CoreResult<String> = if let Err(error) = self
            .start_goal_attempt(
                parent_thread,
                &active_entry,
                &expected_cwd,
                profile,
                (provider, &wanted),
                &mut worker_prompt,
            )
            .await
        {
            Err(error)
        } else if let Some(child_thread) = reusable_child {
            let child_id = child_thread.id.clone();
            let needs_mode = child_thread
                .lifecycle
                .as_ref()
                .is_none_or(|l| l.permission_mode != desired_mode);
            let clear_effort = wanted.effort.is_none() && child_thread.effort.is_some();
            let model_change =
                selection_model_change(&resolved_model, child_thread.model.as_deref());
            let prep = if needs_mode || clear_effort || model_change.is_some() {
                self.store
                    .update_thread(
                        &child_id,
                        &UpdateThread {
                            permission_mode: needs_mode.then_some(desired_mode),
                            model: model_change,
                            effort: clear_effort.then(String::new),
                            ..Default::default()
                        },
                        "crew",
                    )
                    .map(|_| ())
            } else {
                Ok(())
            };
            match prep {
                Ok(()) => {
                    // Drop any leftover/held queued prompts and reset the provider session
                    // after a failed/cancelled turn so a retried or newly delegated task is
                    // never concatenated with an unanswered prior prompt.
                    if let Ok(stale_queued) = self.store.list_queue(&child_id) {
                        for queued in stale_queued {
                            let _ = self.store.remove_queued(&queued.id);
                        }
                    }
                    if matches!(
                        child_thread.last_run_state,
                        Some(RunState::Failed | RunState::Cancelled | RunState::Interrupted)
                    ) {
                        let _ = self.store.clear_engine_session(&child_id);
                    }
                    {
                        let mut reg = self
                            .crew
                            .channel_runs
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        reg.clear_last_launch_turns(&active_entry.task_id);
                        reg.insert_active_child(child_id.clone(), active_entry.clone());
                        reg.last_owned_paths_by_child
                            .insert(child_id.clone(), effective_owned_paths.clone());
                    }
                    self.crew.channels.sync_bot_executing(
                        thread_id,
                        bot_id,
                        &exec_snap,
                        &child_id,
                        worktree_path.clone(),
                        item.owned_paths.clone(),
                        Some(if active_entry.reports_subagents {
                            FlowSubagents::Reported
                        } else {
                            FlowSubagents::NotReported
                        }),
                    );
                    // The reused child keeps its old options map; clear every key this selection no
                    // longer carries so the run sends exactly the resolved record's options.
                    let mut queued = wanted.clone();
                    queued.options =
                        selection_options_with_clears(&options, child_thread.options.keys());
                    self.runs
                        .register_worker_files(&child_id, worker_native_files.clone());
                    match self
                        .runs
                        .enqueue_delegated(&child_id, &worker_prompt, &queued)
                    {
                        Ok(_) => Ok(child_id),
                        Err(err) => {
                            self.runs.clear_worker_files(&child_id);
                            let mut reg = self
                                .crew
                                .channel_runs
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            reg.remove_active_child(&child_id);
                            Err(err)
                        }
                    }
                }
                Err(err) => Err(err),
            }
        } else {
            // A new child inherits a same-engine lead's options inside delegate_then; clear every
            // key this selection does not name so only the resolved record's options reach the run.
            let delegate_options =
                selection_options_with_clears(&options, parent_thread.options.keys());
            let delegate_task = DelegateTask {
                prompt: worker_prompt,
                title: Some(format!("Crew @{}", bot_cfg.id)),
                engine: Some(provider.to_owned()),
                model: resolved_model.clone(),
                // Pass `Some("")` when `BotEffort::Default` is configured (`wanted.effort` is
                // `None`) so `delegation.rs` / `selection::merged` / `apply_selection` use the
                // engine/model default instead of inheriting the lead thread's effort.
                effort: Some(wanted.effort.clone().unwrap_or_default()),
                options: delegate_options,
                skill_profile: bot_cfg.skill_profile.clone(),
            };
            let before_start = |child: &Thread| -> CoreResult<()> {
                if !worker_native_files.is_empty() {
                    self.runs
                        .register_worker_files(&child.id, worker_native_files.clone());
                }
                let needs_mode = child
                    .lifecycle
                    .as_ref()
                    .is_none_or(|l| l.permission_mode != desired_mode);
                // A new child inherits the lead's model when the selection names none; clear it so
                // the engine default applies instead of a silent model change.
                let model_change = selection_model_change(&resolved_model, child.model.as_deref());
                if needs_mode || model_change.is_some() {
                    self.store.update_thread(
                        &child.id,
                        &UpdateThread {
                            permission_mode: needs_mode.then_some(desired_mode),
                            model: model_change,
                            ..Default::default()
                        },
                        "crew",
                    )?;
                }
                {
                    let mut reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.clear_last_launch_turns(&active_entry.task_id);
                    reg.insert_active_child(child.id.clone(), active_entry.clone());
                    reg.last_owned_paths_by_child
                        .insert(child.id.clone(), effective_owned_paths.clone());
                }
                self.crew.channels.sync_bot_executing(
                    thread_id,
                    bot_id,
                    &exec_snap,
                    &child.id,
                    worktree_path.clone(),
                    item.owned_paths.clone(),
                    Some(if active_entry.reports_subagents {
                        FlowSubagents::Reported
                    } else {
                        FlowSubagents::NotReported
                    }),
                );
                Ok(())
            };
            let created = match (
                bot_worktree.as_ref(),
                worktree_path.as_deref().or(target_checkout.as_deref()),
            ) {
                (Some(wt), _) => self.delegate_then_in_worktree(
                    thread_id,
                    &delegate_task,
                    "crew",
                    wt,
                    before_start,
                ),
                (None, Some(checkout)) => self.delegate_then_in_checkout(
                    thread_id,
                    &delegate_task,
                    "crew",
                    checkout,
                    before_start,
                ),
                (None, None) => self.delegate_then(thread_id, &delegate_task, "crew", before_start),
            };
            match created {
                Ok(child) => {
                    let mut reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.persistent_child
                        .insert((thread_id.to_owned(), bot_id.to_owned()), child.id.clone());
                    Ok(child.id)
                }
                Err(err) => {
                    let mut reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.active_by_child.retain(|_, v| v.task_id != item.task_id);
                    reg.active_run_fence_by_child
                        .retain(|_, fence| fence.task_id != item.task_id);
                    Err(err)
                }
            }
        };

        match &start_result {
            Ok(child) => {
                // The worker run was admitted for the message: delivery is acknowledged.
                let _ = self.store.ack_direct_bot_messages_for_task(
                    &item.task_id,
                    DirectBotMessageStatus::Delivered,
                    Some(child.as_str()),
                    None,
                );
            }
            Err(_) => {
                // The run admission failed; the message may or may not have reached the engine.
                let _ = self.store.ack_direct_bot_messages_for_task(
                    &item.task_id,
                    DirectBotMessageStatus::Uncertain,
                    None,
                    Some(orbyn_contracts::DIRECT_RUN_UNCONFIRMED_REASON),
                );
            }
        }
        if let Err(err) = start_result {
            self.crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .goal_proofs
                .remove(&item.task_id);
            let scrubbed = redact(&err.public_message());
            self.sync_session_plan_step_status(
                thread_id,
                &item.task_id,
                bot_id,
                "failed",
                None,
                false,
            );
            let mut should_rekick = false;
            let failed_snap = self
                .crew
                .bot_drain
                .fail_turn(thread_id, bot_id)
                .or_else(|_| {
                    self.crew
                        .bot_drain
                        .settle_interrupted_turn(thread_id, bot_id, true)
                });
            if let Ok(snap) = failed_snap {
                should_rekick = snap.state == BotSessionState::Queued
                    || !self
                        .crew
                        .bot_drain
                        .queued_sessions_for_project(project_id)
                        .is_empty();
                self.crew.channels.sync_bot_finished(
                    thread_id,
                    bot_id,
                    &snap,
                    "Failed".to_owned(),
                    None,
                    Some(scrubbed.clone()),
                );
            }
            self.crew
                .channels
                .mark_task_failed(thread_id, &item.task_id);
            let outcome_target = self.resolve_bot_outcome_target(
                thread_id,
                &item.origin,
                active_entry.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(
                &outcome_target,
                bot_id,
                &bot_cfg.name,
                bot_cfg.role,
                &item.task_id,
                None,
                worktree_path.as_deref(),
                "Failed",
                None,
                Some(&scrubbed),
                None,
                active_entry.batch_run_id.as_deref(),
            );
            self.record_cos_wake_outcome(
                &outcome_target,
                project_id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: bot_id.to_owned(),
                    bot_name: bot_cfg.name.clone(),
                    task_id: item.task_id.clone(),
                    status: "Failed".to_owned(),
                    summary: None,
                    error: Some(scrubbed),
                },
            );
            if should_rekick {
                self.kick_channel_drain(project_id.to_owned());
            }
        } else {
            self.sync_session_plan_step_status(
                thread_id,
                &item.task_id,
                bot_id,
                "in_progress",
                None,
                false,
            );
        }
    }
}

/// The model update a child thread needs so the resolved selection's model (or the engine default)
/// applies instead of the model it inherited from an earlier turn or the lead.
fn selection_model_change(selected: &Option<String>, current: Option<&str>) -> Option<String> {
    match (selected, current) {
        (Some(new), current) if current != Some(new.as_str()) => Some(new.clone()),
        (None, Some(current)) if !current.trim().is_empty() => Some(String::new()),
        _ => None,
    }
}

/// The resolved selection's options plus an empty value for each option the base map carries and
/// the selection does not, because `merge_options` removes a key set to an empty value.
fn selection_options_with_clears<'a>(
    selected: &BTreeMap<String, String>,
    inherited: impl Iterator<Item = &'a String>,
) -> BTreeMap<String, String> {
    let mut options = selected.clone();
    for key in inherited {
        if !options.contains_key(key) {
            options.insert(key.clone(), String::new());
        }
    }
    options
}
