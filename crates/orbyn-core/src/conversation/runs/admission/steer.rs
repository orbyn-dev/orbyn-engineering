use super::super::*;

/// Longest client id a steer may carry for its message.
const MAX_STEER_MESSAGE_ID_CHARS: usize = 200;

/// The client's id for a steer, checked, or the service's own when it gave none.
fn steer_message_id(run_id: &str, given: Option<&str>) -> Result<String> {
    let Some(id) = given else {
        return Ok(format!("{run_id}:{}:prompt", new_id()));
    };
    if id.is_empty()
        || id.chars().count() > MAX_STEER_MESSAGE_ID_CHARS
        || id.chars().any(char::is_control)
    {
        return Err(CoreError::Invalid(
            "A message id must be 1 to 200 printable characters.".into(),
        ));
    }
    Ok(id.to_owned())
}

impl RunManager {
    /// Adds text to the running turn, for engines that accept it. `message_id` is the
    /// client's own id when it gave one; the result always carries the id used.
    pub fn steer(
        self: &Arc<Self>,
        thread_id: &str,
        message_id: Option<&str>,
        prompt: &str,
    ) -> Result<SteerResult> {
        check_prompt(prompt)?;
        let thread = self.store.thread(thread_id)?;
        check_person_thread(&thread)?;
        let run = thread
            .active_run
            .ok_or_else(|| CoreError::Invalid("Nothing is running to steer.".into()))?;
        if RunKind::parse(prompt) == RunKind::Compact {
            return Err(CoreError::Invalid(
                "Wait for the current run to finish before running /compact.".into(),
            ));
        }
        if matches!(run.state, RunState::Admitted | RunState::Starting) {
            return Err(CoreError::Invalid("This run is still starting.".into()));
        }
        let message_id = steer_message_id(&run.id, message_id)?;
        let input = self.lock().get(&run.id).and_then(|active| {
            if active.is_compact {
                None
            } else {
                active.input.clone()
            }
        });
        let Some(input) = input else {
            let queued = self.enqueue(thread_id, prompt, &[])?;
            // The message is queued: a failed mark must not fail the request, or a retry
            // would queue it twice.
            if let Err(error) = self
                .store
                .append_thread_event(thread_id, &steer_state(&message_id, SteerDelivery::Queued))
            {
                tracing::warn!(%error, "could not mark a queued steer");
            }
            return Ok(SteerResult {
                message_id,
                state: SteerState::Queued,
                queued_message_id: Some(queued.id),
            });
        };
        self.send_steer(
            thread_id,
            &run.id,
            &input,
            &SteerMessage {
                message_id: message_id.clone(),
                prompt: prompt.to_owned(),
            },
            "user",
            |_| {},
        )?;
        if let Some(core) = self.crew.get().and_then(std::sync::Weak::upgrade) {
            core.note_crew_human_message(thread_id);
        }
        Ok(SteerResult {
            message_id,
            state: SteerState::Delivered,
            queued_message_id: None,
        })
    }

    /// Hands `prompt` to the running turn's input and to nothing else: no queue, no new turn.
    /// False when there is no running turn that takes input. The timeline shows the text under
    /// `role`, so it is not taken for something the person typed. `handed` is told the message the
    /// engine is given, just before it is sent, so a caller whose hand-over the engine may refuse
    /// can record the id a refusal quotes back.
    pub fn steer_live(
        self: &Arc<Self>,
        thread_id: &str,
        prompt: &str,
        role: &str,
        handed: impl FnOnce(&SteerMessage),
    ) -> Result<bool> {
        self.steer_live_for(thread_id, None, prompt, role, handed)
    }

    /// Deliver to this exact run or decline. Never queue a correction for a replacement turn.
    pub(crate) fn steer_live_for(
        self: &Arc<Self>,
        thread_id: &str,
        expected_run: Option<&str>,
        prompt: &str,
        role: &str,
        handed: impl FnOnce(&SteerMessage),
    ) -> Result<bool> {
        check_prompt(prompt)?;
        let Some(run) = self.store.thread(thread_id)?.active_run else {
            return Ok(false);
        };
        if expected_run.is_some_and(|id| id != run.id || run.state != RunState::Running) {
            return Ok(false);
        }
        if matches!(run.state, RunState::Admitted | RunState::Starting) {
            return Ok(false);
        }
        let input = self.lock().get(&run.id).and_then(|active| {
            if active.is_compact {
                None
            } else {
                active.input.clone()
            }
        });
        let Some(input) = input else {
            return Ok(false);
        };
        let steer = SteerMessage {
            message_id: steer_message_id(&run.id, None)?,
            prompt: prompt.to_owned(),
        };
        Ok(self
            .send_steer(thread_id, &run.id, &input, &steer, role, handed)
            .is_ok())
    }

    fn send_steer(
        &self,
        thread_id: &str,
        run_id: &str,
        input: &tokio::sync::mpsc::UnboundedSender<SteerMessage>,
        steer: &SteerMessage,
        role: &str,
        handed: impl FnOnce(&SteerMessage),
    ) -> Result<()> {
        // The engine gets the masked text; the timeline below and a requeue keep what was typed.
        let project_id = self.store.thread(thread_id)?.project_id;
        let sent = SteerMessage {
            message_id: steer.message_id.clone(),
            prompt: self.mask_for_engine(&project_id, &steer.prompt)?,
        };
        if role == "user" {
            self.store.start_user_steer(run_id, &steer.message_id)?;
        } else {
            self.store.append_run_event(
                run_id,
                &AgUiEvent::TextMessageStart {
                    message_id: steer.message_id.clone(),
                    role: role.into(),
                },
            )?;
        }
        for event in [
            AgUiEvent::TextMessageContent {
                message_id: steer.message_id.clone(),
                delta: steer.prompt.clone(),
            },
            AgUiEvent::TextMessageEnd {
                message_id: steer.message_id.clone(),
            },
        ] {
            self.store.append_run_event(run_id, &event)?;
        }
        // Marked only once the engine took it, so a refusal or a closed run leaves it
        // plain. The mark belongs to the thread: a run that ends right here cannot reject it.
        if let Some(active) = self.lock().get_mut(run_id) {
            active
                .steers
                .insert(steer.message_id.clone(), steer.prompt.clone());
        }
        // The caller hears what the engine is given before it leaves, so a refusal it sends back at
        // once cannot arrive before the hand-over is known.
        handed(&sent);
        input.send(sent).map_err(|_| CoreError::RunClosed)?;
        // The engine has the message: a failed mark must not fail the request, or a
        // retry would send it twice. Fence to the active run so a closed run never
        // receives a late `steer.delivered` after `RUN_FINISHED`.
        match self.store.append_run_event(
            run_id,
            &steer_state(&steer.message_id, SteerDelivery::Delivered),
        ) {
            Ok(_) | Err(CoreError::RunClosed | CoreError::StaleOwner) => {}
            Err(error) => {
                tracing::warn!(%error, "could not mark a delivered steer");
            }
        }
        Ok(())
    }

    /// Asks the running engine to stop the workflow one of its tool calls launched.
    /// Acceptance is not the end: the engine reports that as the workflow's state.
    pub fn stop_workflow(&self, thread_id: &str, tool_call_id: &str, actor: &str) -> Result<()> {
        let workflow = self
            .store
            .item(
                thread_id,
                &crate::agents::driver::workflow_item_id(tool_call_id),
            )
            .map_err(|_| CoreError::NotFound("workflow".into()))?;
        if workflow.raw.get("state").and_then(Value::as_str) != Some("running") {
            return Err(CoreError::Invalid(
                "This workflow is no longer running.".into(),
            ));
        }
        let run = self.store.thread(thread_id)?.active_run;
        let Some(run) = run.filter(|run| workflow.run_id.as_deref() == Some(run.id.as_str()))
        else {
            return Err(CoreError::Invalid(
                "This workflow is no longer running.".into(),
            ));
        };
        let control = self
            .lock()
            .get(&run.id)
            .and_then(|active| active.control.clone())
            .ok_or_else(|| CoreError::Invalid("This engine cannot stop a workflow.".into()))?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "workflow.stop".into(),
            target: tool_call_id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: Some(run.id.clone()),
            detail: Value::Null,
        })?;
        let sent = control.send(RunControl::StopWorkflow {
            tool_call_id: tool_call_id.to_owned(),
        });
        if sent.is_err() {
            // The audit row came first, as every effect's does; this one records that
            // the stop never reached the engine.
            self.store.append_audit(&AuditRecord {
                actor: actor.to_owned(),
                action: "workflow.stop_failed".into(),
                target: tool_call_id.to_owned(),
                decision: None,
                source: "system".into(),
                thread_id: Some(thread_id.to_owned()),
                run_id: Some(run.id.clone()),
                detail: Value::Null,
            })?;
            return Err(CoreError::RunClosed);
        }
        Ok(())
    }

    /// A workflow this run launched still runs, as its driver last reported.
    pub(in crate::conversation::runs) fn workflow_running(
        &self,
        thread_id: &str,
        run_id: &str,
    ) -> bool {
        self.store.run_items(thread_id, run_id).is_ok_and(|items| {
            items.iter().any(|item| {
                item.kind == "workflow"
                    && item.raw.get("state").and_then(Value::as_str) == Some("running")
            })
        })
    }
}
