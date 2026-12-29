use super::*;

mod checks;
mod queue;
mod steer;
mod writer_recovery;

/// A saved specialist or side transcript can be inspected, but messages
/// must enter through the coordinator. Internal launches have their own actor.
pub(crate) fn check_person_thread(thread: &Thread) -> Result<()> {
    if matches!(
        thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.relation.as_deref()),
        Some("subagent" | "crew" | "side")
    ) {
        return Err(CoreError::Invalid(
            "This conversation is read-only. Message the Chief of Staff in the parent thread."
                .into(),
        ));
    }
    Ok(())
}

impl RunManager {
    pub fn channel_mode(&self, thread: &str) -> crate::store::ChannelMode {
        let Some(core) = self.crew.get().and_then(Weak::upgrade) else {
            return crate::store::ChannelMode::default();
        };
        crate::store::ChannelMode {
            enabled: core.crew_enabled(),
            live: core.crew.channels.thread_mode(thread),
        }
    }

    pub fn replay_run(&self, thread: &str, key: &crate::SendAttempt) -> Result<Option<Run>> {
        key.replay_run(&self.store, thread)
    }

    pub fn replay_queue(
        &self,
        thread: &str,
        key: &crate::SendAttempt,
        prompt: &str,
    ) -> Result<Option<QueuedMessage>> {
        key.replay_queue(&self.store, thread, prompt)
    }

    /// Admits a run and starts it. The `202` reply and the first events can
    /// reach a client in either order; both are consistent with the log.
    pub fn admit(self: &Arc<Self>, thread_id: &str, prompt: &str, actor: &str) -> Result<Run> {
        self.admit_with(thread_id, prompt, &[], actor)
    }

    pub fn admit_with(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        actor: &str,
    ) -> Result<Run> {
        self.admit_asked(
            thread_id,
            prompt,
            attachments,
            actor,
            false,
            None,
            None,
            None,
        )
    }

    /// `admit_with`, for a send that asks for a typed result (M20).
    pub fn admit_with_result(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        actor: &str,
        result: Option<result::ResultRequest>,
    ) -> Result<Run> {
        self.admit_once(thread_id, prompt, attachments, actor, result, None)
    }

    pub fn admit_once(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        actor: &str,
        result: Option<result::ResultRequest>,
        attempt: Option<&crate::store::SendAttempt>,
    ) -> Result<Run> {
        self.admit_asked(
            thread_id,
            prompt,
            attachments,
            actor,
            false,
            result,
            None,
            attempt,
        )
    }

    /// The person's one turn without approvals on an engine that never asks: the thread's saved mode is not read and not
    /// changed, so the next send is refused again. The notice still applies. One audit row, written before the run exists.
    pub fn admit_without_approvals(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        actor: &str,
    ) -> Result<Run> {
        let thread = self.store.thread(thread_id)?;
        let driver = self.engines.driver(&thread.engine)?;
        let descriptor = driver.descriptor();
        if !crate::agents::permission_modes::never_asks(&descriptor.capabilities.permission_modes) {
            return Err(CoreError::Unsupported(format!(
                "{} asks before it acts, so there is nothing to run without.",
                descriptor.name
            )));
        }
        self.check_never_asks(&thread, true)?;
        self.store.append_audit(&crate::store::AuditRecord {
            actor: actor.to_owned(),
            action: "thread.send_without_approvals".into(),
            target: thread.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: json!({ "engine": thread.engine, "project_id": thread.project_id }),
        })?;
        self.admit_asked(
            thread_id,
            prompt,
            attachments,
            actor,
            true,
            None,
            None,
            None,
        )
    }

    /// The plan request and the lead run share a transaction and a single person-authorized actor.
    pub fn admit_crew_goal(
        self: &Arc<Self>,
        thread: &str,
        prompt: &str,
        goal: &orbyn_contracts::CrewGoal,
        expected: Option<&str>,
    ) -> Result<Run> {
        self.admit_asked(
            thread,
            prompt,
            &[],
            "person:crew_goal",
            false,
            None,
            Some((goal, expected)),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn admit_asked(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        actor: &str,
        once_without_approvals: bool,
        result: Option<result::ResultRequest>,
        goal: Option<(&orbyn_contracts::CrewGoal, Option<&str>)>,
        attempt: Option<&crate::store::SendAttempt>,
    ) -> Result<Run> {
        check_prompt(prompt)?;
        self.refuse_background_lead(thread_id)?;
        let thread = self.store.thread(thread_id)?;
        if matches!(actor, "user" | "person:crew_goal") {
            check_person_thread(&thread)?;
        }
        self.check_goal_action(&thread, prompt)?;
        self.check_compact(&thread, prompt, attachments, false)?;
        self.check_never_asks(&thread, once_without_approvals)?;
        self.attachment_files(thread_id, attachments)?;
        self.engines
            .check_selection(&thread.engine, &selection::of_thread(&thread))?;
        let root = self.workspace.root()?;
        let (run, replayed) = self.workspace.admit_with(|| {
            self.check_console(thread_id)?;
            self.engines.admit_with(&thread.engine, || {
                self.store.admit_prepared_once(
                    Admission {
                        thread_id,
                        prompt,
                        actor,
                    },
                    attachments,
                    goal,
                    attempt,
                )
            })
        })?;
        if replayed {
            return Ok(run);
        }
        if let Some(request) = result {
            self.results
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(run.id.clone(), request);
        }
        if !actor.starts_with("system:")
            && actor != "crew"
            && let Some(core) = self.crew.get().and_then(std::sync::Weak::upgrade)
        {
            core.note_crew_human_message(thread_id);
        }
        if let Err(error) = self.launch(
            thread,
            run.clone(),
            prompt.to_owned(),
            attachments,
            &root,
            actor,
        ) {
            self.results
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&run.id);
            return Err(error);
        }
        Ok(run)
    }

    /// Retry only the immutable input and project action captured for this run.
    pub(crate) fn retry_preparation(
        self: &Arc<Self>,
        thread_id: &str,
        failed_run: &str,
        actor: &str,
        capture: &crate::project::project_setup::PreparationCapture,
        spawn: impl FnOnce(&Thread, &orbyn_contracts::ProjectScript) -> Result<()>,
    ) -> Result<Run> {
        let mut thread = self.store.thread(thread_id)?;
        thread.engine.clone_from(&capture.engine);
        thread.model.clone_from(&capture.selection.model);
        thread.effort.clone_from(&capture.selection.effort);
        thread.options.clone_from(&capture.selection.options);
        self.check_goal_action(&thread, &capture.prompt)?;
        self.check_never_asks(&thread, false)?;
        self.engines
            .check_selection(&thread.engine, &selection::of_thread(&thread))?;
        let root = self.workspace.root()?;
        let retry = self.workspace.admit_with(|| {
            self.check_console(thread_id)?;
            self.engines.admit_with(&capture.engine, || {
                self.engines.check_enabled(&capture.engine)?;
                self.engines
                    .driver(&capture.engine)?
                    .check_launch_available()?;
                self.engines
                    .check_selection(&capture.engine, &capture.selection)?;
                self.store
                    .retry_preparation(thread_id, failed_run, actor, capture)
            })
        })?;
        let run = retry.run;
        let thread = retry.thread;
        // Register cancellation before any project process can be created. The
        // setup manager's launch/cancel lock fences a stop that wins this race.
        if let Err(error) = self.launch(
            thread.clone(),
            run.clone(),
            retry.prompt,
            &retry.attachments,
            &root,
            actor,
        ) {
            self.setups.fail_preparation(thread_id, &run.id);
            let _ = self.close_run(
                &run.id,
                RunState::Failed,
                Some(&error.public_message()),
                None,
            );
            return Err(error);
        }
        if let Err(error) = spawn(&thread, &retry.script) {
            self.setups.fail_preparation(thread_id, &run.id);
            tracing::warn!(%error, "could not retry project preparation");
        }
        Ok(run)
    }

    pub(super) fn launch(
        self: &Arc<Self>,
        thread: Thread,
        run: Run,
        prompt: String,
        attachments: &[String],
        root: &Path,
        actor: &str,
    ) -> Result<()> {
        let is_compact = RunKind::parse(&prompt) == RunKind::Compact;
        if thread.engine != crate::agents::selection::HARNESS {
            self.store
                .check_image_destination(&thread.id, attachments, None)?;
        }
        let (mut files, sent) = self.attachment_files(&thread.id, attachments)?;
        // Direct-message worker launches hand native image paths to their run; queued attachment
        // ids stay the ordinary path. Images are masked-copy-exempt and keep their stored path.
        files.extend(self.take_worker_files(&thread.id));
        let title_prompt = prompt.clone();
        let prompt = Self::snapshot_prompt(prompt, &sent);
        // One row per send that carries a Snap Shot. Names and sizes only: what the window
        // held is on the attachment, and the title is not written to the audit log.
        {
            let snapshots: Vec<(&str, usize)> = sent
                .iter()
                .filter_map(|attachment| match &attachment.source {
                    Some(AttachmentSource::SnapShot {
                        app_name,
                        accessible_text,
                        ..
                    }) => Some((
                        app_name.as_str(),
                        accessible_text
                            .as_deref()
                            .map_or(0, |text| text.chars().count()),
                    )),
                    _ => None,
                })
                .collect();
            if !snapshots.is_empty() {
                self.store.append_audit(&AuditRecord {
                    actor: actor.to_owned(),
                    action: "snapshot.attached".into(),
                    target: thread.id.clone(),
                    decision: None,
                    source: "user".into(),
                    thread_id: Some(thread.id.clone()),
                    run_id: Some(run.id.clone()),
                    detail: json!({
                        "app_names": snapshots.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                        "sizes": snapshots.iter().map(|(_, size)| *size).collect::<Vec<_>>(),
                    }),
                })?;
            }
        }
        // Written before the engine starts, so a transcript can show what the
        // message carried without asking the engine or the composer.
        if !sent.is_empty() {
            self.store.append_run_event(
                &run.id,
                &AgUiEvent::Custom {
                    name: "user.attachments".into(),
                    value: json!({ "attachments": sent }),
                },
            )?;
        }
        let driver = self.engines.driver(&thread.engine)?;
        let (_, from_checkout) = engine_start(
            driver.as_ref(),
            driver.descriptor().tier == EngineTier::Native,
            root,
            Path::new(&thread.cwd),
            self.store.engine_session(&thread.id)?.as_deref(),
        );
        let scope = write_scope(&self.data_dir, root, Path::new(&thread.cwd), from_checkout);
        let preparation_retry = self.store.is_preparation_retry(&run.id)?;
        let stops = Stops::default();
        // Registered before the task starts, so a cancel cannot miss it.
        self.lock().insert(
            run.id.clone(),
            ActiveRun {
                stops: stops.clone(),
                task: None,
                input: None,
                control: None,
                steers: HashMap::new(),
                is_compact,
            },
        );
        if let Some(core) = self.crew.get().and_then(Weak::upgrade) {
            core.note_crew_channel_run_admitted(&thread.id, &run.id);
        }
        if !preparation_retry {
            self.remember_selection(&thread);
        }
        let manager = self.clone();
        let thread_id = thread.id.clone();
        let task = tokio::spawn({
            let run_id = run.id.clone();
            async move {
                // Automatic context recovery can only admit plain text. Never replay
                // an expanded snapshot prompt without its image or other files.
                let recovery_prompt = files.is_empty().then(|| prompt.clone());
                let supervised = {
                    let manager = manager.clone();
                    let run_id = run_id.clone();
                    tokio::spawn(async move {
                        manager
                            .execute(thread, run_id, prompt, title_prompt, files, scope, stops)
                            .await;
                    })
                };
                // A panic in the run must not strand it as active.
                if supervised.await.is_err() {
                    let _ = manager.close_run(
                        &run_id,
                        RunState::Failed,
                        Some("The run stopped unexpectedly."),
                        None,
                    );
                }
                manager.lock().remove(&run_id);
                manager.drain(&thread_id);
                manager.report_to_parent(&thread_id, &run_id);
                manager.crew_run_ended(&thread_id, &run_id);
                // Slice 3: bounded host trigger / rejection retry after the run is closed and
                // drained. Runs directly on the manager; no Core handle or scheduler is needed.
                manager
                    .recovery_after_run(&thread_id, &run_id, recovery_prompt.as_deref())
                    .await;
            }
        });
        if let Some(active) = self.lock().get_mut(&run.id) {
            active.task = Some(task);
        }
        Ok(())
    }

    /// A thread's first message names it, in the background, so the run does not
    /// wait for it and a failure leaves the default title and nothing else.
    pub(in crate::conversation::runs) fn title_new_thread(
        self: &Arc<Self>,
        thread: &Thread,
        prompt: &str,
    ) {
        let delegated = thread
            .lifecycle
            .as_ref()
            .is_some_and(|l| l.relation.as_deref() == Some("subagent"));
        let wanted = thread.title == titles::NEW_THREAD_TITLE
            && !delegated
            && RunKind::parse(prompt) == RunKind::Turn
            && self
                .store
                .run_count(&thread.id)
                .is_ok_and(|count| count == 1)
            && titles::auto_titles_on(&self.store, &thread.project_id);
        if !wanted {
            return;
        }
        let Ok(driver) = self.engines.driver(&thread.engine) else {
            return;
        };
        let (store, engines) = (self.store.clone(), self.engines.clone());
        let (thread, message) = (thread.clone(), titles::first_message(prompt));
        tokio::spawn(async move {
            let call = TitleCall {
                thread: &thread,
                conversation: &message,
                actor: "system:title",
                source: "system",
            };
            if let Err(error) =
                titles::generate_title(&store, &engines, driver.as_ref(), call).await
            {
                tracing::debug!(%error, "could not title a new thread");
            }
        });
    }

    /// What a person chose carries to new threads on this engine. A delegated
    /// thread's choices are the parent's, not theirs.
    fn remember_selection(&self, thread: &Thread) {
        let relation = thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.relation.as_deref());
        if relation == Some("subagent") {
            return;
        }
        let chosen = selection::of_thread(thread);
        if let Err(error) = self.store.remember_selection(&thread.engine, &chosen) {
            tracing::debug!(%error, "could not remember a selection");
        }
    }
}
