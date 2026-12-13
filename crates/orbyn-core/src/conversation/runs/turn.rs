use super::*;
use orbyn_contracts::ThreadUsage;

struct StartedRun {
    handle: RunHandle,
    events: mpsc::Receiver<EngineEvent>,
    is_compact: bool,
    codex_resumed: bool,
}

enum StartResult {
    Started(StartedRun),
    Completed,
    Cancelled,
}

/// One tool call currently executing inside a run, tracked from `ToolCallStart`
/// until its `ToolCallResult` arrives.
struct InFlightTool {
    name: String,
    started_at: tokio::time::Instant,
}

/// Tracks tool calls that have started and not yet returned a `ToolCallResult`.
/// `ToolCallEnd` is intentionally not treated as completion because Claude emits
/// it as soon as tool arguments finish streaming, before execution begins.
#[derive(Default)]
struct InFlightTools {
    tools: HashMap<String, InFlightTool>,
}

impl InFlightTools {
    fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    fn observe(&mut self, event: &AgUiEvent, own_turn: bool, now: tokio::time::Instant) {
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } if own_turn => {
                self.tools
                    .entry(tool_call_id.clone())
                    .or_insert_with(|| InFlightTool {
                        name: tool_call_name.clone(),
                        started_at: now,
                    });
            }
            AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                self.tools.remove(tool_call_id);
            }
            _ => {}
        }
    }

    fn oldest(&self) -> Option<(&str, &InFlightTool)> {
        self.tools
            .iter()
            .min_by(|(id_a, tool_a), (id_b, tool_b)| {
                tool_a
                    .started_at
                    .cmp(&tool_b.started_at)
                    .then_with(|| id_a.cmp(id_b))
            })
            .map(|(id, tool)| (id.as_str(), tool))
    }

    fn oldest_started_at(&self) -> Option<tokio::time::Instant> {
        self.oldest().map(|(_, tool)| tool.started_at)
    }

    fn heartbeat_event(&self, now: tokio::time::Instant) -> AgUiEvent {
        let mut entries: Vec<(&str, &InFlightTool)> = self
            .tools
            .iter()
            .map(|(id, tool)| (id.as_str(), tool))
            .collect();
        entries.sort_by(|(id_a, tool_a), (id_b, tool_b)| {
            tool_a
                .started_at
                .cmp(&tool_b.started_at)
                .then_with(|| id_a.cmp(id_b))
        });
        let elapsed_secs = entries.first().map_or(0, |(_, tool)| {
            now.saturating_duration_since(tool.started_at).as_secs()
        });
        let tools: Vec<&str> = entries.iter().map(|(_, tool)| tool.name.as_str()).collect();
        AgUiEvent::Custom {
            name: "tool.heartbeat".into(),
            value: json!({
                "in_flight": entries.len(),
                "elapsed_secs": elapsed_secs,
                "tools": tools,
            }),
        }
    }

    fn stalled_message(&self) -> String {
        match self
            .oldest()
            .map(|(_, tool)| tool.name.trim())
            .filter(|name| !name.is_empty())
        {
            Some(name) => format!(
                "This delegated run stopped responding while running `{name}`, so it was ended."
            ),
            None => "This delegated run stopped responding, so it was ended.".into(),
        }
    }
}

/// Tracks genuinely held human approvals and questions for one run, so a channel
/// bot enters `WaitingApproval` only while at least one human decision is pending
/// and exits as soon as the last one resolves.
#[derive(Clone)]
struct HumanWaitTracker {
    crew: Option<Arc<crate::app::Core>>,
    thread_id: String,
    pending: Arc<Mutex<usize>>,
}

impl HumanWaitTracker {
    fn new(crew: Option<Arc<crate::app::Core>>, thread_id: String) -> Self {
        Self {
            crew,
            thread_id,
            pending: Arc::new(Mutex::new(0)),
        }
    }

    fn observe(&self, waiting: bool) {
        let Some(core) = &self.crew else {
            return;
        };
        let mut count = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if waiting {
            let was = *count;
            *count += 1;
            if was == 0 {
                core.crew_channel_observe_approval(&self.thread_id, true);
            }
        } else {
            *count = count.saturating_sub(1);
            if *count == 0 {
                core.crew_channel_observe_approval(&self.thread_id, false);
            }
        }
    }
}

impl RunManager {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn attempt(
        &self,
        thread: &Thread,
        scope: &RunScope,
        message: (String, Vec<PathBuf>),
        run_dir: &Path,
        token: &mut Option<String>,
        stops: &Stops,
        retry: bool,
    ) -> EngineOutcome {
        // A slash command or a goal may have nothing to say; an ordinary message must get an answer.
        // A Crew lead or worker, or a delegated run is judged by what it leaves behind, not by what it says. The one exception is the
        // worker of a background crew's run: nobody reads its turn live, so a turn that produced nothing ends the run as an engine
        // error and is never taken for success (docs/engine-run-contract.md).
        // The lead's thread is also the person's own chat. Only a note Crew queued there — a task's result, a review, a start it
        // refused — is judged by the lead's work; a turn the person started still fails as "No reply", because the person is
        // talking to it directly (docs/engine-run-contract.md rule 3).
        // A slash command expands into work of its own or answers locally.
        let is_team_channel_parent = self
            .crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|core| core.is_crew_channel_parent_thread(thread));
        let judged_by_work = thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"))
            || ((self.store.is_crew_thread(&thread.id).unwrap_or(true) || is_team_channel_parent)
                && self.store.run_is_crew_note(&scope.run_id).unwrap_or(true));
        let expects_reply = RunKind::parse(&message.0) == RunKind::Turn
            && !message.0.trim_start().starts_with('/')
            && (!judged_by_work || self.store.is_background_worker(&thread.id).unwrap_or(true));
        match self
            .start(thread, scope, message, run_dir, token, &stops.cancel, retry)
            .await
        {
            Ok(StartResult::Started(started)) => {
                let outcome = self
                    .pump(
                        thread,
                        scope,
                        started.handle,
                        started.events,
                        stops,
                        expects_reply,
                        started.is_compact,
                    )
                    .await;
                if !retry && started.codex_resumed {
                    let is_encrypted_error = match &outcome {
                        EngineOutcome::Failed(msg) => {
                            crate::agents::driver::codex::is_invalid_encrypted_content(msg)
                        }
                        EngineOutcome::FailedWith(crate::agents::driver::Failure {
                            message,
                            ..
                        }) => crate::agents::driver::codex::is_invalid_encrypted_content(message),
                        _ => false,
                    };
                    if is_encrypted_error {
                        return EngineOutcome::SessionLost;
                    }
                }
                outcome
            }
            Ok(StartResult::Completed) => EngineOutcome::Completed,
            Ok(StartResult::Cancelled) => EngineOutcome::Cancelled,
            Err(CoreError::RunClosed | CoreError::StaleOwner) => EngineOutcome::Cancelled,
            Err(CoreError::SessionLost) => EngineOutcome::SessionLost,
            Err(error) => EngineOutcome::Failed(error.public_message()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        thread: &Thread,
        scope: &RunScope,
        (prompt, files): (String, Vec<PathBuf>),
        run_dir: &Path,
        token: &mut Option<String>,
        cancel: &CancellationToken,
        retry: bool,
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
        let mut handoff = self.store.run_handoff(&scope.run_id)?;
        let mut resume = self.store.run_engine_session(&scope.run_id)?;
        if !retry
            && kind == RunKind::Turn
            && driver.family() == "codex"
            && resume.is_some()
            && let Some(previous_model) = self.store.last_session_model(&thread.id)?
            && selection::explicit_model(previous_model.as_deref())
                != selection::explicit_model(chosen.model.as_deref())
            && self.store.run_owns_engine(&scope.run_id)?
        {
            let rotated = self.reset_session_with_handoff(
                thread,
                &scope.run_id,
                "engine.session_rotated",
                json!({
                    "reason": "model_changed",
                    "from": previous_model,
                    "to": chosen.model,
                }),
            )?;
            warm = None;
            resume = None;
            handoff = Some(rotated);
        }
        let mcp_url = if descriptor.capabilities.mcp {
            let binding = McpBinding {
                scope: scope.clone(),
                permission_prompt: driver.family() == "claude",
                skills: self.skills.tool_selection(&route)?,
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
        let (revision, dirty) = self.workspace.identity().await?;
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
            &super::confine::Launch {
                library: &root,
                checkout: &checkout,
                start: &start,
                run_dir,
                resume: resume.as_deref(),
            },
        )?;
        // A process started ahead of this turn was not started under the restriction.
        let crew_task = self
            .store
            .crew_task_for_worker(&thread.id)?
            .map(|(task, _)| task.id);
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
        let crew_coordinator = if injects_crew_coordinator(&kind) {
            crew.as_ref()
                .and_then(|core| core.chief_of_staff_context(thread))
        } else {
            None
        };
        let mut context = run_context(&RunContext {
            library: &root,
            revision: &revision,
            dirty,
            target_root: &target_root(&checkout).await,
            checkout: &checkout,
            branch: branch_name(&checkout).await.as_deref(),
            checkout_revision: checkout_revision(&checkout).await.as_deref(),
            runs_at_library: !at_checkout,
            library_thread,
            route: &route,
            skill_tools: descriptor.capabilities.mcp,
            files: &files,
            handoff: handoff.as_deref(),
            crew_coordinator: crew_coordinator.as_deref(),
        });
        // What the engine reads is masked once, here, for every engine; the person's own
        // message, the queue and the timeline keep the text as typed. A `/goal` is kept as typed.
        let sent_prompt = self.mask_for_engine(&thread.project_id, &prompt)?;
        let sent_kind = if sent_prompt == prompt {
            kind.clone()
        } else {
            RunKind::parse(&sent_prompt)
        };
        // An engine that enforces a result schema itself is given it with the turn (M20); `execute` then left the prompt
        // instruction out.
        let result_schema = if sent_kind == RunKind::Turn {
            self.native_result_schema(&scope.run_id, driver.native_result_schema())
        } else {
            None
        };
        // An app's note rides with the next ordinary turn only, and the timeline
        // records exactly what was sent before the engine sees it.
        if kind == RunKind::Turn
            && let Some(note) = self.take_app_note(&thread.id)
        {
            context.push_str(&note.context_block());
            let sent = AgUiEvent::Custom {
                name: "mcp_app.context".into(),
                value: serde_json::json!({ "server": note.server, "text": note.text }),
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
        if let Some(held) = &held {
            context.push_str(&held.text());
        }
        if cancel.is_cancelled() {
            return Ok(StartResult::Cancelled);
        }
        let is_compact = sent_kind == RunKind::Compact;
        let codex_resumed = driver.family() == "codex" && resume.is_some();
        let driver_mode = self.coordinator_driver_mode(thread, driver.as_ref(), scope.mode);
        let spec = RunSpec {
            run_id: scope.run_id.clone(),
            thread_id: thread.id.clone(),
            cwd: start,
            library: root,
            local_skills,
            checkout,
            prompt: format!("{context}\n\n{sent_prompt}"),
            context,
            kind: sent_kind,
            mode: driver_mode,
            user_prompt: sent_prompt,
            model: chosen.model.clone(),
            effort: chosen.effort.clone(),
            options: chosen.options.clone(),
            resume,
            mcp_url,
            run_dir: run_dir.to_path_buf(),
            confine,
            crew_task,
            result_schema,
            attachments: files,
        };
        let (sender, receiver) = mpsc::channel(EVENT_BUFFER);
        let mut warm = warm;
        let key = warm.as_ref().and(driver.warm_key(&spec));
        let matches = warm.as_mut().is_some_and(|process| {
            key.as_deref() == Some(process.key.as_str()) && process.is_alive()
        });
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
        if let Err(error) = self.store.mark_running(&scope.run_id) {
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

    /// The selection this run goes out with, checked against the engine's current
    /// list: admission may have had none to hand, and a queued message can outlive
    /// a model. Nothing is asked of the engine when there is nothing to check.
    async fn selection_for_run(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        run: &str,
    ) -> Result<ModelSelection> {
        let chosen = selection::of_thread(thread);
        let keeps = driver.keeps_turn_overrides();
        if !keeps && selection::is_empty(&chosen) {
            return Ok(chosen);
        }
        let catalog = self.engines.models(&thread.engine, false).await?;
        let is_crew_worker = self
            .crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|core| core.is_crew_worker_thread(&thread.id));
        let chosen = if self.store.is_preparation_retry(run)? {
            crate::project::project_setup::check_captured_selection(
                &self.store,
                &thread.engine,
                &chosen,
                &catalog,
            )?;
            chosen
        } else if is_crew_worker {
            chosen
        } else {
            self.fall_back_if_gone(thread, chosen, &catalog)?
        };
        selection::check(&catalog, &chosen)?;
        Ok(if keeps {
            selection::with_defaults(&catalog, &chosen)
        } else {
            chosen
        })
    }

    /// Runs on `fallback_model` when the engine's own list no longer has the thread's
    /// model. A custom model is on no list, and a stand-in list proves nothing, so
    /// neither counts. The thread keeps its choice for when the model comes back, and
    /// effort and options belonged to the model that is gone.
    fn fall_back_if_gone(
        &self,
        thread: &Thread,
        chosen: ModelSelection,
        catalog: &orbyn_contracts::EngineModels,
    ) -> Result<ModelSelection> {
        let Some(model) = chosen.model.clone() else {
            return Ok(chosen);
        };
        let fallback = crate::settings::preferences::stored_preference(
            &self.store,
            "fallback_model",
            Some(&thread.project_id),
        )?;
        let fallback = fallback.as_str().unwrap_or_default();
        let listed = |id: &str| catalog.models.iter().any(|known| known.id == id);
        let trusted = !catalog.fallback && catalog.error.is_none();
        if fallback.is_empty() || !trusted || listed(&model) || !listed(fallback) {
            return Ok(chosen);
        }
        let customs =
            crate::settings::preferences::stored_preference(&self.store, "custom_models", None)?;
        let custom = customs.as_array().is_some_and(|list| {
            list.iter().any(|item| {
                item["engine"] == thread.engine.as_str() && item["id"] == model.as_str()
            })
        });
        if custom {
            return Ok(chosen);
        }
        self.store.note_thread_event(
            &thread.id,
            "engine.warning",
            json!({ "message": format!("{model} is not available, so this turn runs on {fallback}.") }),
        )?;
        Ok(ModelSelection {
            model: Some(fallback.to_owned()),
            effort: None,
            options: std::collections::BTreeMap::new(),
        })
    }

    /// Commits engine events in order until the engine finishes or the run is
    /// cancelled, then brings the engine down before reporting the outcome.
    #[allow(clippy::too_many_arguments)]
    async fn pump(
        &self,
        thread: &Thread,
        scope: &RunScope,
        handle: RunHandle,
        mut events: mpsc::Receiver<EngineEvent>,
        stops: &Stops,
        expects_reply: bool,
        is_compact: bool,
    ) -> EngineOutcome {
        let cancel = &stops.cancel;
        let mut replied = false;
        let mut user_messages = std::collections::HashSet::new();
        let mut cancelling = false;
        let mut last_context_window = self
            .store
            .usage(&thread.id)
            .ok()
            .flatten()
            .and_then(|u| u.context_window);
        let mut emitted_compacting = false;
        let mut compacted = false;
        let mut compaction_failed = false;
        let mut compacted_after_tokens: Option<u64> = None;
        let whole = crate::settings::preferences::stored_preference(
            &self.store,
            "response_streaming_mode",
            Some(&thread.project_id),
        )
        .is_ok_and(|mode| mode == "turn");
        let mut shaper = EventShaper::new(whole);
        // What this run was asked to return (M20), and the assistant's words as they go by.
        let request = self
            .results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&scope.run_id)
            .cloned();
        let mut answer = result::AnswerText::default();
        // A note taken for this turn is on the timeline before anything the engine says.
        let sent = self
            .notes_sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&scope.run_id);
        if let Some(sent) = sent
            && let Some(outcome) = self.write_events(scope, vec![sent])
        {
            tracing::debug!(?outcome, "could not record an app note");
        }
        let crew = self.crew.get().and_then(std::sync::Weak::upgrade);
        let wait_tracker = HumanWaitTracker::new(crew.clone(), scope.thread_id.clone());
        let early_outcome = if is_compact {
            let compacting = AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": "manual" }),
            };
            if let Some(core) = &crew {
                core.crew_channel_observe_event(&scope.thread_id, &compacting);
            }
            let err = self.write_events(scope, vec![compacting]);
            if err.is_none() {
                emitted_compacting = true;
            }
            err
        } else {
            None
        };
        let stop_deadline = tokio::time::sleep(Duration::MAX / 4);
        tokio::pin!(stop_deadline);
        // Only a delegated run, which nobody is watching, is stopped for going quiet.
        let delegated = thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"));
        let silence = tokio::time::sleep(SILENCE_LIMIT);
        tokio::pin!(silence);
        let tool_deadline = tokio::time::sleep(Duration::MAX / 4);
        tokio::pin!(tool_deadline);
        let tool_heartbeat = tokio::time::sleep(Duration::MAX / 4);
        tokio::pin!(tool_heartbeat);
        let mut in_flight_tools = InFlightTools::default();
        let outcome = if let Some(early) = early_outcome {
            early
        } else {
            loop {
                let text_due = shaper.due();
                tokio::select! {
                    biased;
                    () = stops.force.cancelled() => {
                        cancelling = true;
                        break EngineOutcome::Cancelled;
                    }
                    () = cancel.cancelled(), if !cancelling => {
                        cancelling = true;
                        stop_deadline
                            .as_mut()
                            .reset(tokio::time::Instant::now() + STOP_TIMEOUT);
                        // A blocked engine must hear its denial before it can stop.
                        if let Err(error) = self.gate.expire_run(&thread.id, &scope.run_id, "system:cancel") {
                            tracing::warn!(%error, "could not expire approvals on cancel");
                        }
                        if let Err(error) = self.questions.expire_run(&thread.id, &scope.run_id, "system:cancel") {
                            tracing::warn!(%error, "could not expire questions on cancel");
                        }
                        handle.cancel.cancel();
                    }
                    () = &mut stop_deadline, if cancelling => break EngineOutcome::Cancelled,
                    () = &mut silence, if delegated && !cancelling && in_flight_tools.is_empty() => {
                        // Waiting on a person is not silence.
                        // A turn held open for a quiet workflow is waiting, not stuck.
                        let waiting = self.store.run(&scope.run_id).is_ok_and(|run| {
                            run.state == RunState::AwaitingApproval
                        }) || self.workflow_running(&thread.id, &scope.run_id);
                        silence.as_mut().reset(tokio::time::Instant::now() + SILENCE_LIMIT);
                        if !waiting {
                            break EngineOutcome::Failed(
                                "This delegated run stopped responding, so it was ended.".into(),
                            );
                        }
                    }
                    () = &mut tool_deadline, if delegated && !cancelling && !in_flight_tools.is_empty() => {
                        let waiting = self.store.run(&scope.run_id).is_ok_and(|run| {
                            run.state == RunState::AwaitingApproval
                        }) || self.workflow_running(&thread.id, &scope.run_id);
                        if waiting {
                            tool_deadline
                                .as_mut()
                                .reset(tokio::time::Instant::now() + TOOL_SILENCE_LIMIT);
                        } else {
                            break EngineOutcome::Failed(in_flight_tools.stalled_message());
                        }
                    }
                    () = &mut tool_heartbeat, if delegated && !cancelling && !in_flight_tools.is_empty() => {
                        let now = tokio::time::Instant::now();
                        tool_heartbeat
                            .as_mut()
                            .reset(now + TOOL_HEARTBEAT_INTERVAL);
                        let heartbeat = in_flight_tools.heartbeat_event(now);
                        if let Some(outcome) = self.write_events(scope, vec![heartbeat]) {
                            break outcome;
                        }
                    }
                    () = sleep_until_due(text_due), if text_due.is_some() => {
                        if let Some(outcome) = self.write_events(scope, shaper.flush()) {
                            break outcome;
                        }
                    }
                    event = events.recv() => {
                        silence.as_mut().reset(tokio::time::Instant::now() + SILENCE_LIMIT);
                        let Some(event) = event else {
                            break if cancelling {
                                EngineOutcome::Cancelled
                            } else {
                                EngineOutcome::Failed("The engine stopped without finishing.".into())
                            };
                        };
                        // A leftover turn's events are shown like any other, but are not the engine answering.
                        let (event, own_turn) = split_leftover(event);
                        // Anything else keeps its place after the text before it.
                        if !matches!(event, EngineEvent::Agui(_))
                            && let Some(outcome) = self.write_events(scope, shaper.flush())
                        {
                            break outcome;
                        }
                        replied |= shows_work(&event, &mut user_messages) && own_turn;
                        match event {
                            EngineEvent::Agui(event) => {
                                let now = tokio::time::Instant::now();
                                let was_empty = in_flight_tools.is_empty();
                                let prev_oldest = in_flight_tools.oldest_started_at();
                                in_flight_tools.observe(&event, own_turn, now);
                                let next_oldest = in_flight_tools.oldest_started_at();
                                if was_empty && !in_flight_tools.is_empty() {
                                    tool_heartbeat
                                        .as_mut()
                                        .reset(now + TOOL_HEARTBEAT_INTERVAL);
                                }
                                if next_oldest != prev_oldest
                                    && let Some(oldest) = next_oldest
                                {
                                    let target = oldest + TOOL_SILENCE_LIMIT;
                                    let next_deadline = if prev_oldest.is_some() {
                                        target.max(tool_deadline.deadline())
                                    } else {
                                        target
                                    };
                                    tool_deadline.as_mut().reset(next_deadline);
                                }
                                if own_turn && request.is_some() {
                                    answer.observe(&event);
                                }
                                if let Some(core) = &crew {
                                    core.crew_channel_observe_event(&scope.thread_id, &event);
                                }
                                match &event {
                                    AgUiEvent::Custom { name, .. } if name == "context.compacting" => {
                                        if emitted_compacting {
                                            continue;
                                        }
                                        emitted_compacting = true;
                                        if let Some(outcome) =
                                            self.write_events(scope, shaper.push(event))
                                        {
                                            break outcome;
                                        }
                                    }
                                    AgUiEvent::Custom { name, value }
                                        if name == "context.compacted" =>
                                    {
                                        compacted = true;
                                        emitted_compacting = false;
                                        let after_tokens =
                                            value.get("afterTokens").and_then(Value::as_u64);
                                        compacted_after_tokens = after_tokens;
                                        if let Some(outcome) =
                                            self.write_events(scope, shaper.push(event))
                                        {
                                            break outcome;
                                        }
                                        let next_usage = after_tokens.map(|tokens| ThreadUsage {
                                            total_tokens: Some(tokens),
                                            context_window: last_context_window,
                                            raw: json!({
                                                "compacted": true,
                                                "afterTokens": tokens,
                                            }),
                                        });
                                        if let Err(error) = self
                                            .store
                                            .set_thread_usage(&thread.id, next_usage.as_ref())
                                        {
                                            tracing::debug!(
                                                %error,
                                                "could not update thread usage after compaction"
                                            );
                                        }
                                        if let Some(core) = &crew {
                                            core.crew_channel_observe_usage(
                                                &scope.thread_id,
                                                next_usage.as_ref(),
                                            );
                                        }
                                        let usage_value =
                                            serde_json::to_value(&next_usage).unwrap_or(Value::Null);
                                        if let Some(outcome) = self.write_events(
                                            scope,
                                            shaper.push(AgUiEvent::Custom {
                                                name: "usage".into(),
                                                value: usage_value,
                                            }),
                                        ) {
                                            break outcome;
                                        }
                                    }
                                    AgUiEvent::Custom { name, .. }
                                        if name == "context.compaction_failed" =>
                                    {
                                        compaction_failed = true;
                                        emitted_compacting = false;
                                        if let Some(outcome) =
                                            self.write_events(scope, shaper.push(event))
                                        {
                                            break outcome;
                                        }
                                    }
                                    _ => {
                                        if let Some(outcome) =
                                            self.write_events(scope, shaper.push(event))
                                        {
                                            break outcome;
                                        }
                                    }
                                }
                            }
                            EngineEvent::SteerFailed(steer) => {
                                self.requeue_steer(scope, &steer);
                                // If the crew bus handed this text live, its record is corrected now:
                                // the text really goes with the next turn. A steer the bus did not hand
                                // over writes no delivery row.
                                if let Some(core) = &crew {
                                    core.crew_steer_failed(&scope.thread_id, &steer);
                                }
                            }
                            EngineEvent::Limited { resets_at } => {
                                self.limit_signals().insert(scope.run_id.clone(), resets_at);
                            }
                            EngineEvent::Session(session) => {
                                if let Err(error) = self.store.set_engine_session(&scope.run_id, &session) {
                                    tracing::warn!(%error, "could not store the engine session");
                                }
                            }
                            EngineEvent::Turn(turn) => {
                                if let Err(error) = self.store.set_engine_turn(&scope.run_id, &turn) {
                                    tracing::debug!(%error, "could not keep the engine turn");
                                }
                            }
                            EngineEvent::Item(item) => {
                                if let Err(error) = self.store.record_item(&scope.run_id, &item) {
                                    tracing::debug!(%error, "could not keep an engine item");
                                }
                                // A guarded Crew command the engine reports finished gets its exit status in the ledger.
                                if item.exit_code.is_some()
                                    && let Some(core) = &crew
                                {
                                    core.guard_exit_seen(&scope.thread_id, &item);
                                }
                            }
                            EngineEvent::Files(paths) => {
                                crate::conversation::file_changes::finished(&self.store, scope, &paths).await;
                            }
                            EngineEvent::Usage(mut usage) => {
                                let prev_window = last_context_window;
                                if let Some(w) = usage.context_window {
                                    last_context_window = Some(w);
                                }
                                let window_changed = usage.context_window.is_some()
                                    && usage.context_window != prev_window;
                                if usage.raw.get("compacted").and_then(Value::as_bool) == Some(true)
                                {
                                    if usage.context_window.is_none()
                                        && last_context_window.is_some()
                                    {
                                        usage.context_window = last_context_window;
                                    }
                                    if let Err(error) =
                                        self.store.set_thread_usage(&thread.id, Some(&usage))
                                    {
                                        tracing::debug!(
                                            %error,
                                            "could not update thread usage after compaction"
                                        );
                                    }
                                    if let Some(core) = &crew {
                                        core.crew_channel_observe_usage(
                                            &scope.thread_id,
                                            Some(&usage),
                                        );
                                    }
                                    if let Some(outcome) = self.write_events(
                                        scope,
                                        vec![AgUiEvent::Custom {
                                            name: "usage".into(),
                                            value: json!(usage),
                                        }],
                                    ) {
                                        break outcome;
                                    }
                                } else if is_compact
                                    && compacted
                                    && !is_post_compaction_context_snapshot(&usage)
                                {
                                    if let Err(error) =
                                        self.store.record_run_usage_only(&scope.run_id, &usage)
                                    {
                                        tracing::debug!(%error, "could not keep run usage");
                                    }
                                    if window_changed
                                        && let (Some(after), Some(window)) =
                                            (compacted_after_tokens, usage.context_window)
                                    {
                                        let next_usage = ThreadUsage {
                                            total_tokens: Some(after),
                                            context_window: Some(window),
                                            raw: json!({
                                                "compacted": true,
                                                "afterTokens": after,
                                            }),
                                        };
                                        if let Err(error) =
                                            self.store.set_thread_usage(&thread.id, Some(&next_usage))
                                        {
                                            tracing::debug!(
                                                %error,
                                                "could not update thread usage with context window"
                                            );
                                        }
                                        if let Some(core) = &crew {
                                            core.crew_channel_observe_usage(
                                                &scope.thread_id,
                                                Some(&next_usage),
                                            );
                                        }
                                        if let Some(outcome) = self.write_events(
                                            scope,
                                            vec![AgUiEvent::Custom {
                                                name: "usage".into(),
                                                value: json!(next_usage),
                                            }],
                                        ) {
                                            break outcome;
                                        }
                                    }
                                } else {
                                    if usage.context_window.is_none()
                                        && last_context_window.is_some()
                                    {
                                        usage.context_window = last_context_window;
                                    }
                                    if let Err(error) = self.store.record_usage(&scope.run_id, &usage)
                                    {
                                        tracing::debug!(%error, "could not keep usage");
                                    }
                                    if let Some(core) = &crew {
                                        core.crew_channel_observe_usage(
                                            &scope.thread_id,
                                            Some(&usage),
                                        );
                                    }
                                    if let Some(outcome) = self.write_events(
                                        scope,
                                        vec![AgUiEvent::Custom {
                                            name: "usage".into(),
                                            value: json!(usage),
                                        }],
                                    ) {
                                        break outcome;
                                    }
                                }
                            }
                            EngineEvent::Commands(commands) => {
                                if let Err(error) = self.store.set_engine_commands(&thread.engine, &commands) {
                                    tracing::debug!(%error, "could not keep engine commands");
                                }
                            }
                            EngineEvent::Goal(goal) => {
                                if let Err(error) = self.store.set_goal(&thread.id, goal.as_ref()) {
                                    tracing::debug!(%error, "could not keep the goal");
                                }
                            }
                            EngineEvent::Question(ask) => {
                                let desk = self.questions.clone();
                                let run_id = scope.run_id.clone();
                                let tracker = wait_tracker.clone();
                                tokio::spawn(async move {
                                    let answers = desk
                                        .ask_with_wait(&run_id, ask.questions, |waiting| {
                                            tracker.observe(waiting);
                                        })
                                        .await;
                                    let _ = ask.reply.send(answers);
                                });
                            }
                            EngineEvent::Permission(request) => {
                                self.answer(scope, request, wait_tracker.clone());
                            }
                            EngineEvent::McpApp(app) => {
                                if let Some(marker) = self.store_app(&thread.id, &app)
                                    && let Some(outcome) = self.write_events(scope, shaper.push(marker))
                                {
                                    break outcome;
                                }
                            }
                            EngineEvent::Leftover(_) => {}
                            EngineEvent::Finished(EngineOutcome::Completed)
                                if expects_reply && !replied =>
                            {
                                break EngineOutcome::Failed(NO_REPLY.into());
                            }
                            EngineEvent::Finished(outcome) => break outcome,
                        }
                    }
                }
            }
        };
        let _ = self.write_events(scope, shaper.flush());
        let outcome = if cancelling {
            EngineOutcome::Cancelled
        } else {
            outcome
        };
        if is_compact
            && matches!(outcome, EngineOutcome::Completed)
            && !compacted
            && !compaction_failed
        {
            let compacted_event = AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: json!({ "trigger": "manual" }),
            };
            if let Some(core) = &crew {
                core.crew_channel_observe_event(&scope.thread_id, &compacted_event);
            }
            let _ = self.write_events(scope, vec![compacted_event]);
            if let Err(error) = self.store.set_thread_usage(&thread.id, None) {
                tracing::debug!(%error, "could not clear thread usage after compaction");
            }
            if let Some(core) = &crew {
                core.crew_channel_observe_usage(&scope.thread_id, None);
            }
            let _ = self.write_events(
                scope,
                vec![AgUiEvent::Custom {
                    name: "usage".into(),
                    value: Value::Null,
                }],
            );
        } else if (is_compact || emitted_compacting)
            && !compacted
            && !compaction_failed
            && !matches!(outcome, EngineOutcome::Completed)
        {
            let cancelled = matches!(outcome, EngineOutcome::Cancelled);
            let message = compaction_failure_message(&outcome);
            let failed_event = AgUiEvent::Custom {
                name: "context.compaction_failed".into(),
                value: json!({
                    "trigger": if is_compact { "manual" } else { "auto" },
                    "message": message,
                    "cancelled": cancelled,
                }),
            };
            if let Some(core) = &crew {
                core.crew_channel_observe_event(&scope.thread_id, &failed_event);
            }
            let _ = self.write_events(scope, vec![failed_event]);
        }
        if let Some(request) = &request
            && matches!(outcome, EngineOutcome::Completed)
        {
            let text = answer.finish().unwrap_or_default();
            let events = request.events(&text);
            if self.write_events(scope, events).is_none() {
                tracing::debug!(run = %scope.run_id, bytes = text.len(), "recorded a typed turn result");
            } else {
                tracing::warn!(run = %scope.run_id, "could not record a typed turn result");
            }
        }
        // Blocked engines hear a denial even when the engine ended on its own.
        if let Err(error) = self
            .gate
            .expire_run(&thread.id, &scope.run_id, "system:run_end")
        {
            tracing::warn!(%error, "could not expire approvals at run end");
        }
        if let Err(error) = self
            .questions
            .expire_run(&thread.id, &scope.run_id, "system:run_end")
        {
            tracing::warn!(%error, "could not expire questions at run end");
        }
        drop(events);
        handle.cancel.cancel();
        let mut task = handle.task;
        if stops.force.is_cancelled() {
            // Dropping the task's process handle kills the tree.
            task.abort();
            let _ = tokio::time::timeout(FORCE_GRACE, &mut task).await;
        } else if tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
        outcome
    }

    /// Writes events in order. Returns how the run ends if it can no longer write.
    fn write_events(&self, scope: &RunScope, events: Vec<AgUiEvent>) -> Option<EngineOutcome> {
        for event in events {
            match self.store.append_run_event(&scope.run_id, &event) {
                Ok(_) => {}
                Err(CoreError::RunClosed | CoreError::StaleOwner) => {
                    return Some(EngineOutcome::Cancelled);
                }
                Err(error) => return Some(EngineOutcome::Failed(error.public_message())),
            }
        }
        None
    }

    /// Runs the gate on its own task so a long wait does not stall the event log.
    /// Signals `tracker` only when the gate actually queues a durable human approval
    /// and clears it immediately when that approval resolves.
    fn answer(&self, scope: &RunScope, request: PermissionRequest, tracker: HumanWaitTracker) {
        let gate = self.gate.clone();
        let scope = scope.clone();
        tokio::spawn(async move {
            let PermissionRequest {
                kind,
                target,
                summary,
                detail,
                paths,
                reply,
            } = request;
            let ask = ActionAsk {
                kind,
                target,
                summary,
                detail,
                paths,
            };
            let verdict = gate
                .request_with_wait(&scope, ask, |waiting| {
                    tracker.observe(waiting);
                })
                .await;
            let _ = reply.send(verdict);
        });
    }
}

/// True when `usage` carries a post-compaction context-window fill snapshot
/// rather than a cumulative turn-end billing summary.
fn is_post_compaction_context_snapshot(usage: &ThreadUsage) -> bool {
    usage.raw.get("used").is_some() || usage.raw.pointer("/last/totalTokens").is_some()
}

fn compaction_failure_message(outcome: &EngineOutcome) -> String {
    match outcome {
        EngineOutcome::Cancelled => "Compaction was cancelled.".to_owned(),
        EngineOutcome::Failed(message) => message.clone(),
        EngineOutcome::FailedWith(failure) => failure.message.clone(),
        EngineOutcome::SessionLost => "The engine lost this conversation.".to_owned(),
        EngineOutcome::Completed => String::new(),
    }
}

/// A leftover turn's event as itself, and whether it is the prompt's own: only the prompt's own counts as the engine answering.
fn split_leftover(event: EngineEvent) -> (EngineEvent, bool) {
    match event {
        EngineEvent::Leftover(inner) => (*inner, false),
        event => (event, true),
    }
}

/// How a run reads when the engine ended an ordinary turn without saying or doing anything.
pub(super) const NO_REPLY: &str =
    "No reply: the engine finished without answering. Send your message again.";

/// Whether an engine event is the engine answering: words, a tool, a command, a plan, a state change
/// or a question for the person. Thinking alone is not, nor is an echo of the person's own message.
fn shows_work(event: &EngineEvent, user_messages: &mut std::collections::HashSet<String>) -> bool {
    match event {
        EngineEvent::Agui(AgUiEvent::TextMessageStart { message_id, role }) => {
            if role == "user" {
                user_messages.insert(message_id.clone());
            }
            false
        }
        EngineEvent::Agui(AgUiEvent::TextMessageContent { message_id, delta }) => {
            !user_messages.contains(message_id) && !delta.trim().is_empty()
        }
        EngineEvent::Agui(
            AgUiEvent::ToolCallStart { .. }
            | AgUiEvent::ActivitySnapshot { .. }
            | AgUiEvent::Raw { .. },
        ) => true,
        // The engine's own record of the prompt and of its thinking is not an answer.
        EngineEvent::Item(item) => !matches!(item.kind.as_str(), "userMessage" | "reasoning"),
        EngineEvent::Question(_) | EngineEvent::Permission(_) | EngineEvent::McpApp(_) => true,
        _ => false,
    }
}

fn injects_crew_coordinator(kind: &RunKind) -> bool {
    matches!(kind, RunKind::Turn | RunKind::Goal(_))
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::agents::driver::ItemRecord;

    fn item(kind: &str) -> EngineEvent {
        EngineEvent::Item(ItemRecord {
            id: "i".into(),
            kind: kind.into(),
            raw: serde_json::Value::Null,
            exit_code: None,
        })
    }

    fn agui(event: AgUiEvent) -> EngineEvent {
        EngineEvent::Agui(event)
    }

    #[test]
    fn a_leftover_turns_words_are_shown_but_are_not_the_engine_answering() {
        let said = || {
            agui(AgUiEvent::TextMessageContent {
                message_id: "a".into(),
                delta: "the old agent finished".into(),
            })
        };
        let (shown, own) = split_leftover(EngineEvent::Leftover(Box::new(said())));
        assert!(!own, "a leftover turn is not the prompt's");
        assert!(
            matches!(shown, EngineEvent::Agui(_)),
            "it is still shown as itself"
        );
        let (_, own) = split_leftover(said());
        assert!(own, "an ordinary event is the prompt's");
    }

    #[test]
    fn only_the_engines_own_words_and_work_are_a_reply() {
        let mut users = std::collections::HashSet::new();
        let mut shows = |event: EngineEvent| shows_work(&event, &mut users);
        assert!(!shows(item("reasoning")));
        assert!(!shows(item("userMessage")));
        assert!(shows(item("commandExecution")));
        // An echo of the person's own message is not an answer.
        assert!(!shows(agui(AgUiEvent::TextMessageStart {
            message_id: "u".into(),
            role: "user".into(),
        })));
        assert!(!shows(agui(AgUiEvent::TextMessageContent {
            message_id: "u".into(),
            delta: "hello".into(),
        })));
        assert!(!shows(agui(AgUiEvent::TextMessageContent {
            message_id: "a".into(),
            delta: "  ".into(),
        })));
        assert!(shows(agui(AgUiEvent::TextMessageContent {
            message_id: "a".into(),
            delta: "hi".into(),
        })));
        // An AG-UI agent may answer only through frames outside the subset.
        assert!(shows(agui(AgUiEvent::Raw {
            event: serde_json::json!({ "type": "MESSAGES_SNAPSHOT" }),
            source: None,
        })));
    }

    #[test]
    fn goal_turns_inject_chief_of_staff_coordinator_context() {
        assert!(injects_crew_coordinator(&RunKind::Turn));
        assert!(injects_crew_coordinator(&RunKind::Goal(GoalAction::Set(
            "resolve issues".into()
        ))));
        assert!(injects_crew_coordinator(&RunKind::Goal(GoalAction::Clear)));
        assert!(!injects_crew_coordinator(&RunKind::Compact));
    }
}
