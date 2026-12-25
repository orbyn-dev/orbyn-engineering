//! Non-crashing voice turn arbitration (`cancel-merge`, `steer`, `enqueue`) so follow-up
//! speech during an active Chief of Staff turn never fails with `ThreadBusy`.

#[cfg(test)]
pub(super) mod tests;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{AgUiEvent, ModelSelection, Run, RunState, SteerResult, SteerState};
use orbyn_voice::{
    ActiveWindowContext, FinalTranscript, VoiceEngineKind as PipelineEngineKind,
    VoiceTranscriptRouter,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::new_id;

const MERGE_WINDOW: Duration = Duration::from_secs(6);
const CANCEL_WAIT_TIMEOUT: Duration = Duration::from_millis(1500);
const RUN_EVENT_SCAN_LIMIT: u32 = 200;

/// Metadata for the most recently admitted live voice turn on a thread, used to decide whether a
/// fast follow-up utterance can safely cancel-and-merge before the engine emits output.
#[derive(Debug, Clone)]
pub struct PriorVoiceTurn {
    pub run_id: String,
    pub thread_id: String,
    pub prompt: String,
    pub admitted_at: Instant,
}

/// Non-crashing outcome of routing a finalized voice transcript through [`Core::route_voice_turn`].
#[derive(Debug, Clone)]
pub enum VoiceTurnOutcome {
    Empty,
    Admitted(Run),
    Coalesced {
        cancelled_run_id: String,
        merged_prompt: String,
        run: Run,
    },
    Steered {
        run_id: String,
        message_id: String,
    },
    Queued {
        queued_message_id: String,
        active_run_id: Option<String>,
    },
}

fn merge_prompts(prior: &str, next: &str) -> String {
    let left = prior.trim();
    let right = next.trim();
    if left.is_empty() {
        right.to_owned()
    } else if right.is_empty() {
        left.to_owned()
    } else {
        format!("{left} {right}")
    }
}

impl Core {
    /// Routes a finalized voice transcript without failing on an active thread run.
    ///
    /// - Idle thread -> admits a new run (`Admitted`).
    /// - Active run in `Admitted | Starting` matching `prior` within 6 s and with zero assistant or
    ///   tool-call events -> cancels the starting run, waits up to 1500 ms for it to clear, and
    ///   admits one merged prompt (`Coalesced`), falling back cleanly to `Queued` on timeout/race.
    /// - Active run in `Admitted | Starting` outside the merge window or not from `prior` ->
    ///   enqueues cleanly (`Queued`).
    /// - Active run in `Running` (or any other active state) -> tries `runs.steer`, returning
    ///   `Steered` when delivered or `Queued` when queued; on an `Invalid`/`RunClosed` state-race
    ///   error, re-checks `active_run` and admits if idle or enqueues if still busy.
    pub async fn route_voice_turn(
        &self,
        thread_id: &str,
        transcript: &FinalTranscript,
        active_window: Option<ActiveWindowContext>,
        prior: Option<&PriorVoiceTurn>,
    ) -> Result<VoiceTurnOutcome> {
        if !self.voice_config()?.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }
        let router = VoiceTranscriptRouter::new();
        let Some(payload) = router.route(transcript, active_window) else {
            return Ok(VoiceTurnOutcome::Empty);
        };
        self.check_turn(thread_id, &ModelSelection::default())
            .await?;
        if !self.voice_config()?.enabled {
            return Err(CoreError::Invalid(
                "Streaming Voice is disabled in settings.".into(),
            ));
        }

        let active = match self.store.thread(thread_id)?.active_run {
            None => match self.runs.admit(thread_id, &payload.prompt, "user") {
                Ok(run) => return Ok(VoiceTurnOutcome::Admitted(run)),
                Err(CoreError::ThreadBusy) => match self.store.thread(thread_id)?.active_run {
                    Some(active) => active,
                    None => return self.admit_or_enqueue(thread_id, &payload.prompt),
                },
                Err(err) => return Err(err),
            },
            Some(active) => active,
        };

        self.route_voice_turn_busy(thread_id, &payload.prompt, active, prior)
            .await
    }

    async fn route_voice_turn_busy(
        &self,
        thread_id: &str,
        prompt: &str,
        active: Run,
        prior: Option<&PriorVoiceTurn>,
    ) -> Result<VoiceTurnOutcome> {
        if matches!(active.state, RunState::Admitted | RunState::Starting) {
            if let Some(prev) = prior
                && prev.run_id == active.id
                && prev.thread_id == thread_id
                && prev.admitted_at.elapsed() <= MERGE_WINDOW
                && !self.run_has_assistant_or_tool_output(thread_id, &active.id)?
            {
                return self
                    .coalesce_starting_turn(thread_id, prompt, &active.id, &prev.prompt)
                    .await;
            }
            return self.enqueue_voice_turn(thread_id, prompt, Some(active.id));
        }

        match self.runs.steer(thread_id, None, prompt) {
            Ok(SteerResult {
                state: SteerState::Delivered,
                message_id,
                ..
            }) => Ok(VoiceTurnOutcome::Steered {
                run_id: active.id,
                message_id,
            }),
            Ok(SteerResult {
                state: SteerState::Queued,
                queued_message_id,
                message_id,
            }) => Ok(VoiceTurnOutcome::Queued {
                queued_message_id: queued_message_id.unwrap_or(message_id),
                active_run_id: Some(active.id),
            }),
            Err(CoreError::Invalid(_) | CoreError::RunClosed) => {
                match self.store.thread(thread_id)?.active_run {
                    None => self.admit_or_enqueue(thread_id, prompt),
                    Some(still_active) => {
                        self.enqueue_voice_turn(thread_id, prompt, Some(still_active.id))
                    }
                }
            }
            Err(err) => Err(err),
        }
    }

    async fn coalesce_starting_turn(
        &self,
        thread_id: &str,
        prompt: &str,
        active_run_id: &str,
        prior_prompt: &str,
    ) -> Result<VoiceTurnOutcome> {
        let mut wake = self.subscribe_thread_events(thread_id);
        match self.runs.cancel(active_run_id) {
            Ok(()) => {}
            Err(CoreError::RunClosed) => {
                return match self.store.thread(thread_id)?.active_run {
                    None => self.admit_or_enqueue(thread_id, prompt),
                    Some(current) => self.enqueue_voice_turn(thread_id, prompt, Some(current.id)),
                };
            }
            Err(_) => {
                let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
                return self.enqueue_voice_turn(thread_id, prompt, current);
            }
        }

        if !self.wait_for_active_run_clear(thread_id, &mut wake).await? {
            let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
            return self.enqueue_voice_turn(thread_id, prompt, current);
        }

        // If the starting run raced to completion before cancel took effect, avoid re-running
        // its prompt; admit only the new utterance instead.
        if self.store.run(active_run_id)?.state == RunState::Completed {
            return self.admit_or_enqueue(thread_id, prompt);
        }

        let merged_prompt = merge_prompts(prior_prompt, prompt);
        match self.runs.admit(thread_id, &merged_prompt, "user") {
            Ok(run) => Ok(VoiceTurnOutcome::Coalesced {
                cancelled_run_id: active_run_id.to_owned(),
                merged_prompt,
                run,
            }),
            Err(CoreError::ThreadBusy) => {
                let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
                self.enqueue_voice_turn(thread_id, prompt, current)
            }
            Err(err) => Err(err),
        }
    }

    async fn wait_for_active_run_clear(
        &self,
        thread_id: &str,
        wake: &mut tokio::sync::watch::Receiver<i64>,
    ) -> Result<bool> {
        let deadline = tokio::time::Instant::now() + CANCEL_WAIT_TIMEOUT;
        loop {
            if self.store.thread(thread_id)?.active_run.is_none() {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            match tokio::time::timeout(remaining, wake.changed()).await {
                Ok(Ok(())) => continue,
                Ok(Err(_)) | Err(_) => {
                    return Ok(self.store.thread(thread_id)?.active_run.is_none());
                }
            }
        }
    }

    fn admit_or_enqueue(&self, thread_id: &str, prompt: &str) -> Result<VoiceTurnOutcome> {
        match self.runs.admit(thread_id, prompt, "user") {
            Ok(run) => Ok(VoiceTurnOutcome::Admitted(run)),
            Err(CoreError::ThreadBusy) => {
                let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
                self.enqueue_voice_turn(thread_id, prompt, current)
            }
            Err(err) => Err(err),
        }
    }

    fn enqueue_voice_turn(
        &self,
        thread_id: &str,
        prompt: &str,
        active_run_id: Option<String>,
    ) -> Result<VoiceTurnOutcome> {
        let queued = self.runs.enqueue(thread_id, prompt, &[])?;
        Ok(VoiceTurnOutcome::Queued {
            queued_message_id: queued.id,
            active_run_id,
        })
    }

    fn run_has_assistant_or_tool_output(&self, thread_id: &str, run_id: &str) -> Result<bool> {
        let mut cursor = 0_i64;
        let mut non_assistant_ids = HashSet::new();
        loop {
            let batch =
                self.store
                    .run_events_after(thread_id, run_id, cursor, RUN_EVENT_SCAN_LIMIT)?;
            if batch.is_empty() {
                return Ok(false);
            }
            let full_page = batch.len() == RUN_EVENT_SCAN_LIMIT as usize;
            for ev in batch {
                cursor = ev.seq;
                match ev.event {
                    AgUiEvent::TextMessageStart { message_id, role } => {
                        if role.eq_ignore_ascii_case("assistant") {
                            return Ok(true);
                        }
                        non_assistant_ids.insert(message_id);
                    }
                    AgUiEvent::TextMessageContent { message_id, delta } => {
                        if !non_assistant_ids.contains(&message_id) && !delta.is_empty() {
                            return Ok(true);
                        }
                    }
                    AgUiEvent::ToolCallStart { .. }
                    | AgUiEvent::ToolCallArgs { .. }
                    | AgUiEvent::ToolCallEnd { .. }
                    | AgUiEvent::ToolCallResult { .. } => return Ok(true),
                    _ => {}
                }
            }
            if !full_page {
                return Ok(false);
            }
        }
    }
}

pub(super) async fn execute_delegate_task(
    core: &Arc<Core>,
    target_thread: Option<&str>,
    arguments: &Value,
) -> Value {
    let prompt = arguments
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if prompt.is_empty() {
        return json!({ "ok": false, "error": "delegate_task requires a non-empty prompt." });
    }
    let Some(thread_id) = target_thread else {
        return json!({ "ok": false, "error": "No target thread_id is active for delegation." });
    };
    let transcript = FinalTranscript {
        session_id: format!("live-{}", new_id()),
        text: prompt.to_owned(),
        duration_ms: 0,
        engine: PipelineEngineKind::OsNative,
        locale: "en-US".to_owned(),
    };
    match core
        .route_voice_turn(thread_id, &transcript, None, None)
        .await
    {
        Ok(VoiceTurnOutcome::Admitted(run)) => json!({
            "ok": true,
            "admitted": true,
            "outcome": "admitted",
            "thread_id": run.thread_id,
            "run_id": run.id,
            "state": run.state,
            "spoken_summary": "Started working on that in the background.",
        }),
        Ok(VoiceTurnOutcome::Coalesced {
            cancelled_run_id,
            merged_prompt,
            run,
        }) => json!({
            "ok": true,
            "admitted": true,
            "outcome": "coalesced",
            "thread_id": run.thread_id,
            "run_id": run.id,
            "cancelled_run_id": cancelled_run_id,
            "merged_prompt": merged_prompt,
            "state": run.state,
            "spoken_summary": "Merged that with your previous request.",
        }),
        Ok(VoiceTurnOutcome::Steered { run_id, message_id }) => json!({
            "ok": true,
            "admitted": false,
            "outcome": "steered",
            "thread_id": thread_id,
            "run_id": run_id,
            "message_id": message_id,
            "spoken_summary": "Added that update to the active task.",
        }),
        Ok(VoiceTurnOutcome::Queued {
            queued_message_id,
            active_run_id,
        }) => json!({
            "ok": true,
            "admitted": false,
            "outcome": "queued",
            "thread_id": thread_id,
            "queued_message_id": queued_message_id,
            "active_run_id": active_run_id,
            "spoken_summary": "Queued that for Chief of Staff right after the current task.",
        }),
        Ok(VoiceTurnOutcome::Empty) => {
            json!({ "ok": false, "error": "Transcript was empty after routing." })
        }
        Err(err) => json!({ "ok": false, "error": err.to_string() }),
    }
}

pub(super) fn execute_steer_task(
    core: &Arc<Core>,
    target_thread: Option<&str>,
    arguments: &Value,
) -> Value {
    let prompt = arguments
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if prompt.is_empty() {
        return json!({ "ok": false, "error": "steer_task requires a non-empty prompt." });
    }
    let Some(thread_id) = target_thread else {
        return json!({ "ok": false, "error": "No target thread_id is active to steer." });
    };
    if !core.voice_config().is_ok_and(|cfg| cfg.enabled) {
        return json!({ "ok": false, "error": "Streaming Voice is disabled in settings." });
    }
    let active_run_id = core
        .store
        .thread(thread_id)
        .ok()
        .and_then(|t| t.active_run.map(|r| r.id));
    match core.runs.steer(thread_id, None, prompt) {
        Ok(SteerResult {
            state: SteerState::Delivered,
            message_id,
            ..
        }) => json!({
            "ok": true,
            "outcome": "steered",
            "thread_id": thread_id,
            "run_id": active_run_id,
            "message_id": message_id,
            "spoken_summary": "Added that update to the active task.",
        }),
        Ok(SteerResult {
            state: SteerState::Queued,
            queued_message_id,
            message_id,
        }) => json!({
            "ok": true,
            "outcome": "queued",
            "thread_id": thread_id,
            "queued_message_id": queued_message_id.unwrap_or(message_id),
            "active_run_id": active_run_id,
            "spoken_summary": "Queued that for Chief of Staff right after the current task.",
        }),
        Err(CoreError::Invalid(_) | CoreError::RunClosed) => {
            match core.runs.enqueue(thread_id, prompt, &[]) {
                Ok(queued) => {
                    let current_active = core
                        .store
                        .thread(thread_id)
                        .ok()
                        .and_then(|t| t.active_run.map(|r| r.id));
                    json!({
                        "ok": true,
                        "outcome": "queued",
                        "thread_id": thread_id,
                        "queued_message_id": queued.id,
                        "active_run_id": current_active,
                        "spoken_summary": "Queued that for Chief of Staff.",
                    })
                }
                Err(err) => json!({ "ok": false, "error": err.to_string() }),
            }
        }
        Err(err) => json!({ "ok": false, "error": err.to_string() }),
    }
}
