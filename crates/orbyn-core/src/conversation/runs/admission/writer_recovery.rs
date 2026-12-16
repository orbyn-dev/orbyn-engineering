use super::super::*;

impl RunManager {
    /// Retry the failed message on its existing session or a fresh session by explicit choice.
    pub fn recover_writer_session(
        self: &Arc<Self>,
        thread_id: &str,
        failed_run: &str,
        fresh: bool,
        actor: &str,
    ) -> Result<Run> {
        let thread = self.store.thread(thread_id)?;
        if self.engines.driver(&thread.engine)?.family() != "codex" {
            return Err(CoreError::Invalid(
                "This recovery is only available for Codex.".into(),
            ));
        }
        let input = self
            .store
            .writer_recovery_input(thread_id, failed_run, &thread.engine)?;
        check_prompt(&input.prompt)?;
        self.refuse_background_lead(thread_id)?;
        self.check_goal_action(&thread, &input.prompt)?;
        self.check_compact(&thread, &input.prompt, &input.attachments, false)?;
        self.check_never_asks(&thread, false)?;
        self.attachment_files(thread_id, &input.attachments)?;
        self.engines
            .check_selection(&thread.engine, &selection::of_thread(&thread))?;
        // Keep later Crew results, while the failed prompt is sent only as new input.
        let handoff = if fresh {
            Some(self.store.handoff_excluding_runs(
                thread_id,
                input.latest_seq,
                &input.exclude_runs,
            )?)
        } else {
            None
        };
        let root = self.workspace.root()?;
        let run = self.workspace.admit_with(|| {
            self.check_console(thread_id)?;
            self.engines.admit_with(&thread.engine, || {
                self.store
                    .admit_writer_recovery(thread_id, failed_run, &input, actor)
            })
        })?;
        if let Some(handoff) = handoff {
            if let Err(error) = self.store.set_run_handoff(&run.id, &handoff) {
                let _ = self.close_run(
                    &run.id,
                    RunState::Failed,
                    Some(&error.public_message()),
                    None,
                );
                return Err(error);
            }
            if let Err(error) = self.store.note_thread_event(
                thread_id,
                "engine.session_restarted",
                json!({"reason":"writer_conflict"}),
            ) {
                let _ = self.close_run(
                    &run.id,
                    RunState::Failed,
                    Some(&error.public_message()),
                    None,
                );
                return Err(error);
            }
        }
        if let Err(error) = self.launch(
            thread,
            run.clone(),
            input.prompt,
            &input.attachments,
            &root,
            actor,
        ) {
            let _ = self.close_run(
                &run.id,
                RunState::Failed,
                Some(&error.public_message()),
                None,
            );
            return Err(error);
        }
        Ok(run)
    }
}
