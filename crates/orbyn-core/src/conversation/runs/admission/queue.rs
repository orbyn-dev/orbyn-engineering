use super::super::*;

enum QueueSource<'a> {
    Message,
    Keyed(&'a crate::store::SendAttempt),
    CrewNote,
    Scheduled(
        &'a orbyn_contracts::ScheduledTask,
        &'a Thread,
        Option<&'a str>,
    ),
}

impl RunManager {
    /// Starts the next queued message if the thread is free. A failure leaves
    /// the message queued, so nothing typed is lost.
    pub fn drain(self: &Arc<Self>, thread_id: &str) {
        if let Err(error) = self.try_drain(thread_id) {
            tracing::warn!(%error, "could not start the next queued message");
        }
    }

    fn try_drain(self: &Arc<Self>, thread_id: &str) -> Result<()> {
        let thread = self.store.thread(thread_id)?;
        // A refused message stays queued, as every other start failure leaves it.
        if !self.store.list_queue(thread_id)?.is_empty() {
            self.check_never_asks(&thread, false)?;
        }
        let root = self.workspace.root()?;
        let next = self.workspace.admit_with(|| {
            self.check_console(thread_id)?;
            self.engines.admit_with(&thread.engine, || {
                self.store
                    .admit_next_in_mode(thread_id, "user", self.channel_mode(thread_id))
            })
        })?;
        if let Some((run, message)) = next {
            // The message's own selection reached the thread with its admission.
            let thread = self.store.thread(thread_id)?;
            self.launch(
                thread,
                run,
                message.prompt,
                &message.attachment_ids,
                &root,
                "user",
            )?;
        }
        Ok(())
    }

    /// Queues a message and starts it at once if the thread is idle.
    pub fn enqueue(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
    ) -> Result<QueuedMessage> {
        self.enqueue_with(thread_id, prompt, attachments, &ModelSelection::default())
    }

    /// `enqueue`, with what the message sets on the thread when it starts. A value
    /// the model does not offer is refused here, so nothing waits in line to fail.
    pub fn enqueue_with(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        wanted: &ModelSelection,
    ) -> Result<QueuedMessage> {
        check_person_thread(&self.store.thread(thread_id)?)?;
        self.enqueue_asked(thread_id, prompt, attachments, wanted, QueueSource::Message)
    }

    pub fn enqueue_once(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        wanted: &ModelSelection,
        attempt: &crate::store::SendAttempt,
    ) -> Result<QueuedMessage> {
        check_person_thread(&self.store.thread(thread_id)?)?;
        self.enqueue_asked(
            thread_id,
            prompt,
            attachments,
            wanted,
            QueueSource::Keyed(attempt),
        )
    }

    /// Initial work, follow-ups and verification retries from the coordinator.
    /// The person transport must use enqueue_with, which checks the recipient.
    pub(crate) fn enqueue_delegated(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        wanted: &ModelSelection,
    ) -> Result<QueuedMessage> {
        self.enqueue_asked(thread_id, prompt, &[], wanted, QueueSource::Message)
    }

    /// Queues a message Crew itself asks the lead to read: a task's result, a review, or a start
    /// it refused. The run that starts from it is judged by what the lead leaves behind, not by
    /// what it says, because the person did not send it (docs/engine-run-contract.md).
    pub fn enqueue_crew_note(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
    ) -> Result<QueuedMessage> {
        self.enqueue_asked(
            thread_id,
            prompt,
            attachments,
            &ModelSelection::default(),
            QueueSource::CrewNote,
        )
    }

    pub(crate) fn enqueue_scheduled(
        self: &Arc<Self>,
        task: &orbyn_contracts::ScheduledTask,
        bound: &Thread,
        prompt: &str,
        prerequisite_state: Option<&str>,
    ) -> Result<QueuedMessage> {
        check_person_thread(bound)?;
        self.enqueue_asked(
            &bound.id,
            prompt,
            &[],
            &ModelSelection::default(),
            QueueSource::Scheduled(task, bound, prerequisite_state),
        )
    }

    fn enqueue_asked(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        attachments: &[String],
        wanted: &ModelSelection,
        source: QueueSource<'_>,
    ) -> Result<QueuedMessage> {
        check_prompt(prompt)?;
        self.refuse_background_lead(thread_id)?;
        let thread = self.store.thread(thread_id)?;
        if thread
            .lifecycle
            .as_ref()
            .and_then(|l| l.archived_at.as_ref())
            .is_some()
        {
            return Err(CoreError::ThreadArchived);
        }
        self.check_goal_action(&thread, prompt)?;
        self.check_compact(&thread, prompt, attachments, true)?;
        self.check_never_asks(&thread, false)?;
        self.attachment_files(thread_id, attachments)?;
        let chosen = selection::merged_for(&thread.engine, &selection::of_thread(&thread), wanted);
        self.engines.check_selection(&thread.engine, &chosen)?;
        let mut replayed = false;
        let message = self
            .workspace
            .with_thread_checkout(thread_id, || match source {
                QueueSource::CrewNote => {
                    self.store
                        .enqueue_crew_note(thread_id, prompt, attachments, wanted)
                }
                QueueSource::Keyed(attempt) => {
                    let (item, replay) =
                        self.store
                            .enqueue_once(thread_id, prompt, attachments, wanted, attempt)?;
                    replayed = replay;
                    Ok(item)
                }
                QueueSource::Message => self.store.enqueue(thread_id, prompt, attachments, wanted),
                QueueSource::Scheduled(task, bound, prerequisite_state) => self
                    .store
                    .enqueue_task_with_prerequisite(task, bound, prompt, prerequisite_state),
            })?;
        if replayed {
            return Ok(message);
        }
        if !matches!(source, QueueSource::CrewNote)
            && let Some(core) = self.crew.get().and_then(std::sync::Weak::upgrade)
        {
            core.note_crew_human_message(thread_id);
        }
        self.drain(thread_id);
        Ok(message)
    }

    /// Sends one queued message next. A running turn is stopped for it.
    pub fn send_now(self: &Arc<Self>, id: &str) -> Result<()> {
        check_person_thread(&self.store.thread(&self.store.queued(id)?.thread_id)?)?;
        let message = self.store.mark_urgent(id)?;
        match self.store.thread(&message.thread_id)?.active_run {
            Some(run) => self.cancel(&run.id),
            None => {
                self.drain(&message.thread_id);
                Ok(())
            }
        }
    }

    pub fn resume_queue(self: &Arc<Self>, thread_id: &str) -> Result<()> {
        check_person_thread(&self.store.thread(thread_id)?)?;
        self.store.release_queue(thread_id)?;
        self.drain(thread_id);
        Ok(())
    }
}
