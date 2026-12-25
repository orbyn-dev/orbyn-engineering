use super::*;

impl RunManager {
    #[allow(
        clippy::too_many_arguments,
        reason = "a run is started from the values admission already holds; a struct would only rename them"
    )]
    pub(super) async fn execute(
        self: Arc<Self>,
        thread: Thread,
        run_id: String,
        prompt: String,
        title_prompt: String,
        files: Vec<PathBuf>,
        write_scope: WriteScope,
        stops: Stops,
    ) {
        // A run that asked for a typed result gets Orbyn's fixed instruction after the person's text (M20), unless its engine
        // enforces the schema itself and takes it with the turn.
        let native = self
            .engines
            .driver(&thread.engine)
            .is_ok_and(|driver| driver.native_result_schema());
        let prompt = match self
            .results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&run_id)
        {
            // Only an ordinary message gets the instruction: a slash command or goal action is classified from the
            // person's own words and must reach the engine as written.
            Some(request)
                if matches!(RunKind::parse(&prompt), RunKind::Turn)
                    && !(native && request.native_schema().is_some()) =>
            {
                request.instructed(&prompt)
            }
            _ => prompt,
        };
        let lifecycle = thread.lifecycle.clone();
        let driver = self.engines.driver(&thread.engine).ok();
        let saved = lifecycle
            .as_ref()
            .map_or(PermissionMode::Supervised, |l| l.permission_mode);
        let scope = RunScope {
            run_id: run_id.clone(),
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            engine: thread.engine.clone(),
            family: driver
                .as_ref()
                .map_or_else(|| thread.engine.clone(), |driver| driver.family()),
            write_scope: Some(write_scope),
            // A mode this engine does not offer runs Supervised, never looser.
            mode: driver
                .as_ref()
                .map_or(PermissionMode::Supervised, |driver| {
                    crate::agents::permission_modes::effective(
                        &driver.descriptor().capabilities.permission_modes,
                        saved,
                    )
                }),
        };
        let run_dir = self.runs_dir.join(&run_id);
        let mut token = None;
        let mut workspace = None;
        let outcome = {
            let drive = async {
                match self
                    .setups
                    .before_prepared_turn(&thread.id, &run_id, &stops.cancel)
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => return EngineOutcome::Cancelled,
                    Err(error) => return EngineOutcome::Failed(error.public_message()),
                }
                if let Some(core) = self.crew.get().and_then(std::sync::Weak::upgrade) {
                    match core.bind_channel_workspace(&thread.project_id, &thread.id, &run_id) {
                        Ok(bound) => workspace = bound,
                        Err(error) => return EngineOutcome::Failed(error.public_message()),
                    }
                }
                self.title_new_thread(&thread, &title_prompt);
                self.drive(
                    &thread,
                    &scope,
                    (prompt, files),
                    &run_dir,
                    &mut token,
                    &stops,
                )
                .await
            };
            // The stream below answers a forced stop itself. This is for a stage
            // around it that hangs, such as a snapshot on a stuck disk.
            let forced = async {
                stops.force.cancelled().await;
                tokio::time::sleep(FORCE_GRACE).await;
            };
            tokio::select! {
                outcome = drive => outcome,
                () = forced => EngineOutcome::Cancelled,
            }
        };
        if let Some(token) = token {
            self.mcp.revoke(&token);
        }
        self.previews.finish_agent_thread(&thread.id);
        if let Some(mut workspace) = workspace {
            workspace.completed = matches!(&outcome, EngineOutcome::Completed);
        }
        let end = self.checkpoint_end(&scope, &thread, &run_dir);
        tokio::select! {
            () = end => {}
            () = async {
                stops.force.cancelled().await;
                tokio::time::sleep(FORCE_GRACE).await;
            } => {}
        }
        if let Err(error) = std::fs::remove_dir_all(&run_dir)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not remove a run directory");
        }
        let mut limit = None;
        let mut failure_note = None;
        let mut prepare_failure = |message: String, code: Option<&'static str>| {
            let sign_in = self
                .engines
                .driver(&scope.engine)
                .ok()
                .and_then(|driver| driver.sign_in_command());
            if let Some(resets_at) = self.limit_of(&scope.run_id, &message) {
                limit = Some((message.clone(), resets_at));
            }
            let (formatted, note) = build_failure_output(
                &message,
                code,
                &scope.engine,
                &scope.family,
                sign_in.as_deref(),
            );
            failure_note = note;
            formatted
        };
        let (state, message) = match outcome {
            EngineOutcome::Completed => (RunState::Completed, None),
            EngineOutcome::Cancelled => (RunState::Cancelled, None),
            EngineOutcome::Failed(message) => {
                (RunState::Failed, Some(prepare_failure(message, None)))
            }
            EngineOutcome::FailedWith(crate::agents::driver::Failure { message, code, .. }) => {
                (RunState::Failed, Some(prepare_failure(message, code)))
            }
            EngineOutcome::SessionLost => (
                RunState::Failed,
                Some("The engine lost this conversation.".to_owned()),
            ),
        };
        self.limit_signals().remove(&run_id);
        self.results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&run_id);
        let pending_chief_nudge = self.take_pending_chief_nudge(&run_id);
        let closed = self.close_run(&run_id, state, message.as_deref(), failure_note.as_ref());
        let completed = closed
            .as_ref()
            .is_some_and(|run| run.state == RunState::Completed);
        self.maybe_enqueue_chief_nudge(&scope.thread_id, completed, pending_chief_nudge);
        if closed.is_some_and(|run| run.state == RunState::Failed)
            && let Some((message, resets_at)) = limit
        {
            let worker = self
                .crew
                .get()
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|core| core.is_crew_worker_thread(&scope.thread_id));
            self.record_limit(&scope.thread_id, message, resets_at, worker);
        }
        if completed && !pending_chief_nudge {
            tokio::spawn(self.warm_next(scope.thread_id.clone(), run_id));
        }
    }

    /// Starts the process `thread`'s next turn would launch, so that turn need not
    /// wait for it. It is adopted only if every launch input still matches, and only
    /// by the run right after `after_run`; otherwise it is ended unused.
    async fn warm_next(self: Arc<Self>, thread_id: String, after_run: String) {
        if let Err(error) = self.try_warm_next(&thread_id, after_run).await {
            tracing::debug!(%error, "could not start the next turn's process early");
        }
    }

    async fn try_warm_next(self: &Arc<Self>, thread_id: &str, after_run: String) -> Result<()> {
        // K8-a: prewarming deliberately assembles no context and records no context.injection.
        // Scope hints are resolved and recorded at the adopting run's actual start (turn/start.rs),
        // so a warm process never pins an older instruction scope than the turn that uses it.
        // Off unless asked for: Claude runs SessionStart hooks and starts MCP servers
        // as soon as it launches, so a process never adopted would run them for nothing.
        let wanted =
            crate::settings::preferences::stored_preference(&self.store, "warm_next_turn", None)?;
        if wanted != json!(true) {
            return Ok(());
        }
        // A crew worker's process is started under a restriction, which an early start lacks.
        if self.store.crew_task_for_worker(thread_id)?.is_some() {
            return Ok(());
        }
        let thread = self.store.thread(thread_id)?;
        let driver = self.engines.driver(&thread.engine)?;
        let lifecycle = thread.lifecycle.as_ref();
        if !driver.can_warm()
            || thread.active_run.is_some()
            || lifecycle.is_some_and(|l| l.archived_at.is_some())
        {
            return Ok(());
        }
        let descriptor = driver.descriptor();
        if !descriptor.capabilities.mcp {
            return Ok(());
        }
        let root = self.workspace.root()?;
        let library = if Path::new(&thread.cwd) == root {
            root.clone()
        } else {
            self.skills
                .overlay_library()
                .map_or_else(|| root.clone(), |(root, _)| root)
        };
        let checkout = if Path::new(&thread.cwd) == root {
            root.clone()
        } else {
            check_target(&root, Path::new(&thread.cwd)).await?
        };
        let warm_start = engine_start(
            driver.as_ref(),
            descriptor.tier == EngineTier::Native,
            &root,
            &checkout,
            self.store.engine_session(&thread.id)?.as_deref(),
        );
        let route = self.skills.route(
            &descriptor.capabilities.skill_delivery,
            thread.skill_profile.as_deref(),
        )?;
        let saved = lifecycle.map_or(PermissionMode::Supervised, |l| l.permission_mode);
        let mode = crate::agents::permission_modes::effective(
            &descriptor.capabilities.permission_modes,
            saved,
        );
        let driver_mode = self.coordinator_driver_mode(&thread, driver.as_ref(), mode);
        let chief_comms_mode = self.resolved_chief_comms_mode(&thread);
        let scope = RunScope {
            run_id: format!("warm-{}", new_id()),
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            engine: thread.engine.clone(),
            family: driver.family(),
            // The same limit the thread's runs get, while this token is live unadopted.
            write_scope: Some(write_scope(
                &self.data_dir,
                &root,
                Path::new(&thread.cwd),
                warm_start.1,
            )),
            mode,
        };
        let token = self.mcp.register(McpBinding {
            scope,
            permission_prompt: driver.family() == "claude",
            skills: self.skills.tool_selection(&route)?,
        })?;
        let url = format!("{}/mcp/{token}", self.base_url);
        let chosen = selection::of_thread(&thread);
        let forge_identity =
            crate::agents::driver::forge_env::resolve_run_forge_identity(&self.store, &checkout)
                .await;
        let spec = RunSpec {
            run_id: String::new(),
            thread_id: thread.id.clone(),
            cwd: warm_start.0,
            library,
            // A warm process's folder is made when it starts, so it cannot hold this
            // run's copy; a run that needs the device-local skills starts fresh.
            local_skills: None,
            checkout,
            prompt: String::new(),
            user_prompt: String::new(),
            context: String::new(),
            kind: RunKind::Turn,
            mode: driver_mode,
            model: chosen.model,
            effort: chosen.effort,
            options: chosen.options,
            resume: self.store.engine_session(&thread.id)?,
            mcp_url: Some(url.clone()),
            // Under the runs folder, so a confined worker cannot read the token file it writes.
            run_dir: self
                .runs_dir
                .join(format!("warm-{}", crate::util::new_id())),
            confine: None,
            server_url: None,
            crew_task: None,
            result_schema: None,
            attachments: Vec::new(),
            forge_identity,
        };
        // No update may begin while this process starts and is parked: it would hold
        // the binary being replaced, which Windows refuses.
        let Some(_starting) = self.engines.begin_warm() else {
            self.mcp.revoke(&token);
            return Ok(());
        };
        // Starting fires the checkout's SessionStart hooks and `.mcp.json`, so trust is
        // read again here, after the awaits above, rather than relied on from the top.
        if !self.store.project(&thread.project_id)?.trusted {
            self.mcp.revoke(&token);
            return Ok(());
        }
        // The warm process reads its token from this file, never the environment, and
        // finds the shim beside it. The process's folder lives as long as the process
        // and removes both on drop.
        if let Err(error) = crate::agents::agent_access::write_token(&spec.run_dir, &token) {
            self.mcp.revoke(&token);
            return Err(error);
        }
        if let Err(error) = crate::agents::agent_access::write_shim(&spec.run_dir) {
            let _ = std::fs::remove_dir_all(&spec.run_dir);
            self.mcp.revoke(&token);
            return Err(error);
        }
        let warm_dir = spec.run_dir.clone();
        let started = driver.start_warm(spec).await;
        let process = match started {
            Ok(Some(process)) => process,
            other => {
                let _ = std::fs::remove_dir_all(&warm_dir);
                self.mcp.revoke(&token);
                return other.map(|_| ());
            }
        };
        let mcp = self.mcp.clone();
        let revoked = token.clone();
        let entry = crate::agents::engines::warm::WarmEntry::new(
            thread.engine.clone(),
            after_run,
            chief_comms_mode,
            (token, url),
            process,
            Box::new(move || mcp.revoke(&revoked)),
        );
        let id = entry.id.clone();
        // A run may have been admitted meanwhile, or the thread's Chief communication mode
        // may have changed while the warm process was starting.
        let latest = self.store.thread(thread_id)?;
        if latest.active_run.is_some()
            || self.resolved_chief_comms_mode(&latest) != chief_comms_mode
        {
            return Ok(());
        }
        if self.engines.park_warm(thread_id, entry) {
            let engines = std::sync::Arc::downgrade(&self.engines);
            let thread_id = thread_id.to_owned();
            tokio::spawn(async move {
                tokio::time::sleep(WARM_IDLE).await;
                if let Some(engines) = engines.upgrade() {
                    engines.expire_warm(&thread_id, &id);
                }
            });
        }
        Ok(())
    }

    /// Resolves the [`PermissionMode`] sent to the engine driver for a turn.
    ///
    /// On a Ready Team-mode Chief-of-Staff parent thread with an enabled specialist writer bot,
    /// drivers whose native `FullAccess` skips Orbyn's approval gate (`codex` -> `approvalPolicy: "never"`,
    /// `fx` -> `--full-access`) are capped to `Auto` (or `Supervised` if `Auto` is not offered) so
    /// file mutations and subagent calls still traverse `ApprovalGate`. Meanwhile `RunScope.mode`
    /// stays at the thread's effective mode so allowed coordinator reads/commands and small edits
    /// (`<= 2` files) continue without unnecessary prompts.
    pub(super) fn coordinator_driver_mode(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        scope_mode: PermissionMode,
    ) -> PermissionMode {
        if scope_mode != PermissionMode::FullAccess {
            return scope_mode;
        }
        let descriptor = driver.descriptor();
        let driver_bypasses_gate_in_full_access =
            driver.family() == "codex" || descriptor.id == "fx";
        if !driver_bypasses_gate_in_full_access {
            return scope_mode;
        }
        let enforces_coordinator = self
            .crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|core| core.chief_of_staff_writer_bots(thread).is_some());
        if !enforces_coordinator {
            return scope_mode;
        }
        if descriptor
            .capabilities
            .permission_modes
            .contains(&PermissionMode::Auto)
        {
            PermissionMode::Auto
        } else {
            PermissionMode::Supervised
        }
    }

    pub(super) fn resolved_chief_comms_mode(
        &self,
        thread: &Thread,
    ) -> orbyn_contracts::ChiefCommsMode {
        self.crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map_or(orbyn_contracts::ChiefCommsMode::Standard, |core| {
                core.resolve_chief_comms_mode(thread).effective
            })
    }

    pub(crate) fn expected_warm_chief_comms_mode(
        &self,
        scope: &RunScope,
        kind: &RunKind,
    ) -> Result<orbyn_contracts::ChiefCommsMode> {
        if *kind == RunKind::Compact {
            return Ok(orbyn_contracts::ChiefCommsMode::Standard);
        }
        Ok(self
            .store
            .run_chief_comms_mode(&scope.run_id)?
            .unwrap_or(orbyn_contracts::ChiefCommsMode::Standard))
    }

    pub(crate) fn take_matching_warm(
        &self,
        thread: &Thread,
        previous: Option<&str>,
        expected: orbyn_contracts::ChiefCommsMode,
    ) -> Option<crate::agents::engines::warm::WarmEntry> {
        self.engines.take_warm(&thread.id).filter(|entry| {
            entry.engine == thread.engine
                && previous == Some(entry.after_run.as_str())
                && entry.chief_comms_mode == expected
        })
    }

    pub(super) fn clear_chief_comms_state(&self, run_id: &str) {
        if let Some(core) = self.crew.get().and_then(std::sync::Weak::upgrade) {
            core.clear_chief_comms_run_state(run_id);
        }
    }

    #[cfg(test)]
    pub(crate) fn close_run_for_test(&self, run_id: &str, state: RunState) -> Option<Run> {
        self.close_run(run_id, state, None, None)
    }

    /// A limit the engine signalled, or one its failure text names.
    fn limit_of(&self, run_id: &str, message: &str) -> Option<Option<i64>> {
        let signalled = self.limit_signals().remove(run_id);
        signalled.or_else(|| diagnostics::is_limit_failure(message).then_some(None))
    }

    pub(super) fn limit_signals(&self) -> std::sync::MutexGuard<'_, HashMap<String, Option<i64>>> {
        self.limit_signals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn record_limit(&self, thread_id: &str, message: String, resets_at: Option<i64>, worker: bool) {
        let enabled = |key: &str| {
            crate::settings::preferences::stored_preference(&self.store, key, None)
                .is_ok_and(|on| on == json!(true))
        };
        let stop = LimitStop {
            message,
            resets_at: resets_at.and_then(crate::conversation::automations::rfc3339),
            // A cooldown expiry cannot prove a worker made no external changes.
            resume: !worker && enabled("auto_resume_limited_threads"),
            snooze: enabled("snooze_limited_threads"),
        };
        if let Err(error) = self.store.stop_on_limit(thread_id, &stop) {
            tracing::warn!(%error, "could not record a limit stop");
        }
    }
}

fn build_failure_output(
    message: &str,
    code: Option<&'static str>,
    engine: &str,
    family: &str,
    driver_sign_in: Option<&str>,
) -> (String, Option<Value>) {
    let bundled = diagnostics::is_bundled_engine(engine) || diagnostics::is_bundled_engine(family);
    let sign_in = if bundled { None } else { driver_sign_in };
    let sign_in_required = diagnostics::is_sign_in_failure(message);
    let failure_note = if code.is_some() || sign_in_required {
        let mut note = serde_json::Map::new();
        if let Some(code) = code {
            note.insert("code".into(), code.into());
        }
        if sign_in_required {
            note.insert("command".into(), json!(sign_in));
            note.insert("engine".into(), json!(engine));
            note.insert("bundled".into(), json!(bundled));
        }
        Some(Value::Object(note))
    } else {
        None
    };
    let engine_hint = if bundled {
        Some("deepseek")
    } else {
        Some(engine)
    };
    (
        diagnostics::failure_message_for(message, sign_in, engine_hint),
        failure_note,
    )
}

#[cfg(test)]
mod coordinator_mode_tests;

#[cfg(test)]
mod failure_note_tests {
    use super::build_failure_output;
    use serde_json::json;

    #[test]
    fn bundled_deepseek_sign_in_note_carries_engine_and_bundled_without_cli_command() {
        let (msg, note) = build_failure_output(
            "401 Unauthorized",
            None,
            "deepseek",
            "deepseek",
            Some("dsh login"),
        );
        assert_eq!(
            msg,
            crate::agents::driver::diagnostics::BUNDLED_DEEPSEEK_AUTH_MESSAGE
        );
        assert_eq!(
            note,
            Some(json!({
                "command": null,
                "engine": "deepseek",
                "bundled": true,
            }))
        );
    }

    #[test]
    fn external_cli_sign_in_note_preserves_command_and_non_bundled_flag() {
        let (msg, note) = build_failure_output(
            "Not logged in · Please run /login",
            Some("engine_failed"),
            "claude",
            "claude",
            Some("claude auth login"),
        );
        assert_eq!(
            msg,
            "This engine is not signed in. Run `claude auth login`, then try again."
        );
        assert_eq!(
            note,
            Some(json!({
                "code": "engine_failed",
                "command": "claude auth login",
                "engine": "claude",
                "bundled": false,
            }))
        );
    }
}
