use super::super::*;
use super::helpers::{NO_REPLY, shows_work, split_leftover};
use super::pump_events::{PumpState, route_for_thread};
use super::trackers::{HumanWaitTracker, InFlightTools, LastStepTracker, NativeReads};

impl RunManager {
    /// Commits engine events in order until the engine finishes or the run is
    /// cancelled, then brings the engine down before reporting the outcome.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn pump(
        &self,
        thread: &Thread,
        scope: &RunScope,
        handle: RunHandle,
        mut events: mpsc::Receiver<EngineEvent>,
        retry: bool,
        stops: &Stops,
        expects_reply: bool,
        is_compact: bool,
        chief_comms_mode: orbyn_contracts::ChiefCommsMode,
        is_nudge_turn: bool,
    ) -> EngineOutcome {
        let cancel = &stops.cancel;
        let mut cancelling = false;
        let last_context_window =
            if thread.engine == crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID {
                None
            } else {
                self.store
                    .usage(&thread.id)
                    .ok()
                    .flatten()
                    .and_then(|u| u.context_window)
            };
        let whole = crate::settings::preferences::stored_preference(
            &self.store,
            "response_streaming_mode",
            Some(&thread.project_id),
        )
        .is_ok_and(|mode| mode == "turn");
        // What this run was asked to return (M20), and the assistant's words as they go by.
        let request = self
            .results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&scope.run_id)
            .cloned();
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
        let native_skill_route = self
            .engines
            .driver(&thread.engine)
            .ok()
            .is_some_and(|driver| {
                driver
                    .descriptor()
                    .capabilities
                    .skill_delivery
                    .contains(&orbyn_contracts::SkillDelivery::NativeSkillRoot)
            });
        let wait_tracker = HumanWaitTracker::new(crew.clone(), scope.thread_id.clone());
        let scratchpad =
            (chief_comms_mode == orbyn_contracts::ChiefCommsMode::ToolOnly).then(|| {
                crate::crew::channel_runner::chief_comms::ChiefScratchpad::new(scope.run_id.clone())
            });
        let mut state = PumpState {
            replied: false,
            user_messages: std::collections::HashSet::new(),
            last_context_window,
            emitted_compacting: false,
            compacted: false,
            compaction_failed: false,
            compacted_after_tokens: None,
            shaper: EventShaper::new(whole),
            request,
            answer: result::AnswerText::default(),
            link_collector: link_scan::LinkCollector::default(),
            crew,
            wait_tracker,
            in_flight_tools: InFlightTools::default(),
            last_step: LastStepTracker::default(),
            native_reads: NativeReads::new(native_skill_route),
            is_compact,
            chief_comms_mode,
            is_nudge_turn,
            scratchpad,
            requests: Default::default(),
            saw_context_usage: false,
            recovery: Default::default(),
            recovery_generation: match crate::agents::context_recovery::current_generation(
                &self.store,
                &thread.id,
                Some(&scope.run_id),
            ) {
                Ok(generation) => generation,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        thread = %thread.id,
                        run = %scope.run_id,
                        "could not compute initial recovery generation"
                    );
                    crate::agents::context_recovery::generation_for(
                        &thread.engine,
                        &thread.id,
                        None,
                        Some(&scope.run_id),
                    )
                }
            },
        };
        let recovery_route = route_for_thread(self, thread);
        if let Err(error) = crate::agents::context_recovery::observe_start(
            &self.store,
            thread,
            &scope.run_id,
            &recovery_route,
        ) {
            tracing::debug!(%error, "could not record the compaction route owner");
        }
        if is_compact
            && let Err(error) = crate::agents::context_recovery::record_manual(
                &self.store,
                thread,
                &scope.run_id,
                &recovery_route,
            )
        {
            tracing::debug!(%error, "could not record a manual compaction request");
        }
        let early_outcome = if is_compact {
            let compacting = AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": "manual" }),
            };
            if let Some(core) = &state.crew {
                core.crew_channel_observe_event(&scope.thread_id, &compacting);
            }
            let err = self.write_events(scope, vec![compacting]);
            if err.is_none() {
                state.emitted_compacting = true;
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
        let mut stalled_base: Option<String> = None;
        let outcome = if let Some(early) = early_outcome {
            early
        } else {
            loop {
                let text_due = state.shaper.due();
                let scratch_due = state.scratchpad.as_ref().and_then(|s| s.due());
                tokio::select! {
                    biased;
                    () = stops.force.cancelled() => {
                        cancelling = true;
                        break EngineOutcome::Cancelled;
                    }
                    () = cancel.cancelled(), if !cancelling => {
                        cancelling = true;
                        let _ = self.write_events(scope, state.shaper.flush());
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
                    () = &mut silence, if delegated && !cancelling && state.in_flight_tools.is_empty() => {
                        // Waiting on a person is not silence.
                        // A turn held open for a quiet workflow is waiting, not stuck.
                        let waiting = self.store.run(&scope.run_id).is_ok_and(|run| {
                            run.state == RunState::AwaitingApproval
                        }) || self.workflow_running(&thread.id, &scope.run_id);
                        silence.as_mut().reset(tokio::time::Instant::now() + SILENCE_LIMIT);
                        if !waiting {
                            let base: String =
                                "This delegated run stopped responding, so it was ended.".into();
                            stalled_base = Some(base.clone());
                            break EngineOutcome::Failed(base);
                        }
                    }
                    () = &mut tool_deadline, if delegated && !cancelling && !state.in_flight_tools.is_empty() => {
                        let waiting = self.store.run(&scope.run_id).is_ok_and(|run| {
                            run.state == RunState::AwaitingApproval
                        }) || self.workflow_running(&thread.id, &scope.run_id);
                        if waiting {
                            tool_deadline
                                .as_mut()
                                .reset(tokio::time::Instant::now() + TOOL_SILENCE_LIMIT);
                        } else {
                            let base = state.in_flight_tools.stalled_message();
                            stalled_base = Some(base.clone());
                            break EngineOutcome::Failed(base);
                        }
                    }
                    () = &mut tool_heartbeat, if !cancelling && !state.in_flight_tools.is_empty() => {
                        let now = tokio::time::Instant::now();
                        tool_heartbeat
                            .as_mut()
                            .reset(now + TOOL_HEARTBEAT_INTERVAL);
                        let heartbeat = state.in_flight_tools.heartbeat_event(now);
                        if let Some(core) = &state.crew {
                            core.crew_channel_observe_event(&scope.thread_id, &heartbeat);
                        }
                        if let Some(outcome) = self.write_events(scope, vec![heartbeat]) {
                            break outcome;
                        }
                    }
                    () = sleep_until_due(text_due), if text_due.is_some() => {
                        if let Some(outcome) = self.write_events(scope, state.shaper.flush()) {
                            break outcome;
                        }
                    }
                    () = sleep_until_due(scratch_due), if scratch_due.is_some() => {
                        if let Some(outcome) = state.flush_scratchpad(self, scope) {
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
                        if !matches!(event, EngineEvent::Agui(_)) {
                            if let Some(outcome) = self.write_events(scope, state.shaper.flush()) {
                                break outcome;
                            }
                            if let Some(outcome) = state.flush_scratchpad(self, scope) {
                                break outcome;
                            }
                        }
                        state.replied |= shows_work(&event, &mut state.user_messages) && own_turn;
                        match event {
                            EngineEvent::Agui(event) => {
                                state.observe_agui_timers(
                                    &event,
                                    own_turn,
                                    tool_heartbeat.as_mut(),
                                    tool_deadline.as_mut(),
                                );
                                if let Some(core) = &state.crew {
                                    state.native_reads.observe(&event, own_turn, core, &scope.run_id, thread);
                                }
                                if let Some(outcome) = state.handle_agui_event(self, thread, scope, event, own_turn) {
                                    break outcome;
                                }
                            }
                            EngineEvent::SteerFailed(steer) => {
                                self.requeue_steer(scope, &steer);
                                // If the crew bus handed this text live, its record is corrected now:
                                // the text really goes with the next turn. A steer the bus did not hand
                                // over writes no delivery row.
                                if let Some(core) = &state.crew {
                                    core.crew_steer_failed(&scope.thread_id, &steer);
                                }
                            }
                            EngineEvent::Limited { resets_at } => {
                                self.limit_signals().insert(scope.run_id.clone(), resets_at);
                            }
                            EngineEvent::Session(session) => {
                                if let Err(error) = self.store.set_engine_session(&scope.run_id, &session) {
                                    tracing::warn!(%error, "could not store the engine session");
                                } else {
                                    if self.store.run_owns_engine(&scope.run_id).unwrap_or(false) {
                                        super::transition_policy::record_session_watermark(
                                            &self.store,
                                            &thread.id,
                                            &scope.engine,
                                            &session,
                                        );
                                    }
                                    match crate::agents::context_recovery::current_generation(
                                        &self.store,
                                        &thread.id,
                                        Some(&scope.run_id),
                                    ) {
                                        Ok(current) => {
                                            // A run that started without a session adopts its first one; a later
                                            // session change is a reset, so keep the generation the observed
                                            // episode belongs to and let a late terminal record stale_generation.
                                            if state.recovery_generation.starts_with("fresh:") {
                                                state.recovery_generation = current.clone();
                                            }
                                            if state.recovery_generation == current {
                                                let route = route_for_thread(self, thread);
                                                if let Err(error) = crate::agents::context_recovery::observe_session(
                                                    &self.store,
                                                    thread,
                                                    &scope.run_id,
                                                    &route,
                                                ) {
                                                    tracing::debug!(%error, "could not record the compaction route owner");
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            tracing::warn!(
                                                %error,
                                                thread = %thread.id,
                                                run = %scope.run_id,
                                                "could not compute recovery generation for session"
                                            );
                                        }
                                    }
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
                                    && let Some(core) = &state.crew
                                {
                                    core.guard_exit_seen(&scope.thread_id, &item);
                                }
                            }
                            EngineEvent::Files(paths) => {
                                crate::conversation::file_changes::finished(&self.store, scope, &paths).await;
                            }
                            EngineEvent::ResponsesSettings(settings) => {
                                if own_turn && thread.engine == crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID
                                    && let Err(error) = self.store.append_run_event(
                                        &scope.run_id, &super::selection::responses_event(settings, retry),
                                    ) {
                                    tracing::warn!(%error, "could not record Responses settings");
                                }
                            }
                            EngineEvent::Usage(usage) => {
                                if let Some(outcome) = state.handle_usage_event(self, thread, scope, usage) {
                                    break outcome;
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
                                let tracker = state.wait_tracker.clone();
                                tokio::spawn(async move {
                                    let crate::agents::driver::QuestionAsk {
                                        questions,
                                        reply,
                                        cancel,
                                    } = ask;
                                    let answers = desk
                                        .ask_with_wait(
                                            &run_id,
                                            questions,
                                            cancel.as_ref(),
                                            |waiting| {
                                                tracker.observe(waiting);
                                            },
                                        )
                                        .await;
                                    let _ = reply.send(answers);
                                });
                            }
                            EngineEvent::Permission(request) => {
                                self.answer(scope, request, state.wait_tracker.clone());
                            }
                            EngineEvent::McpApp(app) => {
                                if let Some(marker) = self.store_app(&thread.id, &app)
                                    && let Some(outcome) = self.write_events(scope, state.shaper.push(marker))
                                {
                                    break outcome;
                                }
                            }
                            EngineEvent::Leftover(_) => {}
                            EngineEvent::Finished(EngineOutcome::Completed)
                                if expects_reply
                                    && !state.replied
                                    && state.chief_comms_mode
                                        != orbyn_contracts::ChiefCommsMode::ToolOnly =>
                            {
                                break EngineOutcome::Failed(NO_REPLY.into());
                            }
                            EngineEvent::Finished(outcome) => break outcome,
                        }
                    }
                }
            }
        };
        state
            .finalize(
                self,
                thread,
                scope,
                handle,
                events,
                stops,
                outcome,
                cancelling,
                stalled_base,
            )
            .await
    }

    /// Writes events in order in a single store transaction. Returns how the run ends if it can no longer write.
    pub(crate) fn write_events(
        &self,
        scope: &RunScope,
        events: Vec<AgUiEvent>,
    ) -> Option<EngineOutcome> {
        let filtered: Vec<AgUiEvent> = events
            .into_iter()
            .filter(|event| {
                // Only the service may attest a skill read, context, plan, attachment block,
                // worker outcome, monitoring notice delivery/clearance or restored-context record.
                !matches!(event, AgUiEvent::Custom { name, .. } if service_attested(name))
            })
            .collect();
        self.write_service_events(scope, filtered)
    }

    /// Persists Core-constructed, service-attested events directly to the run log in one batch
    /// transaction without applying the engine-spoof `service_attested` drop filter.
    pub(crate) fn write_service_events(
        &self,
        scope: &RunScope,
        events: Vec<AgUiEvent>,
    ) -> Option<EngineOutcome> {
        if events.is_empty() {
            return None;
        }
        match self.store.append_run_events(&scope.run_id, &events) {
            Ok(_) => None,
            Err(CoreError::RunClosed | CoreError::StaleOwner) => Some(EngineOutcome::Cancelled),
            Err(error) => Some(EngineOutcome::Failed(error.public_message())),
        }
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
                cancel,
            } = request;
            let ask = ActionAsk {
                kind,
                target,
                summary,
                detail,
                paths,
            };
            let verdict = gate
                .request_with_wait(&scope, ask, cancel.as_ref(), |waiting| {
                    tracker.observe(waiting);
                })
                .await;
            let _ = reply.send(verdict);
        });
    }
}

/// Custom event names only the service may write; a provider/engine copy is dropped by
/// [`RunManager::write_events`] so an engine cannot forge an audit, restore or context record.
pub(super) fn service_attested(name: &str) -> bool {
    matches!(
        name,
        "skill.loaded"
            | "skill.partial"
            | "skill.unavailable"
            | "skill.inventory"
            | "skill.inventory.shown"
            | "context.injection"
            | "context.recovery"
            | "instructions.read"
            | "engine.selection"
            | "engine.routing"
            | "engine.responses_settings"
            | "session_plan.prepared"
            | "session_plan.included"
            | "crew.bot_result"
            | "crew.monitoring"
            | "crew_attachments"
            | "crew.plan_restore"
            | "crew.context_restore"
            | "crew.delegated_work"
            | "crew.delegated_work.shown"
            | "crew.wake_suppressed"
            | orbyn_contracts::CHIEF_COMMS_MODE_EVENT
            | orbyn_contracts::CHIEF_MESSAGE_EVENT
            | orbyn_contracts::CHIEF_INTERNAL_TEXT_EVENT
            | orbyn_contracts::CHIEF_SILENT_HANDOFF_EVENT
            | orbyn_contracts::CHIEF_EMPTY_NOTICE_EVENT
    )
}

#[cfg(test)]
mod tests {
    use super::service_attested;
    use orbyn_contracts::{
        CHIEF_COMMS_MODE_EVENT, CHIEF_EMPTY_NOTICE_EVENT, CHIEF_INTERNAL_TEXT_EVENT,
        CHIEF_MESSAGE_EVENT, CHIEF_SILENT_HANDOFF_EVENT,
    };

    #[test]
    fn provider_copies_of_service_attested_events_are_dropped() {
        for name in [
            "skill.loaded",
            "skill.inventory",
            "skill.inventory.shown",
            "context.injection",
            "context.recovery",
            "instructions.read",
            "crew.monitoring",
            "crew.bot_result",
            "crew_attachments",
            "crew.plan_restore",
            "crew.context_restore",
            "crew.delegated_work",
            "crew.delegated_work.shown",
            CHIEF_COMMS_MODE_EVENT,
            CHIEF_MESSAGE_EVENT,
            CHIEF_INTERNAL_TEXT_EVENT,
            CHIEF_SILENT_HANDOFF_EVENT,
            CHIEF_EMPTY_NOTICE_EVENT,
        ] {
            assert!(service_attested(name), "{name} is service-attested");
        }
        for name in [
            "context.compacted",
            "crew.context_restore.forged",
            "crew.plan_restore.forged",
            "tool.call",
        ] {
            assert!(!service_attested(name), "{name} is not service-attested");
        }
    }
}
