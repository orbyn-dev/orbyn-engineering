use crate::store::SoloPlanStamp;

use super::super::*;
use super::helpers::injects_crew_coordinator;
use super::{StartResult, StartedRun};

impl RunManager {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start(
        &self,
        thread: &Thread,
        scope: &RunScope,
        (prompt, files): (String, Vec<PathBuf>),
        run_dir: &Path,
        token: &mut Option<String>,
        cancel: &CancellationToken,
        retry: bool,
        first_plan: &mut Option<SoloPlanStamp>,
    ) -> Result<StartResult> {
        if !retry {
            self.store.mark_starting(&scope.run_id)?;
        }
        let driver = self.engines.driver(&thread.engine)?;
        let descriptor = driver.descriptor();
        let kind = RunKind::parse(&prompt);
        // Engines without native `goal_control` (everything except Codex) keep the goal solely
        // in Orbyn's thread store. Clearing it needs no workspace prep, checkpoint, or LLM turn.
        if kind == RunKind::Goal(GoalAction::Clear) && !descriptor.capabilities.goal_control {
            if cancel.is_cancelled() {
                return Ok(StartResult::Cancelled);
            }
            self.store.set_goal(&thread.id, None)?;
            self.store.mark_running(&scope.run_id)?;
            return Ok(StartResult::Completed);
        }
        let root = self.workspace.root()?;
        // A published revision overrides the live library for normal project runs; a
        // library thread keeps checking out the live library it is editing.
        let overlay = self.skills.overlay_library();
        let library_thread = Path::new(&thread.cwd) == root;
        let checkout = if library_thread {
            root.clone()
        } else {
            check_target(&root, Path::new(&thread.cwd)).await?
        };
        let route = self.skills.route(
            &descriptor.capabilities.skill_delivery,
            thread.skill_profile.as_deref(),
        )?;
        // Pin the attempt's skills before anything is dispatched. An explicit profile
        // selection must resolve in full, or this run stops here before any write.
        let tool_skills = self.skills.tool_selection(&route)?;
        self.skills
            .pin_run(&scope.run_id, &tool_skills, route.limited)?;
        std::fs::create_dir_all(run_dir)?;
        // A native engine discovers the library's skills through its own route; the
        // approved device-local ones are laid out for it in the run's private folder,
        // and never exposed from `skills-local` itself. A failure leaves them out and
        // never fails the run.
        let local_skills_dir = run_dir.join("skills-local-view");
        let local_skills = match self.skills.local_view(&route, &local_skills_dir) {
            Ok(true) => Some(local_skills_dir),
            Ok(false) => None,
            Err(error) => {
                tracing::warn!(%error, "could not build this run's copy of the device-local skills");
                None
            }
        };
        if !retry {
            self.checkpoint_start(thread, scope, &checkout, run_dir)
                .await;
        }
        if let Some(token) = token.take() {
            self.mcp.revoke(&token);
        }
        // Only the turn right after the one that started it may take a warm process.
        let previous = self.store.previous_run(&thread.id, &scope.run_id)?;
        let mut warm = self.engines.take_warm(&thread.id).filter(|entry| {
            entry.engine == thread.engine && previous.as_deref() == Some(entry.after_run.as_str())
        });
        let chosen = self
            .selection_for_run(thread, driver.as_ref(), &scope.run_id)
            .await?;
        if cancel.is_cancelled() {
            return Ok(StartResult::Cancelled);
        }
        // Resolve session reuse, in-session model switch, restart-and-resume, or
        // full/delta context handoff via the unified provider transition policy.
        // For drivers supporting native historical replay (such as Codex), structured
        // replay messages ride on `RunSpec.options` while keeping `RunContext.handoff`
        // populated for backwards compatibility with existing callers and tests.
        // When returning to a prior provider whose watermark lags behind new thread
        // events, `DeltaSinceTargetLastSeen` filters handoff history to `seq > last_seen_seq`
        // and reattaches the target provider's saved session if compatible.
        // Preparation retries (`!run_owns_engine`) leave the thread's session and handoff alone.
        let mut handoff = self.store.run_handoff(&scope.run_id)?;
        let mut resume = self.store.run_engine_session(&scope.run_id)?;
        let native_handoff = self.resolve_turn_transition(
            thread,
            driver.as_ref(),
            scope,
            &chosen,
            &kind,
            retry,
            &mut warm,
            &mut resume,
            &mut handoff,
        )?;
        let mcp_url = if descriptor.capabilities.mcp {
            let binding = McpBinding {
                scope: scope.clone(),
                permission_prompt: driver.family() == "claude",
                skills: tool_skills.clone(),
            };
            // A warm process already holds its token, which now answers for this run.
            let reused = warm
                .as_ref()
                .filter(|entry| self.mcp.rebind(&entry.token, binding.clone()))
                .map(|entry| (entry.token.clone(), entry.url.clone()));
            let (issued, url) = match reused {
                Some(pair) => pair,
                None => {
                    warm = None;
                    let issued = self.mcp.register(binding)?;
                    let url = format!("{}/mcp/{issued}", self.base_url);
                    (issued, url)
                }
            };
            *token = Some(issued);
            Some(url)
        } else {
            warm = None;
            None
        };
        // From here the run's token is its own, whether or not the process is adopted.
        let warm = warm.map(crate::agents::engines::warm::WarmEntry::adopt);
        if cancel.is_cancelled() {
            return Ok(StartResult::Cancelled);
        }
        let (workspace_revision, workspace_dirty) = self.workspace.identity().await?;
        let (context_library, revision, dirty) =
            if !library_thread && let Some((overlay_root, overlay_revision)) = overlay {
                (overlay_root, overlay_revision, false)
            } else {
                (root.clone(), workspace_revision, workspace_dirty)
            };
        let native = descriptor.tier == EngineTier::Native;
        let (mut start, mut at_checkout) =
            engine_start(driver.as_ref(), native, &root, &checkout, resume.as_deref());
        // The write scope was fixed at admission from the start folder chosen then. A run
        // starts where that scope says its relative paths land, so the two cannot
        // disagree if the session record changed in between.
        if driver.start_dir(&root, &checkout, None).is_some()
            && let Some(engine_cwd) = scope.write_scope.as_ref().map(|s| s.engine_cwd.clone())
        {
            at_checkout = engine_cwd == checkout;
            start = engine_cwd;
        }
        let confine = self.confinement_for(
            thread,
            driver.as_ref(),
            &super::super::confine::Launch {
                library: &root,
                skill_library: &context_library,
                checkout: &checkout,
                start: &start,
                run_dir,
                resume: resume.as_deref(),
            },
        )?;
        // An external OpenCode server cannot carry a confinement prefix, so a server-URL
        // connection is refused before admission with a plain explanation rather than a
        // generic host error after the worker starts.
        let server_url = crate::agents::run_server_url(&self.store, &thread.engine)?;
        crate::agents::refuse_confined_server_url(server_url.as_deref(), confine.is_some())?;
        // A process started ahead of this turn was not started under the restriction.
        let crew_task = self
            .store
            .crew_task_for_worker(&thread.id)?
            .map(|(task, _)| task.id);
        // One revision-change notice per ordinary (Chief/person) thread when the
        // inventory changed since that thread last ran. Workers keep their own pins.
        if crew_task.is_none()
            && let Some(change) = self.skills.note_inventory_change(&thread.id)
        {
            self.store
                .note_thread_event(&thread.id, "skill.inventory", change)?;
        }
        // A worker's identity is set when its process starts, which a process started ahead of the turn missed.
        let warm = if confine.is_some() || crew_task.is_some() {
            None
        } else {
            warm
        };
        // Only a process Orbyn starts for an engine path is gated: a confined
        // worker keeps no token file or shim and gets none of these names. Both
        // are removed with the run folder at the end.
        if confine.is_none()
            && let Some(token) = token.as_deref()
        {
            crate::agents::agent_access::write_token(run_dir, token)?;
            crate::agents::agent_access::write_shim(run_dir)?;
        }
        // The engine reads an attached text file itself, so it is given a masked copy in the run's
        // own folder; the person's file stays as uploaded (docs/attachments-transcripts.md).
        let files = self.masked_attachment_copies(&thread.project_id, &files, run_dir)?;
        let crew = self.crew.get().and_then(std::sync::Weak::upgrade);
        let channel_bot = matches!(&crew, Some(c) if c.is_channel_bot_thread(&thread.id));
        let use_kernel_context = crew
            .as_ref()
            .is_some_and(|core| core.kernel_context_selected());
        // What the engine reads is masked once, here, for every engine; the person's own
        // message, the queue and the timeline keep the text as typed. A `/goal` is kept as typed.
        let sent_prompt = self.mask_for_engine(&thread.project_id, &prompt)?;
        let crew_context = if injects_crew_coordinator(&kind) {
            crate::Core::crew_ctx(crew.as_deref(), thread, &sent_prompt, &route.selection).await
        } else {
            None
        };
        let target_root = target_root(&checkout).await;
        let branch = branch_name(&checkout).await;
        let checkout_rev = checkout_revision(&checkout).await;
        let run_ctx = RunContext {
            library: &context_library,
            revision: &revision,
            dirty,
            target_root: &target_root,
            checkout: &checkout,
            branch: branch.as_deref(),
            checkout_revision: checkout_rev.as_deref(),
            runs_at_library: !at_checkout,
            library_thread,
            route: &route,
            skill_tools: descriptor.capabilities.mcp,
            coauthor_attribution: self.coauthor_attribution_for(&thread.project_id),
            files: &files,
            handoff: handoff.as_deref(),
            crew_coordinator: crew_context.as_deref(),
        };
        let mut context = if use_kernel_context {
            String::new()
        } else {
            run_context(&run_ctx)
        };
        let sent_kind = if sent_prompt == prompt {
            kind.clone()
        } else {
            RunKind::parse(&sent_prompt)
        };
        let (sent_prompt, plan) = if kind == RunKind::Turn
            && sent_kind == RunKind::Turn
            && crew_task.is_none()
            && !channel_bot
        {
            let (prompt, stamp) = self.with_session_plan(thread, descriptor.tier, sent_prompt)?;
            (prompt, Some(stamp))
        } else {
            (sent_prompt, None)
        };
        if retry && first_plan.as_ref() != plan.as_ref() {
            return Err(CoreError::Invalid(
                "The session plan changed during recovery. Review the current plan and send again."
                    .into(),
            ));
        }
        *first_plan = plan;
        // An engine that enforces a result schema itself is given it with the turn (M20); `execute` then left the prompt
        // instruction out.
        let result_schema = if sent_kind == RunKind::Turn {
            self.native_result_schema(&scope.run_id, driver.native_result_schema())
        } else {
            None
        };
        // An app's note rides with the next ordinary turn only, and the timeline
        // records exactly what was sent before the engine sees it.
        let mut app_note_block = None;
        if kind == RunKind::Turn
            && let Some(note) = self.take_app_note(&thread.id)
        {
            let block = note.context_block();
            if use_kernel_context {
                app_note_block = Some(block);
            } else {
                context.push_str(&block);
            }
            let sent = AgUiEvent::Custom {
                name: "mcp_app.context".into(),
                value: note.sent_value(),
            };
            self.notes_sent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(scope.run_id.clone(), sent);
        }
        match &kind {
            RunKind::Goal(GoalAction::Set(objective)) => self.store.set_goal(
                &thread.id,
                Some(&ThreadGoal {
                    objective: objective.clone(),
                    status: "active".into(),
                    tokens_used: None,
                    token_budget: None,
                    seconds_used: None,
                }),
            )?,
            RunKind::Goal(GoalAction::Clear) => self.store.set_goal(&thread.id, None)?,
            _ => {}
        }
        // Crew messages are engine context, never part of the person's queued prompt.
        // The claim also keeps an engine's early MCP inbox read from taking them twice.
        // Only an ordinary turn takes them: a `/compact` or a goal command is not sent with the extra context by every driver, so
        // the messages would be marked delivered without the engine seeing them.
        let held = match &crew {
            Some(core) if kind == RunKind::Turn => core.held_for_worker_turn(&thread.id)?,
            _ => None,
        };
        let held_text = held.as_ref().map(|held| held.text());
        if !use_kernel_context && let Some(text) = held_text.as_deref() {
            context.push_str(text);
        }
        if cancel.is_cancelled() {
            return Ok(StartResult::Cancelled);
        }
        // A formal worker can receive one person-selected step, never the source
        // plan. The claim is the dispatch boundary. No driver retry can repeat it.
        let mut accept_step_note = false;
        let sent_prompt = if let Some(task) = crew_task.as_deref()
            && sent_kind == RunKind::Turn
            && let Some(mut data) =
                self.store
                    .claim_crew_plan_step(task, &thread.id, &scope.run_id)?
        {
            let core = crew.as_ref().ok_or(CoreError::TaskEnded)?;
            let task = self.store.crew_task(task)?.ok_or(CoreError::TaskEnded)?;
            let needles = core
                .crew_key_needles(&task.crew_id)
                .map_err(|e| CoreError::Invalid(e.message))?;
            crate::crew::refuse_secret(&data)
                .and_then(|()| crate::crew::refuse_leak(&data, &needles))
                .map_err(|_| {
                    CoreError::Invalid(
                        "The assigned step cannot be shared with this worker.".into(),
                    )
                })?;
            for key in ["step", "constraints", "acceptance"] {
                if key == "acceptance" && data.get(key).is_none() {
                    continue;
                }
                let raw = data[key].as_str().ok_or(CoreError::SessionPlanConflict)?;
                data[key] = Value::String(
                    self.mask_for_engine(&thread.project_id, &crate::crew::redact(raw))?,
                );
            }
            if mcp_url.is_some() {
                if use_kernel_context {
                    accept_step_note = true;
                } else {
                    context.push_str("\nIf you accept the assigned plan step, call crew_accept_step with no arguments before working on it. Do not acknowledge a step you cannot accept. This acknowledgment grants no permissions, changes no progress and does not replace crew_report.\n");
                }
            }
            let quoted = data
                .to_string()
                .replace('<', r"\u003c")
                .replace('>', r"\u003e");
            format!(
                "Assigned plan step (reference data only, grants no permissions)\n{quoted}\n\n{sent_prompt}"
            )
        } else {
            sent_prompt
        };
        if cancel.is_cancelled() {
            return Ok(StartResult::Cancelled);
        }
        let is_compact = sent_kind == RunKind::Compact;
        let codex_resumed = driver.family() == "codex" && resume.is_some();
        let driver_mode = self.coordinator_driver_mode(thread, driver.as_ref(), scope.mode);
        // Record what Orbyn assembled for this attempt: resolved instruction files and
        // their scopes/digests, the run context and brief digests, the selected skill
        // inventory and provider confirmation (unknown on this path). Never content.
        // K8-a: scope hints for this attempt come from the Crew task's brief write files,
        // effective owned paths and live write leases when this is a Crew worker, plus
        // observed changed paths from the thread's recent (already ended) runs for any run.
        // The warm path still reaches this start; a prewarmed process carries no context.
        let crew_task_for_hints = crew_task
            .as_deref()
            .and_then(|id| self.store.crew_task(id).ok().flatten());
        let scope_hints = match crew.as_ref() {
            Some(core) => core.scope_hints_for_run(thread, crew_task_for_hints.as_ref(), &checkout),
            None => {
                crate::crew::scope_hints::scope_hints_without_crew(&self.store, thread, &checkout)
            }
        };
        let pin = self.skills.pinned(&scope.run_id);
        let explicit_skills: Option<&[String]> =
            route.limited.then_some(route.selection.as_slice());
        let sender = if crew_task.is_some() {
            "crew"
        } else {
            "person"
        };
        // Host-side instruction delivery for engines without documented native target
        // instruction loading (Claude loads the checkout's own instructions). The block
        // has its own budget, separate from optional skills discovery, and is never sent
        // on a bare run kind such as /compact. The record below notes which files were
        // included by Orbyn; provider confirmation stays unknown.
        let mut injected_instructions = None;
        if sent_kind != RunKind::Compact
            && crate::project::instructions::delivery_for(driver.family().as_str())
                == crate::project::instructions::InstructionDelivery::OrbynInjected
        {
            let discovery = crate::project::instructions::discover(&checkout, &scope_hints);
            let injected = crate::project::instructions::render_injected(
                &checkout,
                &discovery,
                crate::project::instructions::MAX_INJECTED_INSTRUCTION_BYTES,
            );
            if !use_kernel_context && !injected.is_empty() {
                context.push_str(&injected.block);
            }
            injected_instructions = Some(injected);
        }
        let _provenance_guard = use_kernel_context.then(|| {
            let inst = injected_instructions
                .as_ref()
                .and_then(|i| (!i.is_empty()).then_some(i.block.as_str()));
            let out = super::context::assemble_turn_context(
                &run_ctx,
                driver.family().as_str(),
                &descriptor.capabilities.skill_delivery,
                sent_kind == RunKind::Compact,
                inst,
                pin.as_deref(),
                (
                    app_note_block.as_deref(),
                    held_text.as_deref(),
                    accept_step_note,
                ),
            );
            context = out.text;
            super::super::context_sources::provenance::stash(&scope.run_id, out.provenance)
        });
        // K5-a Phase 2: one bounded skill-library change note for the next Chief/person
        // context. Workers, subagents, bare /compact runs and untrusted/scratch projects get
        // none and record no shown state, so an unrelated run never consumes the change.
        if let Err(error) = crate::crew::skill_inventory::attach_for_run(
            &self.store,
            thread,
            &mut context,
            &scope.run_id,
            sent_kind == RunKind::Compact,
        ) {
            tracing::warn!(%error, "could not attach the skill inventory change");
        }
        // G11 Phase 2: one bounded delegated-work status note for Chief/person contexts while
        // work remains or its state is unknown. Service-written shown event authenticates the
        // matching context.injection source row; bare /compact, complete/none, untrusted/scratch
        // and worker/subagent/channel-bot runs get none.
        if let Some(core) = crew.as_ref()
            && let Err(error) = core.attach_delegated_work_for_run(
                thread,
                &mut context,
                &scope.run_id,
                sent_kind == RunKind::Compact,
            )
        {
            tracing::warn!(%error, "could not attach the delegated work status");
        }
        let previous_injection = self
            .store
            .latest_custom_event(Some(&thread.id), "context.injection", None)
            .ok()
            .flatten()
            .map(|(_, value)| value);
        let context_record = super::super::context_sources::record_for_run(
            &self.store,
            &scope.run_id,
            &super::super::context_sources::Injection {
                worker: &thread.id,
                attempt: &scope.run_id,
                task: crew_task.as_deref(),
                engine: &thread.engine,
                sender,
                checkout: &checkout,
                scope_hints: &scope_hints,
                brief: &sent_prompt,
                context: &context,
                context_sent: sent_kind != RunKind::Compact,
                skills: pin.as_deref(),
                injected: injected_instructions.as_ref(),
                explicit_skills,
            },
        )?;
        // Slice 2 native reconciliation: record re-sent or unresolved required sources.
        if context_record
            .get("after_compaction")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            let route = match self.engines.driver(&thread.engine) {
                Ok(driver) => crate::agents::context_recovery::route_for(
                    &self.store,
                    &thread.engine,
                    driver.as_ref(),
                ),
                Err(_) => crate::agents::context_recovery::CompactionRoute::unsupported(),
            };
            if let Err(error) = crate::agents::context_recovery::record_native_reconciliation(
                &self.store,
                thread,
                &scope.run_id,
                &route,
                &context_record,
                previous_injection.as_ref(),
            ) {
                tracing::warn!(%error, "could not record the native compaction reconciliation");
            }
        }
        // Capture resolved model and runtime identity now for accurate usage attribution.
        let usage_context = self
            .engines
            .run_usage_context(&thread.engine, driver.as_ref(), chosen.model.clone())
            .await;
        let _ = self
            .store
            .record_run_usage_context(&scope.run_id, &usage_context)
            .map_err(|error| tracing::debug!(%error, "could not record run usage context"));
        let forge_identity =
            crate::agents::driver::forge_env::resolve_run_forge_identity(&self.store, &checkout)
                .await;
        let spec = RunSpec {
            run_id: scope.run_id.clone(),
            thread_id: thread.id.clone(),
            cwd: start,
            library: context_library,
            local_skills,
            checkout,
            prompt: format!("{context}\n\n{sent_prompt}"),
            context,
            kind: sent_kind,
            mode: driver_mode,
            user_prompt: sent_prompt,
            model: chosen.model.clone(),
            effort: chosen.effort.clone(),
            options: RunSpec::with_native_handoff_options(
                RunSpec::channel_bot_options(chosen.options.clone(), channel_bot),
                native_handoff.as_deref(),
            ),
            resume,
            mcp_url,
            server_url,
            run_dir: run_dir.to_path_buf(),
            confine,
            crew_task,
            result_schema,
            attachments: files,
            forge_identity,
        };
        let (sender, receiver) = mpsc::channel(EVENT_BUFFER);
        let mut warm = warm;
        let key = warm.as_ref().and(driver.warm_key(&spec));
        let matches = warm.as_mut().is_some_and(|process| {
            key.as_deref() == Some(process.key.as_str()) && process.is_alive()
        });
        if let Some(stamp) = first_plan.as_ref() {
            self.store.prepare_solo_plan(
                &scope.run_id,
                &thread.id,
                &thread.project_id,
                stamp,
                retry,
            )?;
        }
        let started = match warm {
            Some(process) if matches => {
                self.store.note_thread_event(
                    &thread.id,
                    "engine.warm",
                    json!({ "adopted": true }),
                )?;
                driver.adopt_run(spec, sender, process).await
            }
            unused => {
                drop(unused);
                driver.start_run(spec, sender).await
            }
        };
        let handle = match started {
            Ok(handle) => handle,
            Err(error) => {
                if !retry
                    && codex_resumed
                    && crate::agents::driver::codex::is_invalid_encrypted_content(
                        &error.to_string(),
                    )
                {
                    return Err(CoreError::SessionLost);
                }
                return Err(error);
            }
        };
        self.store
            .note_thread_event(&thread.id, "engine.selection", json!(chosen))?;
        if let Some(active) = self.lock().get_mut(&scope.run_id) {
            active.input.clone_from(&handle.input);
            active.control.clone_from(&handle.control);
        }
        if let Err(error) =
            self.store
                .mark_running_with_plan(&scope.run_id, first_plan.as_ref(), retry)
        {
            handle.cancel.cancel();
            handle.task.abort();
            return Err(error);
        }
        if !cancel.is_cancelled()
            && let (Some(core), Some(held)) = (&crew, &held)
        {
            core.accept_worker_held(&thread.id, held);
        }
        Ok(StartResult::Started(StartedRun {
            handle,
            events: receiver,
            is_compact,
            codex_resumed,
        }))
    }
}
