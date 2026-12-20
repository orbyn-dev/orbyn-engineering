use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    CREW_MAX_DEPTH, CrewError, CrewWorkMode, DelegationOrigin, ErrorCode, ProjectCrewProfileState,
};
use serde_json::{Value, json};

use super::{is_chief_bot, parallel};
use crate::app::Core;
use crate::crew::DELEGATE_TOOL;
use crate::crew::autopilot::validate_channel_owned_path;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::{DirectCaller, bot_matches_identifier};
use crate::crew::dispatch_intent::{self, CandidateWork, DispatchKeyInputs};
use crate::crew::guard::refuse_secret;
use crate::crew::lifecycle;
use crate::crew::profile::ProjectCrewStore;
use crate::crew::tool::invalid;
use crate::crew::worktree::resolve_nested_target_repo;
use crate::tools::mcp::McpBinding;
use crate::util::{new_id, unix_now};

/// Internal knobs for Core-owned delegation (Counterexamples repair and verification).
#[derive(Clone, Debug, Default)]
pub(crate) struct CrewDelegateOptions {
    /// Use this task id instead of generating one, so a caller can record the finding link
    /// before queueing and roll the finding back if queueing fails.
    pub task_id: Option<String>,
    /// A background task has no Chief turn to wake: no wake batch is registered and no Chief
    /// session-plan step is written for it.
    pub background: bool,
}

impl Core {
    /// Implements the `crew_delegate` MCP tool for Chief of Staff (`depth = 0`) and bounded
    /// Task Lead bots (`depth = 0 -> 1`), enforcing `StrictDepthOne` and `NoSilentModelSwap`.
    pub(crate) async fn crew_delegate_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> std::result::Result<Value, CrewError> {
        self.crew_delegate_tool_with_options(binding, args, CrewDelegateOptions::default())
            .await
    }

    pub(crate) async fn crew_delegate_tool_with_options(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
        options: CrewDelegateOptions,
    ) -> std::result::Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, DELEGATE_TOOL));
        }
        refuse_secret(args)?;
        if args.get("action").is_some() {
            return self.handle_goal_action(binding, args).await;
        }

        let Some(fields) = args.as_object() else {
            return Err(invalid("arguments: an object"));
        };
        if let Some(extra) = fields.keys().find(|k| {
            ![
                "bot",
                "prompt",
                "owned_paths",
                "parallel",
                "target_repo",
                "history",
                "goal_id",
                "step_id",
                "reason",
                "dispatch_key",
            ]
            .contains(&k.as_str())
        }) {
            return Err(invalid(format!(
                "{extra}: not an argument of crew_delegate"
            )));
        }
        let parallel = match fields.get("parallel") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(invalid("parallel: must be a boolean")),
        };
        let bot_arg = fields
            .get("bot")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("bot: required non-empty string"))?;
        let prompt = fields
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("prompt: required non-empty string"))?;
        // Optional finished turns of the parent conversation, captured at dispatch.
        let history_selection =
            crate::crew::history_boundary::parse_selection(fields.get("history"))
                .map_err(|error| invalid(error.public_message()))?;
        let owned_paths: Vec<String> = match fields.get("owned_paths") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    let s = v
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            invalid("owned_paths: every entry must be a non-empty string")
                        })?;
                    validate_channel_owned_path(s).map_err(invalid)?;
                    Ok(s.to_owned())
                })
                .collect::<std::result::Result<Vec<String>, _>>()?,
            Some(_) => return Err(invalid("owned_paths: must be an array of strings")),
        };
        let target_repo: Option<String> = match fields.get("target_repo") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(invalid("target_repo: must be a non-empty string"));
                }
                Some(trimmed.to_owned())
            }
            Some(_) => return Err(invalid("target_repo: must be a string")),
        };

        if let Ok(Some((task, _))) = self.store.crew_task_for_worker(&binding.scope.thread_id) {
            return Err(if lifecycle::is_final(&task.state) {
                CrewError::new(ErrorCode::RunEnded, "this run has ended")
            } else {
                CrewError::new(
                    ErrorCode::DepthExceeded,
                    "StrictDepthOne: a Crew worker cannot delegate further",
                )
            });
        }

        let caller_active = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child.get(&binding.scope.thread_id).cloned()
        };
        let (target_parent_thread_id, caller_bot_id, caller_child_thread_id, next_depth) =
            if let Some(active) = caller_active {
                if active.depth >= CREW_MAX_DEPTH || parallel::temporary(&active.task_id) {
                    return Err(CrewError::new(
                        ErrorCode::DepthExceeded,
                        format!(
                            "StrictDepthOne: sub-worker at depth {} cannot delegate further (max_depth = {CREW_MAX_DEPTH})",
                            active.depth
                        ),
                    ));
                }
                (
                    active.parent_thread_id,
                    Some(active.bot_id),
                    Some(binding.scope.thread_id.clone()),
                    active.depth + 1,
                )
            } else if self.is_channel_bot_thread(&binding.scope.thread_id) {
                return Err(CrewError::new(
                    ErrorCode::DepthExceeded,
                    "StrictDepthOne: channel bot thread has no active delegation context",
                ));
            } else {
                (binding.scope.thread_id.clone(), None, None, 0)
            };

        let thread = self
            .store
            .thread(&target_parent_thread_id)
            .map_err(|e| invalid(e.public_message()))?;
        let project = self
            .store
            .project(&thread.project_id)
            .map_err(|e| invalid(e.public_message()))?;
        if !project.trusted {
            return Err(invalid("project folder is not trusted"));
        }
        let history =
            crate::crew::history_boundary::capture(&self.store, &thread, &history_selection)
                .map_err(|error| invalid(error.public_message()))?;
        let prompt_with_history = crate::crew::history_boundary::with_history(prompt, &history);

        if let Some(ref tr) = target_repo {
            self.resolve_verified_nested_target_repo(&thread.project_id, tr, &owned_paths)
                .await
                .map_err(invalid)?;
        }

        let statuses = self.engines.statuses(false).await.unwrap_or_default();
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let stored = crew_store
            .profile(&thread.project_id)
            .map_err(|e| invalid(e.public_message()))?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = crew_store
            .profile_with_staleness_and_models(&thread.project_id, &statuses, &models, &custom)
            .map_err(|e| invalid(e.public_message()))?;
        if profile.state != ProjectCrewProfileState::Ready {
            let detail = if profile.stale_reasons.is_empty() {
                format!("state is {:?}", profile.state)
            } else {
                profile.stale_reasons.join("; ")
            };
            return Err(invalid(format!(
                "Project Crew profile is not Ready ({detail}); configure it in Project Crew Setup."
            )));
        }
        if self.is_solo_thread(&thread) {
            return Err(invalid(
                "Crew delegation is disabled in Solo mode. Switch this thread to Team mode to delegate.",
            ));
        }

        if bot_arg.eq_ignore_ascii_case("chief") {
            return Err(invalid(
                "Chief of Staff is the parent coordinator thread and cannot be spawned via crew_delegate; handle coordination directly or delegate to an enabled specialist bot",
            ));
        }

        let bot_cfg = profile
            .roster
            .iter()
            .find(|b| b.enabled && !is_chief_bot(b) && bot_matches_identifier(b, bot_arg))
            .ok_or_else(|| {
                if profile.roster.iter().any(|b| {
                    is_chief_bot(b)
                        && (b.id.eq_ignore_ascii_case(bot_arg)
                            || b.name.eq_ignore_ascii_case(bot_arg))
                }) {
                    return invalid(
                        "Chief of Staff is the parent coordinator thread and cannot be spawned via crew_delegate; handle coordination directly or delegate to an enabled specialist bot",
                    );
                }
                let enabled: Vec<&str> = profile
                    .roster
                    .iter()
                    .filter(|b| b.enabled && !is_chief_bot(b))
                    .map(|b| b.id.as_str())
                    .collect();
                if enabled.is_empty() {
                    invalid(format!(
                        "no enabled Crew bot matching '{bot_arg}' (no specialist bots are currently enabled)"
                    ))
                } else {
                    invalid(format!(
                        "no enabled Crew bot matching '{bot_arg}' (enabled bot ids: {})",
                        enabled.join(", ")
                    ))
                }
            })?;

        if caller_bot_id.as_deref() == Some(bot_cfg.id.as_str()) {
            return Err(invalid("a running Crew bot cannot delegate to itself"));
        }

        self.check_bot_provider_available(&bot_cfg.name, &bot_cfg.provider, &statuses)
            .map_err(invalid)?;

        let (origin, batch_run_id, wake_thread_id) = match caller_bot_id {
            Some(bot_id) => {
                let caller_thread = caller_child_thread_id
                    .clone()
                    .unwrap_or_else(|| binding.scope.thread_id.clone());
                (
                    DelegationOrigin::Bot { bot_id },
                    Some(binding.scope.run_id.clone()),
                    caller_thread,
                )
            }
            None => (
                DelegationOrigin::ChiefOfStaff,
                Some(binding.scope.run_id.clone()),
                target_parent_thread_id.clone(),
            ),
        };
        // A background task is not part of a Chief wake batch; registering a synthetic run id
        // would leave a batch that no Chief run ever flushes.
        let batch_run_id = if options.background {
            None
        } else {
            batch_run_id
        };

        if parallel {
            if next_depth != 0
                || self.ready_team_profile_for_thread(&thread).is_none()
                || thread
                    .lifecycle
                    .as_ref()
                    .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
                || thread
                    .active_run
                    .as_ref()
                    .is_none_or(|r| r.id != binding.scope.run_id)
                || profile.work_mode != CrewWorkMode::Parallel
            {
                return Err(invalid(
                    "Only the active Team lead can request parallel Builders in Parallel work mode.",
                ));
            }
            if !parallel::eligible(bot_cfg)
                || !self.config.crew_writer_worktrees
                || target_repo.is_some()
                || resolve_nested_target_repo(Path::new(&project.path), &owned_paths).is_some()
                || BotDrainScheduler::is_unscoped_write_lease(&owned_paths)
            {
                return Err(invalid(
                    "Use parallel=true only for an isolated Builder with specific owned_paths in the current Git project.",
                ));
            }
        }
        // No await between slot selection and insertion. Concurrent tool calls must
        // see each other's queued identities before they claim a goal step.
        let dispatch_key = dispatch_intent::parse_dispatch_key(args)?;
        let dispatch_guard = self
            .crew
            .bot_drain
            .dispatch_guard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let requested_bot = bot_cfg;
        let goal_id_arg = fields
            .get("goal_id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let step_id_arg = fields
            .get("step_id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let allocated = if parallel {
            parallel::allocate(
                &self.crew.bot_drain,
                &profile,
                &thread.id,
                bot_cfg,
                &owned_paths,
            )
        } else {
            None
        };
        let task_id = if parallel {
            parallel::task_id(allocated.is_some())
        } else {
            options
                .task_id
                .clone()
                .unwrap_or_else(|| format!("task-{}", new_id()))
        };
        let bot_cfg = allocated.as_ref().unwrap_or(bot_cfg);
        let candidate = CandidateWork::new(
            &target_parent_thread_id,
            requested_bot,
            &prompt_with_history,
            &owned_paths,
            target_repo.as_deref(),
            parallel,
        );
        let goal_revision = match goal_id_arg {
            Some(goal_id) => {
                dispatch_intent::current_goal_revision(self.as_ref(), &thread.id, goal_id)?
            }
            None => None,
        };
        let key = dispatch_intent::dispatch_intent_key(&DispatchKeyInputs {
            project_id: &project.id,
            thread_id: &target_parent_thread_id,
            goal_id: goal_id_arg,
            goal_revision: goal_revision.as_deref(),
            step_id: step_id_arg,
            bot: requested_bot,
            prompt,
            owned_paths: &owned_paths,
            parallel,
            target_repo: target_repo.as_deref(),
            history_run_ids: &history_selection,
            run_id: &binding.scope.run_id,
            dispatch_key: dispatch_key.as_deref(),
        });
        let now = unix_now();
        let reservation = self
            .store
            .reserve_crew_dispatch(
                &key,
                &project.id,
                &target_parent_thread_id,
                &task_id,
                goal_id_arg,
                step_id_arg,
                &requested_bot.id,
                now,
            )
            .map_err(|error| {
                tracing::warn!(%error, "could not reserve Crew dispatch intent");
                dispatch_intent::dispatch_store_unavailable()
            })?;
        if let Some(response) = dispatch_intent::existing_or_recover_dispatch(
            self.as_ref(),
            &key,
            &task_id,
            &project.id,
            &target_parent_thread_id,
            goal_id_arg,
            step_id_arg,
            &requested_bot.id,
            now,
            reservation,
            &candidate,
        )? {
            return Ok(response);
        }
        let goal_step = match self.claim_goal_dispatch(binding, args, &thread, bot_cfg, &task_id) {
            Ok(goal_step) => goal_step,
            Err(error) => {
                dispatch_intent::release_dispatch(self.as_ref(), &key, &task_id);
                return Err(error);
            }
        };
        let overlap = dispatch_intent::dispatch_overlap_warnings(
            self.as_ref(),
            &project.id,
            &candidate,
            None,
        );
        // Register before enqueuing into BotDrainScheduler so an in-flight drain pass that
        // immediately settles or fails this task never races ahead of wake registration.
        {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(ref tr) = target_repo {
                reg.task_target_repo.insert(task_id.clone(), tr.clone());
            }
            if let Some(ref caller_child) = caller_child_thread_id {
                reg.helper_caller_by_task
                    .insert(task_id.clone(), caller_child.clone());
            }
            if let Some(ref batch_id) = batch_run_id {
                reg.wake
                    .register_delegation(&wake_thread_id, batch_id, &task_id);
            }
        }
        if batch_run_id.is_some() {
            self.persist_crew_wake_state();
        }
        let auto_wake = batch_run_id.is_some();

        self.runs.ensure_crew_bound(self);
        let caller = caller_child_thread_id.as_ref().and_then(|_| {
            DirectCaller::authenticated(self, binding, &target_parent_thread_id, &profile, bot_arg)
        });
        let is_cos_origin = matches!(origin, DelegationOrigin::ChiefOfStaff);
        let (task_id, snap, _) = match self
            .crew
            .channels
            .dispatch_bot_delegation_with_id_preserving_pause(
                task_id.clone(),
                &target_parent_thread_id,
                &profile,
                bot_cfg,
                &prompt_with_history,
                owned_paths,
                next_depth,
                origin,
                batch_run_id,
                goal_step,
                caller,
            ) {
            Ok(dispatched) => dispatched,
            Err(err) => {
                {
                    let mut reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.task_target_repo.remove(&task_id);
                    reg.helper_caller_by_task.remove(&task_id);
                    reg.wake.unregister_task(&wake_thread_id, &task_id);
                }
                if auto_wake {
                    self.persist_crew_wake_state();
                }
                if goal_step {
                    self.record_goal_outcome(
                        &target_parent_thread_id,
                        &task_id,
                        "failed",
                        Some(&err.public_message()),
                    );
                    self.crew.channels.notify_goal(&target_parent_thread_id);
                }
                dispatch_intent::release_dispatch(self.as_ref(), &key, &task_id);
                return Err(invalid(err.public_message()));
            }
        };
        drop(dispatch_guard);
        if is_cos_origin && !options.background {
            self.sync_session_plan_on_delegate(
                &thread,
                &task_id,
                fields.get("step_id").and_then(Value::as_str),
                &bot_cfg.id,
                prompt,
                goal_step,
            );
        }
        self.kick_channel_drain(thread.project_id.clone());

        let next_step = if goal_step {
            "Dispatch any other independent ready steps now. End this turn once the batch is queued. Wait for the consolidated result without polling."
        } else if auto_wake {
            "Dispatch any other independent ready tasks now. Orbyn will automatically wake you in a follow-up turn with <crew-bot-results> once all bots delegated in this turn settle. Briefly tell the user what you delegated and end this turn; do NOT poll with orbyn_thread_wait."
        } else {
            "Delegated helper task queued."
        };

        Ok(json!({
            "dispatched": true,
            "existing": false,
            "task_id": task_id,
            "thread_id": target_parent_thread_id,
            "bot_id": bot_cfg.id,
            "bot_name": bot_cfg.name,
            "state": snap.state,
            "depth": next_depth,
            "auto_wake": auto_wake,
            "overlap": overlap,
            "next_step": next_step,
        }))
    }
}
