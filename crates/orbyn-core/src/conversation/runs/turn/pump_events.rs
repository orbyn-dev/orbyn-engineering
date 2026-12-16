use std::pin::Pin;

use orbyn_contracts::ThreadUsage;

use super::super::*;
use super::helpers::{compaction_failure_message, is_post_compaction_context_snapshot};
use super::stall::stall_failure_message;
use super::trackers::{HumanWaitTracker, InFlightTools, LastStepTracker};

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
    pub(super) is_compact: bool,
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
                if self.emitted_compacting {
                    return None;
                }
                self.emitted_compacting = true;
                runs.write_events(scope, self.shaper.push(event))
            }
            AgUiEvent::Custom { name, value } if name == "context.compacted" => {
                self.compacted = true;
                self.emitted_compacting = false;
                let after_tokens = value.get("afterTokens").and_then(Value::as_u64);
                self.compacted_after_tokens = after_tokens;
                if let Some(outcome) = runs.write_events(scope, self.shaper.push(event)) {
                    return Some(outcome);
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
            AgUiEvent::Custom { name, .. } if name == "context.compaction_failed" => {
                self.compaction_failed = true;
                self.emitted_compacting = false;
                runs.write_events(scope, self.shaper.push(event))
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
            if usage.context_window.is_none() && self.last_context_window.is_some() {
                usage.context_window = self.last_context_window;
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
        if self.is_compact
            && matches!(outcome, EngineOutcome::Completed)
            && !self.compacted
            && !self.compaction_failed
        {
            let compacted_event = AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: json!({ "trigger": "manual" }),
            };
            if let Some(core) = &self.crew {
                core.crew_channel_observe_event(&scope.thread_id, &compacted_event);
            }
            let _ = runs.write_events(scope, vec![compacted_event]);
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
            let failed_event = AgUiEvent::Custom {
                name: "context.compaction_failed".into(),
                value: json!({
                    "trigger": if self.is_compact { "manual" } else { "auto" },
                    "message": message,
                    "cancelled": cancelled,
                }),
            };
            if let Some(core) = &self.crew {
                core.crew_channel_observe_event(&scope.thread_id, &failed_event);
            }
            let _ = runs.write_events(scope, vec![failed_event]);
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
