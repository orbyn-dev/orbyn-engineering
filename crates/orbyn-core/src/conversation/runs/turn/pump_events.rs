use std::pin::Pin;

use orbyn_contracts::ThreadUsage;

use super::super::*;
use super::helpers::{compaction_failure_message, is_post_compaction_context_snapshot};
use super::stall::stall_failure_message;
use super::trackers::{HumanWaitTracker, InFlightTools, LastStepTracker, NativeReads};
use crate::agents::context_recovery::{self, CompactionRoute, RecoveryCode, RecoveryTracker};
use crate::agents::usage::is_history_engine;
use crate::agents::usage::provider_usage::{Provider, parse_usage};
use crate::agents::usage::requests::{RequestIdentity, ledger_request_from_parsed};

pub(super) fn route_for_thread(runs: &RunManager, thread: &Thread) -> CompactionRoute {
    match runs.engines.driver(&thread.engine) {
        Ok(driver) => context_recovery::route_for(&runs.store, &thread.engine, driver.as_ref()),
        Err(_) => CompactionRoute::unsupported(),
    }
}

/// Record one terminal compaction observation after its provider event was written. The latest
/// event sequence names the episode; `observe_terminal` collapses duplicates and rejects stale
/// generations using the generation captured by the pump.
#[allow(clippy::too_many_arguments)]
fn record_terminal(
    runs: &RunManager,
    thread: &Thread,
    scope: &RunScope,
    tracker: &mut RecoveryTracker,
    generation: &str,
    manual_request: bool,
    code: RecoveryCode,
    value: &Value,
) {
    let name = if code == RecoveryCode::NativeCompacted {
        "context.compacted"
    } else {
        "context.compaction_failed"
    };
    let Ok(Some(seq)) = runs.store.latest_custom_event_seq(&thread.id, name) else {
        return;
    };
    let route = route_for_thread(runs, thread);
    let code = if code == RecoveryCode::NativeCompactionFailed {
        context_recovery::failure_code(&route, value, manual_request)
    } else {
        code
    };
    if let Err(error) = context_recovery::observe_terminal(
        &runs.store,
        thread,
        &scope.run_id,
        generation,
        &route,
        tracker,
        code,
        seq,
        value,
    ) {
        tracing::debug!(%error, "could not record a compaction observation");
    }
}

pub(super) struct PumpState {
    pub(super) replied: bool,
    pub(super) user_messages: std::collections::HashSet<String>,
    pub(super) last_context_window: Option<u64>,
    pub(super) emitted_compacting: bool,
    pub(super) compacted: bool,
    pub(super) compaction_failed: bool,
    pub(super) compacted_after_tokens: Option<u64>,
    pub(super) shaper: EventShaper,
    pub(super) request: Option<result::ResultRequest>,
    pub(super) answer: result::AnswerText,
    pub(super) link_collector: link_scan::LinkCollector,
    pub(super) crew: Option<Arc<crate::app::Core>>,
    pub(super) wait_tracker: HumanWaitTracker,
    pub(super) in_flight_tools: InFlightTools,
    pub(super) last_step: LastStepTracker,
    pub(super) native_reads: NativeReads,
    pub(super) is_compact: bool,
    pub(super) usage_sequence: u32,
    pub(super) last_usage_fingerprint: Option<String>,
    pub(super) saw_context_usage: bool,
    pub(super) recovery: RecoveryTracker,
    /// Generation captured for the observed compaction episode: run start, first session, or
    /// the last `context.compacting`. A session change later makes the terminal stale.
    pub(super) recovery_generation: String,
}

/// The provider request id inside a usage block when the payload names one; the resolved model
/// and connection come from the run context captured at start, never from the thread's current state.
fn raw_request_id(raw: &Value) -> Option<String> {
    [
        "request_id",
        "requestId",
        "message_id",
        "messageId",
        "response_id",
        "responseId",
        "id",
    ]
    .into_iter()
    .filter_map(|key| raw.get(key).and_then(Value::as_str))
    .map(str::trim)
    .find(|text| !text.is_empty())
    .map(str::to_owned)
}

impl PumpState {
    pub(super) fn observe_agui_timers(
        &mut self,
        event: &AgUiEvent,
        own_turn: bool,
        mut tool_heartbeat: Pin<&mut tokio::time::Sleep>,
        mut tool_deadline: Pin<&mut tokio::time::Sleep>,
    ) {
        let now = tokio::time::Instant::now();
        let was_empty = self.in_flight_tools.is_empty();
        let prev_oldest = self.in_flight_tools.oldest_started_at();
        self.in_flight_tools.observe(event, own_turn, now);
        self.last_step.observe(event, own_turn);
        let next_oldest = self.in_flight_tools.oldest_started_at();
        if was_empty && !self.in_flight_tools.is_empty() {
            tool_heartbeat.as_mut().reset(now + TOOL_HEARTBEAT_INTERVAL);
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
    }

    pub(super) fn handle_agui_event(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        event: AgUiEvent,
        own_turn: bool,
    ) -> Option<EngineOutcome> {
        if own_turn {
            if self.request.is_some() {
                self.answer.observe(&event);
            }
            self.link_collector.observe(&event);
        }
        if let Some(core) = &self.crew {
            core.crew_channel_observe_event(&scope.thread_id, &event);
        }
        match &event {
            AgUiEvent::Custom { name, .. } if name == "context.compacting" => {
                self.recovery.on_compacting();
                self.recovery_generation = context_recovery::current_generation(
                    &runs.store,
                    &thread.id,
                    Some(&scope.run_id),
                );
                if self.emitted_compacting {
                    return None;
                }
                self.emitted_compacting = true;
                runs.write_events(scope, self.shaper.push(event))
            }
            AgUiEvent::Custom { name, value } if name == "context.compacted" => {
                let value = value.clone();
                self.compacted = true;
                self.emitted_compacting = false;
                let after_tokens = value.get("afterTokens").and_then(Value::as_u64);
                self.compacted_after_tokens = after_tokens;
                if let Some(outcome) = runs.write_events(scope, self.shaper.push(event)) {
                    return Some(outcome);
                }
                let generation = self.recovery_generation.clone();
                record_terminal(
                    runs,
                    thread,
                    scope,
                    &mut self.recovery,
                    &generation,
                    self.is_compact,
                    RecoveryCode::NativeCompacted,
                    &value,
                );
                if let Ok(Some(seq)) = runs
                    .store
                    .latest_custom_event_seq(&thread.id, "context.compacted")
                    && let Err(error) = crate::agents::usage::record_compaction_usage(
                        &runs.store,
                        thread,
                        &scope.run_id,
                        &scope.engine,
                        &scope.family,
                        seq,
                        &value,
                    )
                {
                    tracing::debug!(%error, "could not record compaction-call usage");
                }
                let next_usage = after_tokens.map(|tokens| ThreadUsage {
                    total_tokens: Some(tokens),
                    context_window: self.last_context_window,
                    raw: json!({
                        "compacted": true,
                        "afterTokens": tokens,
                    }),
                });
                if let Err(error) = runs.store.set_thread_usage(&thread.id, next_usage.as_ref()) {
                    tracing::debug!(%error, "could not update thread usage after compaction");
                }
                if let Some(core) = &self.crew {
                    core.crew_channel_observe_usage(&scope.thread_id, next_usage.as_ref());
                }
                let usage_value = serde_json::to_value(&next_usage).unwrap_or(Value::Null);
                runs.write_events(
                    scope,
                    self.shaper.push(AgUiEvent::Custom {
                        name: "usage".into(),
                        value: usage_value,
                    }),
                )
            }
            AgUiEvent::Custom { name, value } if name == "context.compaction_failed" => {
                let value = value.clone();
                self.compaction_failed = true;
                self.emitted_compacting = false;
                if let Some(outcome) = runs.write_events(scope, self.shaper.push(event)) {
                    return Some(outcome);
                }
                let generation = self.recovery_generation.clone();
                record_terminal(
                    runs,
                    thread,
                    scope,
                    &mut self.recovery,
                    &generation,
                    self.is_compact,
                    RecoveryCode::NativeCompactionFailed,
                    &value,
                );
                if let Ok(Some(seq)) = runs
                    .store
                    .latest_custom_event_seq(&thread.id, "context.compaction_failed")
                    && let Err(error) = crate::agents::usage::record_compaction_usage(
                        &runs.store,
                        thread,
                        &scope.run_id,
                        &scope.engine,
                        &scope.family,
                        seq,
                        &value,
                    )
                {
                    tracing::debug!(%error, "could not record failed compaction-call usage");
                }
                None
            }
            _ => runs.write_events(scope, self.shaper.push(event)),
        }
    }

    pub(super) fn handle_usage_event(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        mut usage: ThreadUsage,
    ) -> Option<EngineOutcome> {
        let prev_window = self.last_context_window;
        if let Some(w) = usage.context_window {
            self.last_context_window = Some(w);
        }
        let window_changed = usage.context_window.is_some() && usage.context_window != prev_window;
        if usage.raw.get("compacted").and_then(Value::as_bool) == Some(true) {
            if usage.context_window.is_none() && self.last_context_window.is_some() {
                usage.context_window = self.last_context_window;
            }
            if let Err(error) = runs.store.set_thread_usage(&thread.id, Some(&usage)) {
                tracing::debug!(%error, "could not update thread usage after compaction");
            }
            if let Some(core) = &self.crew {
                core.crew_channel_observe_usage(&scope.thread_id, Some(&usage));
            }
            runs.write_events(
                scope,
                vec![AgUiEvent::Custom {
                    name: "usage".into(),
                    value: json!(usage),
                }],
            )
        } else if self.is_compact && self.compacted && !is_post_compaction_context_snapshot(&usage)
        {
            self.record_request_usage(runs, thread, scope, &usage, "compaction");
            if let Err(error) = runs.store.record_run_usage_only(&scope.run_id, &usage) {
                tracing::debug!(%error, "could not keep run usage");
            }
            if window_changed
                && let (Some(after), Some(window)) =
                    (self.compacted_after_tokens, usage.context_window)
            {
                let next_usage = ThreadUsage {
                    total_tokens: Some(after),
                    context_window: Some(window),
                    raw: json!({
                        "compacted": true,
                        "afterTokens": after,
                    }),
                };
                if let Err(error) = runs.store.set_thread_usage(&thread.id, Some(&next_usage)) {
                    tracing::debug!(%error, "could not update thread usage with context window");
                }
                if let Some(core) = &self.crew {
                    core.crew_channel_observe_usage(&scope.thread_id, Some(&next_usage));
                }
                return runs.write_events(
                    scope,
                    vec![AgUiEvent::Custom {
                        name: "usage".into(),
                        value: json!(next_usage),
                    }],
                );
            }
            None
        } else {
            let activity = if self.is_compact {
                "compaction"
            } else {
                "user"
            };
            let is_context = crate::agents::usage::provider_usage::is_context_reading(&usage.raw);
            if is_context {
                self.saw_context_usage = true;
            }
            self.record_request_usage(runs, thread, scope, &usage, activity);
            if usage.context_window.is_none() && self.last_context_window.is_some() {
                usage.context_window = self.last_context_window;
            }
            if !is_context && self.saw_context_usage {
                // Keep the last context-occupancy reading on `threads.usage` (and Crew's
                // context gauge) while recording the billable total on `runs.usage`.
                if let Err(error) = runs.store.record_run_usage_only(&scope.run_id, &usage) {
                    tracing::debug!(%error, "could not keep run usage");
                }
                return None;
            }
            if let Err(error) = runs.store.record_usage(&scope.run_id, &usage) {
                tracing::debug!(%error, "could not keep usage");
            }
            if let Some(core) = &self.crew {
                core.crew_channel_observe_usage(&scope.thread_id, Some(&usage));
            }
            runs.write_events(
                scope,
                vec![AgUiEvent::Custom {
                    name: "usage".into(),
                    value: json!(usage),
                }],
            )
        }
    }

    /// Records the provider's own usage for this call in the request-level ledger, so a live
    /// run has the same identity, canonical counters, dedupe and cost evidence as imported rows.
    /// Context-occupancy readings and compaction snapshots never add billable evidence; a repeat
    /// of the same terminal reading inside one run is skipped.
    fn record_request_usage(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
    ) {
        if usage.raw.get("runSummaryOnly").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let provider = Provider::from_harness(&scope.family);
        let Some(parsed) = parse_usage(provider, &usage.raw) else {
            return;
        };
        if parsed.operation != "billable" {
            return;
        }
        let request_id = raw_request_id(&usage.raw);
        let fingerprint = match &request_id {
            Some(id) => format!("id:{id}"),
            None => format!("{}:{:?}", parsed.semantics, parsed.tokens),
        };
        if self.last_usage_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return;
        }
        let sequence = self.usage_sequence;
        let context = runs
            .store
            .run_usage_context(&scope.run_id)
            .ok()
            .flatten()
            .unwrap_or_default();
        let session = runs.store.run_usage_session(&scope.run_id).ok().flatten();
        let bot = runs
            .store
            .crew_task_for_worker(&thread.id)
            .ok()
            .flatten()
            .map(|(_, run)| run.member);
        let overlap = if is_history_engine(&scope.family) && scope.engine == scope.family {
            Some("included_in_history".to_owned())
        } else {
            None
        };
        let evidence = if parsed.semantics == "cumulative" {
            "stream_final"
        } else {
            "provider_response"
        };
        let identity = RequestIdentity {
            request_key: None,
            workspace: Some(scope.project_id.clone()),
            account: scope.engine.clone(),
            harness: scope.family.clone(),
            backend: context.backend.clone(),
            endpoint: context.endpoint.clone(),
            runtime_version: context.runtime_version.clone(),
            session,
            run: Some(scope.run_id.clone()),
            bot,
            attempt: 0,
            request_id,
            sequence,
            at: crate::util::now(),
            day: String::new(),
            evidence: evidence.to_owned(),
            activity: activity.to_owned(),
            model: context.model.clone(),
            tier: None,
            semantics: None,
            operation: None,
            reported_cost: None,
            reported_currency: None,
            parent_key: None,
            overlap,
        };
        let row = ledger_request_from_parsed(&identity, provider, &parsed);
        if let Err(error) = runs.store.record_usage_request(&row) {
            tracing::debug!(%error, "could not record request usage");
            return;
        }
        self.usage_sequence = sequence.saturating_add(1);
        self.last_usage_fingerprint = Some(fingerprint);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn finalize(
        mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        handle: RunHandle,
        events: mpsc::Receiver<EngineEvent>,
        stops: &Stops,
        outcome: EngineOutcome,
        cancelling: bool,
        stalled_base: Option<String>,
    ) -> EngineOutcome {
        let _ = runs.write_events(scope, self.shaper.flush());
        let outcome = if cancelling {
            EngineOutcome::Cancelled
        } else {
            outcome
        };
        let generation = self.recovery_generation.clone();
        if self.is_compact
            && matches!(outcome, EngineOutcome::Completed)
            && !self.compacted
            && !self.compaction_failed
        {
            let compacted_value = json!({ "trigger": "manual" });
            let compacted_event = AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: compacted_value.clone(),
            };
            if let Some(core) = &self.crew {
                core.crew_channel_observe_event(&scope.thread_id, &compacted_event);
            }
            if runs.write_events(scope, vec![compacted_event]).is_none() {
                record_terminal(
                    runs,
                    thread,
                    scope,
                    &mut self.recovery,
                    &generation,
                    self.is_compact,
                    RecoveryCode::NativeCompacted,
                    &compacted_value,
                );
            }
            if let Err(error) = runs.store.set_thread_usage(&thread.id, None) {
                tracing::debug!(%error, "could not clear thread usage after compaction");
            }
            if let Some(core) = &self.crew {
                core.crew_channel_observe_usage(&scope.thread_id, None);
            }
            let _ = runs.write_events(
                scope,
                vec![AgUiEvent::Custom {
                    name: "usage".into(),
                    value: Value::Null,
                }],
            );
        } else if (self.is_compact || self.emitted_compacting)
            && !self.compacted
            && !self.compaction_failed
            && !matches!(outcome, EngineOutcome::Completed)
        {
            let cancelled = matches!(outcome, EngineOutcome::Cancelled);
            let message = compaction_failure_message(&outcome);
            let failed_value = json!({
                "trigger": if self.is_compact { "manual" } else { "auto" },
                "message": message,
                "cancelled": cancelled,
            });
            let failed_event = AgUiEvent::Custom {
                name: "context.compaction_failed".into(),
                value: failed_value.clone(),
            };
            if let Some(core) = &self.crew {
                core.crew_channel_observe_event(&scope.thread_id, &failed_event);
            }
            if runs.write_events(scope, vec![failed_event]).is_none() {
                record_terminal(
                    runs,
                    thread,
                    scope,
                    &mut self.recovery,
                    &generation,
                    self.is_compact,
                    RecoveryCode::NativeCompactionFailed,
                    &failed_value,
                );
            }
        }
        if let Some(request) = &self.request
            && matches!(outcome, EngineOutcome::Completed)
        {
            let text = self.answer.finish().unwrap_or_default();
            let events = request.events(&text);
            if runs.write_events(scope, events).is_none() {
                tracing::debug!(run = %scope.run_id, bytes = text.len(), "recorded a typed turn result");
            } else {
                tracing::warn!(run = %scope.run_id, "could not record a typed turn result");
            }
        }
        let detected_links = self.link_collector.finish();
        if !detected_links.is_empty() {
            link_scan::record_detected_links_in_store(
                &runs.store,
                &scope.thread_id,
                &scope.run_id,
                &detected_links,
            );
        }
        // Blocked engines hear a denial even when the engine ended on its own.
        if let Err(error) = runs
            .gate
            .expire_run(&thread.id, &scope.run_id, "system:run_end")
        {
            tracing::warn!(%error, "could not expire approvals at run end");
        }
        if let Err(error) = runs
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
        if let Some(base) = stalled_base {
            runs.skills.forget_run(&scope.run_id);
            EngineOutcome::Failed(stall_failure_message(base, thread, &self.last_step).await)
        } else {
            runs.skills.forget_run(&scope.run_id);
            outcome
        }
    }
}
