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

fn parse_run_id_from_msg(message_id: &str) -> Option<String> {
    message_id
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn steered_run_id(message_id: &str, fallback: &str) -> String {
    parse_run_id_from_msg(message_id).unwrap_or_else(|| fallback.to_owned())
}

impl Core {
    /// Routes a finalized voice transcript without failing on an active thread run:
    /// idle -> `Admitted`, eligible starting turn -> `Coalesced`, steerable running -> `Steered`,
    /// otherwise -> `Queued`.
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

        self.steer_or_fallback(thread_id, prompt, &active.id)
    }

    fn steer_or_fallback(
        &self,
        thread_id: &str,
        prompt: &str,
        active_id: &str,
    ) -> Result<VoiceTurnOutcome> {
        match self.runs.steer(thread_id, None, prompt) {
            Ok(SteerResult {
                state: SteerState::Delivered,
                message_id,
                ..
            }) => Ok(VoiceTurnOutcome::Steered {
                run_id: steered_run_id(&message_id, active_id),
                message_id,
            }),
            Ok(SteerResult {
                state: SteerState::Queued,
                queued_message_id,
                message_id,
            }) => Ok(VoiceTurnOutcome::Queued {
                active_run_id: Some(steered_run_id(&message_id, active_id)),
                queued_message_id: queued_message_id.unwrap_or(message_id),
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
                return self.route_after_prior_terminal(
                    thread_id,
                    prompt,
                    active_run_id,
                    prior_prompt,
                    false,
                );
            }
            Err(_) => {
                let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
                return self.enqueue_voice_turn(thread_id, prompt, current);
            }
        }

        if !self.wait_for_run_terminal(active_run_id, &mut wake).await? {
            // Active run is still stopping past the coalesce wait budget. Enqueue as urgent so
            // `close_run(Cancelled)` never freezes this turn into `held = 1`, then drain in case
            // the run closed right between enqueue and `mark_urgent`.
            let queued = self.runs.enqueue(thread_id, prompt, &[])?;
            let _ = self.store.mark_urgent(&queued.id);
            self.runs.drain(thread_id);
            let current = self.store.thread(thread_id)?.active_run.map(|r| r.id);
            return Ok(VoiceTurnOutcome::Queued {
                queued_message_id: queued.id,
                active_run_id: current,
            });
        }

        self.route_after_prior_terminal(thread_id, prompt, active_run_id, prior_prompt, true)
    }

    fn route_after_prior_terminal(
        &self,
        thread_id: &str,
        prompt: &str,
        active_run_id: &str,
        prior_prompt: &str,
        cancelled_by_us: bool,
    ) -> Result<VoiceTurnOutcome> {
        let prior_acted = self.store.run(active_run_id)?.state == RunState::Completed
            || self.run_has_assistant_or_tool_output(thread_id, active_run_id)?;
        if !cancelled_by_us || prior_acted {
            return match self.store.thread(thread_id)?.active_run {
                None => self.admit_or_enqueue(thread_id, prompt),
                Some(r) if matches!(r.state, RunState::Admitted | RunState::Starting) => {
                    self.enqueue_voice_turn(thread_id, prompt, Some(r.id))
                }
                Some(r) => self.steer_or_fallback(thread_id, prompt, &r.id),
            };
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
                self.enqueue_voice_turn(thread_id, &merged_prompt, current)
            }
            Err(err) => Err(err),
        }
    }

    async fn wait_for_run_terminal(
        &self,
        active_run_id: &str,
        wake: &mut tokio::sync::watch::Receiver<i64>,
    ) -> Result<bool> {
        let deadline = tokio::time::Instant::now() + CANCEL_WAIT_TIMEOUT;
        loop {
            if self.store.run(active_run_id)?.state.is_terminal() {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            match tokio::time::timeout(remaining, wake.changed()).await {
                Ok(Ok(())) => continue,
                Ok(Err(_)) | Err(_) => {
                    return Ok(self.store.run(active_run_id)?.state.is_terminal());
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

    pub(super) fn run_has_assistant_or_tool_output(
        &self,
        thread_id: &str,
        run_id: &str,
    ) -> Result<bool> {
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

fn err_json(msg: impl Into<String>) -> Value {
    json!({ "ok": false, "error": msg.into() })
}

fn trimmed_prompt_arg(arguments: &Value) -> &str {
    arguments
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn steered_json(
    tid: &str,
    run_id: Option<String>,
    msg_id: String,
    admitted: Option<bool>,
) -> Value {
    let mut obj = json!({
        "ok": true, "outcome": "steered", "thread_id": tid,
        "run_id": run_id, "message_id": msg_id,
        "spoken_summary": "Added that update to the active task.",
    });
    if let Some(a) = admitted {
        obj["admitted"] = json!(a);
    }
    obj
}

fn queued_json(
    tid: &str,
    qid: String,
    active: Option<String>,
    summary: &str,
    admitted: Option<bool>,
) -> Value {
    let mut obj = json!({
        "ok": true, "outcome": "queued", "thread_id": tid,
        "queued_message_id": qid, "active_run_id": active, "spoken_summary": summary,
    });
    if let Some(a) = admitted {
        obj["admitted"] = json!(a);
    }
    obj
}

pub(super) async fn execute_delegate_task(
    core: &Arc<Core>,
    target_thread: Option<&str>,
    arguments: &Value,
) -> Value {
    let prompt = trimmed_prompt_arg(arguments);
    if prompt.is_empty() {
        return err_json("delegate_task requires a non-empty prompt.");
    }
    let Some(tid) = target_thread else {
        return err_json("No target thread_id is active for delegation.");
    };
    let tx = FinalTranscript {
        session_id: format!("live-{}", new_id()),
        text: prompt.to_owned(),
        duration_ms: 0,
        engine: PipelineEngineKind::OsNative,
        locale: "en-US".to_owned(),
    };
    match core.route_voice_turn(tid, &tx, None, None).await {
        Ok(VoiceTurnOutcome::Admitted(run)) => json!({
            "ok": true, "admitted": true, "outcome": "admitted",
            "thread_id": run.thread_id, "run_id": run.id, "state": run.state,
            "spoken_summary": "Started working on that in the background.",
        }),
        Ok(VoiceTurnOutcome::Coalesced {
            cancelled_run_id,
            merged_prompt,
            run,
        }) => json!({
            "ok": true, "admitted": true, "outcome": "coalesced",
            "thread_id": run.thread_id, "run_id": run.id,
            "cancelled_run_id": cancelled_run_id, "merged_prompt": merged_prompt,
            "state": run.state, "spoken_summary": "Merged that with your previous request.",
        }),
        Ok(VoiceTurnOutcome::Steered { run_id, message_id }) => {
            steered_json(tid, Some(run_id), message_id, Some(false))
        }
        Ok(VoiceTurnOutcome::Queued {
            queued_message_id,
            active_run_id,
        }) => queued_json(
            tid,
            queued_message_id,
            active_run_id,
            "Queued that for Chief of Staff right after the current task.",
            Some(false),
        ),
        Ok(VoiceTurnOutcome::Empty) => err_json("Transcript was empty after routing."),
        Err(err) => err_json(err.to_string()),
    }
}

pub(super) fn execute_steer_task(
    core: &Arc<Core>,
    target_thread: Option<&str>,
    arguments: &Value,
) -> Value {
    let prompt = trimmed_prompt_arg(arguments);
    if prompt.is_empty() {
        return err_json("steer_task requires a non-empty prompt.");
    }
    let Some(tid) = target_thread else {
        return err_json("No target thread_id is active to steer.");
    };
    if !core.voice_config().is_ok_and(|cfg| cfg.enabled) {
        return err_json("Streaming Voice is disabled in settings.");
    }
    let active_run = || {
        core.store
            .thread(tid)
            .ok()
            .and_then(|t| t.active_run.map(|r| r.id))
    };
    let active_before = active_run();
    match core.runs.steer(tid, None, prompt) {
        Ok(SteerResult {
            state: SteerState::Delivered,
            message_id,
            ..
        }) => {
            let rid = parse_run_id_from_msg(&message_id).or(active_before);
            steered_json(tid, rid, message_id, None)
        }
        Ok(SteerResult {
            state: SteerState::Queued,
            queued_message_id,
            message_id,
        }) => {
            let rid = parse_run_id_from_msg(&message_id).or(active_before);
            let qid = queued_message_id.unwrap_or(message_id);
            queued_json(
                tid,
                qid,
                rid,
                "Queued that for Chief of Staff right after the current task.",
                None,
            )
        }
        Err(CoreError::Invalid(_) | CoreError::RunClosed) => {
            match core.runs.enqueue(tid, prompt, &[]) {
                Ok(q) => queued_json(
                    tid,
                    q.id,
                    active_run(),
                    "Queued that for Chief of Staff.",
                    None,
                ),
                Err(err) => err_json(err.to_string()),
            }
        }
        Err(err) => err_json(err.to_string()),
    }
}
