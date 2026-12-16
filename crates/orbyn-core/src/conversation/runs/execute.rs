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
            let sign_in = self.engines.driver(&scope.engine).ok();
            let sign_in = sign_in.as_ref().and_then(|driver| driver.sign_in_command());
            let sign_in = sign_in.as_deref();
            let sign_in_required = diagnostics::is_sign_in_failure(&message);
            if code.is_some() || sign_in_required {
                let mut note = serde_json::Map::new();
                if let Some(code) = code {
                    note.insert("code".into(), code.into());
                }
                if sign_in_required {
                    note.insert("command".into(), json!(sign_in));
                }
                failure_note = Some(Value::Object(note));
            }
            if let Some(resets_at) = self.limit_of(&scope.run_id, &message) {
                limit = Some((message.clone(), resets_at));
            }
            diagnostics::failure_message(&message, sign_in)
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
        let closed = self.close_run(&run_id, state, message.as_deref(), failure_note.as_ref());
        let completed = closed
            .as_ref()
            .is_some_and(|run| run.state == RunState::Completed);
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
        if completed {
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
        let spec = RunSpec {
            run_id: String::new(),
            thread_id: thread.id.clone(),
            cwd: warm_start.0,
            library: root,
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
            // Under the runs folder, so a confined worker cannot read the token file the
            // process writes there, and a start-up sweep removes it if the core dies.
            run_dir: self
                .runs_dir
                .join(format!("warm-{}", crate::util::new_id())),
            confine: None,
            crew_task: None,
            result_schema: None,
            attachments: Vec::new(),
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
            (token, url),
            process,
            Box::new(move || mcp.revoke(&revoked)),
        );
        let id = entry.id.clone();
        // A run may have been admitted meanwhile; it would not have seen this one.
        if self.store.thread(thread_id)?.active_run.is_some() {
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

#[cfg(test)]
mod coordinator_mode_tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use orbyn_contracts::{
        AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode,
        CrewWorkMode, EngineCapabilities, EngineTier, PermissionMode, ProjectCrewProfile,
        ProjectCrewProfileState,
    };
    use tokio::sync::mpsc;

    use crate::CoreConfig;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
    };
    use crate::app::Core;
    use crate::error::{CoreError, Result as CoreResult};
    use crate::store::{NewProject, NewThread};
    use crate::testing::TempDir;

    struct ModeStubDriver {
        id: &'static str,
        family: &'static str,
        modes: Vec<PermissionMode>,
    }

    #[async_trait]
    impl EngineDriver for ModeStubDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: self.id.into(),
                name: self.id.into(),
                tier: EngineTier::Native,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: true,
                    managed: true,
                    skill_delivery: Vec::new(),
                    permission_modes: self.modes.clone(),
                    ..Default::default()
                },
            }
        }

        fn family(&self) -> String {
            self.family.to_owned()
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }

        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(Some(ModelCatalog::engine(Vec::new())))
        }

        async fn start_run(
            &self,
            _: RunSpec,
            _: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            Err(CoreError::Invalid("stub".into()))
        }
    }

    #[tokio::test]
    async fn coordinator_driver_mode_caps_codex_and_fx_only_in_ready_team_mode_with_writer_bot() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        core.runs.ensure_crew_bound(&core);

        let project = core
            .store
            .add_project(NewProject {
                path: "/project",
                name: "project",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "chief".into(),
                engine: "codex".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let child = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Crew @build".into(),
                engine: "codex".into(),
                model: None,
                cwd: "/project".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent.id.clone()),
                relation: Some("subagent".into()),
                scratch: false,
            })
            .unwrap();

        let codex = ModeStubDriver {
            id: "codex",
            family: "codex",
            modes: PermissionMode::ALL.to_vec(),
        };
        let fx = ModeStubDriver {
            id: "fx",
            family: "acp",
            modes: vec![
                PermissionMode::Supervised,
                PermissionMode::Auto,
                PermissionMode::FullAccess,
            ],
        };
        let claude = ModeStubDriver {
            id: "claude",
            family: "claude",
            modes: PermissionMode::ALL.to_vec(),
        };

        // 1. Unconfigured profile keeps FullAccess for Codex.
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
            PermissionMode::FullAccess
        );

        // 2. Ready Team mode + enabled Builder caps Codex & fx to Auto so actions stay gated,
        //    while leaving Claude and subagent child threads at FullAccess.
        let mut profile = ProjectCrewProfile {
            project_id: project.id.clone(),
            state: ProjectCrewProfileState::Ready,
            stale_reasons: Vec::new(),
            default_thread_mode: Some(CrewThreadMode::Team),
            work_mode: CrewWorkMode::Isolated,
            max_parallel_bots: 2,
            turn_budget: 20,
            cleanup_worktrees: true,
            max_depth: 1,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            roster: vec![CrewBotConfig {
                id: "build".into(),
                name: "Builder".into(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".into(),
                provider: "codex".into(),
                model: "default".into(),
                effort: BotEffort::High,
                worktree_isolated: true,
                enabled: true,
            }],
            updated_at: None,
        };
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();

        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
            PermissionMode::Auto
        );
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &fx, PermissionMode::FullAccess),
            PermissionMode::Auto
        );
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &claude, PermissionMode::FullAccess),
            PermissionMode::FullAccess
        );
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&child, &codex, PermissionMode::FullAccess),
            PermissionMode::FullAccess
        );

        // 3. No-Builder fallback keeps FullAccess.
        profile.roster[0].role = CrewBotRole::Reviewer;
        profile.roster[0].worktree_isolated = false;
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
            PermissionMode::FullAccess
        );

        // 4. Solo mode keeps FullAccess even with Builder enabled.
        profile.roster[0].role = CrewBotRole::Builder;
        profile.roster[0].worktree_isolated = true;
        profile.default_thread_mode = Some(CrewThreadMode::Solo);
        core.store
            .save_project_crew_profile(&profile, "test")
            .unwrap();
        assert_eq!(
            core.runs
                .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
            PermissionMode::FullAccess
        );

        core.runs.shutdown().await;
    }
}
