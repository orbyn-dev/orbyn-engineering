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

const VOICE_DISABLED_ERR: &str = "Streaming Voice is disabled in settings.";
const STEERED_SUMMARY: &str = "Added that update to the active task.";
const QUEUED_NEXT_SUMMARY: &str = "Queued that for Chief of Staff right after the current task.";

fn merge_prompts(prior: &str, next: &str) -> String {
    match (prior.trim(), next.trim()) {
        ("", r) => r.to_owned(),
        (l, "") => l.to_owned(),
        (l, r) => format!("{l} {r}"),
    }
}

fn parse_run_id_from_msg(msg_id: &str) -> Option<String> {
    msg_id
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn steered_run_id(msg_id: &str, fallback: &str) -> String {
    parse_run_id_from_msg(msg_id).unwrap_or_else(|| fallback.to_owned())
}

impl Core {
    fn active_run_id(&self, thread_id: &str) -> Result<Option<String>> {
        Ok(self.store.thread(thread_id)?.active_run.map(|r| r.id))
    }

    fn require_voice_enabled(&self) -> Result<()> {
        if !self.voice_config()?.enabled {
            return Err(CoreError::Invalid(VOICE_DISABLED_ERR.into()));
        }
        Ok(())
    }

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
        self.require_voice_enabled()?;
        let Some(payload) = VoiceTranscriptRouter::new().route(transcript, active_window) else {
            return Ok(VoiceTurnOutcome::Empty);
        };
        self.check_turn(thread_id, &ModelSelection::default())
            .await?;
        self.require_voice_enabled()?;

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
        tid: &str,
        prompt: &str,
        active_id: &str,
    ) -> Result<VoiceTurnOutcome> {
        match self.runs.steer(tid, None, prompt) {
            Ok(SteerResult {
                state: SteerState::Delivered,
                message_id,
                ..
            }) => {
                let run_id = steered_run_id(&message_id, active_id);
                Ok(VoiceTurnOutcome::Steered { run_id, message_id })
            }
            Ok(SteerResult {
                state: SteerState::Queued,
                queued_message_id,
                message_id,
            }) => {
                let active_run_id = Some(steered_run_id(&message_id, active_id));
                Ok(VoiceTurnOutcome::Queued {
                    queued_message_id: queued_message_id.unwrap_or(message_id),
                    active_run_id,
                })
            }
            Err(CoreError::Invalid(_) | CoreError::RunClosed) => match self.active_run_id(tid)? {
                None => self.admit_or_enqueue(tid, prompt),
                some => self.enqueue_voice_turn(tid, prompt, some),
            },
            Err(err) => Err(err),
        }
    }

    async fn coalesce_starting_turn(
        &self,
        tid: &str,
        prompt: &str,
        active_run_id: &str,
        prior_prompt: &str,
    ) -> Result<VoiceTurnOutcome> {
        let mut wake = self.subscribe_thread_events(tid);
        match self.runs.cancel(active_run_id) {
            Ok(()) => {}
            Err(CoreError::RunClosed) => {
                return self.route_after_prior_terminal(
                    tid,
                    prompt,
                    active_run_id,
                    prior_prompt,
                    false,
                );
            }
            Err(_) => return self.enqueue_voice_turn(tid, prompt, self.active_run_id(tid)?),
        }
        if !self.wait_for_run_terminal(active_run_id, &mut wake).await? {
            // Active run is still stopping past timeout: mark urgent so `close_run(Cancelled)`
            // never holds this turn, then drain in case close landed before `mark_urgent`.
            let queued = self.runs.enqueue(tid, prompt, &[])?;
            let _ = self.store.mark_urgent(&queued.id);
            self.runs.drain(tid);
            return Ok(VoiceTurnOutcome::Queued {
                queued_message_id: queued.id,
                active_run_id: self.active_run_id(tid)?,
            });
        }
        self.route_after_prior_terminal(tid, prompt, active_run_id, prior_prompt, true)
    }

    fn route_after_prior_terminal(
        &self,
        tid: &str,
        prompt: &str,
        active_run_id: &str,
        prior_prompt: &str,
        cancelled_by_us: bool,
    ) -> Result<VoiceTurnOutcome> {
        let prior_acted = self.store.run(active_run_id)?.state == RunState::Completed
            || self.run_has_assistant_or_tool_output(tid, active_run_id)?;
        if !cancelled_by_us || prior_acted {
            return match self.store.thread(tid)?.active_run {
                None => self.admit_or_enqueue(tid, prompt),
                Some(r) if matches!(r.state, RunState::Admitted | RunState::Starting) => {
                    self.enqueue_voice_turn(tid, prompt, Some(r.id))
                }
                Some(r) => self.steer_or_fallback(tid, prompt, &r.id),
            };
        }
        let merged_prompt = merge_prompts(prior_prompt, prompt);
        match self.runs.admit(tid, &merged_prompt, "user") {
            Ok(run) => Ok(VoiceTurnOutcome::Coalesced {
                cancelled_run_id: active_run_id.to_owned(),
                merged_prompt,
                run,
            }),
            Err(CoreError::ThreadBusy) => {
                self.enqueue_voice_turn(tid, &merged_prompt, self.active_run_id(tid)?)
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

    fn admit_or_enqueue(&self, tid: &str, prompt: &str) -> Result<VoiceTurnOutcome> {
        match self.runs.admit(tid, prompt, "user") {
            Ok(run) => Ok(VoiceTurnOutcome::Admitted(run)),
            Err(CoreError::ThreadBusy) => {
                self.enqueue_voice_turn(tid, prompt, self.active_run_id(tid)?)
            }
            Err(err) => Err(err),
        }
    }

    fn enqueue_voice_turn(
        &self,
        tid: &str,
        prompt: &str,
        active_run_id: Option<String>,
    ) -> Result<VoiceTurnOutcome> {
        let queued = self.runs.enqueue(tid, prompt, &[])?;
        Ok(VoiceTurnOutcome::Queued {
            queued_message_id: queued.id,
            active_run_id,
        })
    }

    pub(super) fn run_has_assistant_or_tool_output(&self, tid: &str, run_id: &str) -> Result<bool> {
        let (mut cursor, mut other_ids) = (0_i64, HashSet::new());
        loop {
            let batch = self
                .store
                .run_events_after(tid, run_id, cursor, RUN_EVENT_SCAN_LIMIT)?;
            let full_page = batch.len() == RUN_EVENT_SCAN_LIMIT as usize;
            for ev in batch {
                cursor = ev.seq;
                match ev.event {
                    AgUiEvent::TextMessageStart { message_id, role } => {
                        if role.eq_ignore_ascii_case("assistant") {
                            return Ok(true);
                        }
                        other_ids.insert(message_id);
                    }
                    AgUiEvent::TextMessageContent { message_id, delta }
                        if !other_ids.contains(&message_id) && !delta.is_empty() =>
                    {
                        return Ok(true);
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
        Ok(VoiceTurnOutcome::Admitted(r)) => json!({
            "ok": true, "admitted": true, "outcome": "admitted",
            "thread_id": r.thread_id, "run_id": r.id, "state": r.state,
            "spoken_summary": "Started working on that in the background.",
        }),
        Ok(VoiceTurnOutcome::Coalesced {
            cancelled_run_id: cid,
            merged_prompt: mp,
            run: r,
        }) => json!({
            "ok": true, "admitted": true, "outcome": "coalesced", "thread_id": r.thread_id,
            "run_id": r.id, "cancelled_run_id": cid, "merged_prompt": mp, "state": r.state,
            "spoken_summary": "Merged that with your previous request.",
        }),
        Ok(VoiceTurnOutcome::Steered { run_id, message_id }) => json!({
            "ok": true, "admitted": false, "outcome": "steered", "thread_id": tid,
            "run_id": run_id, "message_id": message_id, "spoken_summary": STEERED_SUMMARY,
        }),
        Ok(VoiceTurnOutcome::Queued {
            queued_message_id: qid,
            active_run_id: aid,
        }) => json!({
            "ok": true, "admitted": false, "outcome": "queued", "thread_id": tid,
            "queued_message_id": qid, "active_run_id": aid, "spoken_summary": QUEUED_NEXT_SUMMARY,
        }),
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
        return err_json(VOICE_DISABLED_ERR);
    }
    let active_before = core.active_run_id(tid).ok().flatten();
    match core.runs.steer(tid, None, prompt) {
        Ok(SteerResult {
            state: SteerState::Delivered,
            message_id,
            ..
        }) => json!({
            "ok": true, "outcome": "steered", "thread_id": tid,
            "run_id": parse_run_id_from_msg(&message_id).or(active_before),
            "message_id": message_id, "spoken_summary": STEERED_SUMMARY,
        }),
        Ok(SteerResult {
            state: SteerState::Queued,
            queued_message_id: qid,
            message_id,
        }) => json!({
            "ok": true, "outcome": "queued", "thread_id": tid,
            "queued_message_id": qid.unwrap_or_else(|| message_id.clone()),
            "active_run_id": parse_run_id_from_msg(&message_id).or(active_before),
            "spoken_summary": QUEUED_NEXT_SUMMARY,
        }),
        Err(CoreError::Invalid(_) | CoreError::RunClosed) => {
            match core.runs.enqueue(tid, prompt, &[]) {
                Ok(q) => json!({
                    "ok": true, "outcome": "queued", "thread_id": tid, "queued_message_id": q.id,
                    "active_run_id": core.active_run_id(tid).ok().flatten(),
                    "spoken_summary": "Queued that for Chief of Staff.",
                }),
                Err(err) => err_json(err.to_string()),
            }
        }
        Err(err) => err_json(err.to_string()),
    }
}
